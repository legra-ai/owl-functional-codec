use owl_structural_model::{Cardinality, ClassExpression, DataRange, ObjectPropertyExpression};
use tokio::io::AsyncRead;

use super::{BooleanOperator, EXPRESSION_DEPTH, EXPRESSION_NODES, ReadError};
use super::{FunctionalReader, Token, is_inverse_keyword, is_iri_token};

enum CardinalityKind {
    Min,
    Max,
    Exact,
}

enum ClassForm {
    Boolean(BooleanOperator),
    Quantifier {
        some: bool,
        property: ObjectPropertyExpression,
    },
    Cardinality {
        kind: CardinalityKind,
        count: Cardinality,
        property: ObjectPropertyExpression,
    },
}

/// An open class constructor awaiting its operands.
pub(super) struct ClassFrame {
    form: ClassForm,
    operands: Vec<ClassExpression>,
}

impl ClassFrame {
    fn new(form: ClassForm) -> Self {
        Self {
            form,
            operands: Vec::new(),
        }
    }

    /// Add an operand. The first reserves exactly the common count: one for
    /// a complement, quantifier or cardinality, two for an intersection or
    /// union, rather than the default four.
    fn push(&mut self, operand: ClassExpression) {
        if self.operands.capacity() == 0 {
            self.operands
                .reserve_exact(if self.is_n_ary() { 2 } else { 1 });
        }
        self.operands.push(operand);
    }

    fn is_n_ary(&self) -> bool {
        matches!(
            self.form,
            ClassForm::Boolean(BooleanOperator::Intersection | BooleanOperator::Union)
        )
    }

    fn accepts_operand(&self) -> bool {
        self.is_n_ary() || self.operands.is_empty()
    }

    fn finish(mut self) -> Result<ClassExpression, ReadError> {
        match self.form {
            ClassForm::Boolean(operator) => operator.finish_class(self.operands),
            ClassForm::Quantifier { some, property } => {
                let filler = self
                    .operands
                    .pop()
                    .ok_or(ReadError::Syntax("class restriction filler"))?;
                Ok(if some {
                    ClassExpression::object_some_values_from(property, filler)
                } else {
                    ClassExpression::object_all_values_from(property, filler)
                })
            }
            ClassForm::Cardinality {
                kind,
                count,
                property,
            } => {
                let filler = self.operands.pop();
                Ok(match kind {
                    CardinalityKind::Min => {
                        ClassExpression::object_min_cardinality(count, property, filler)
                    }
                    CardinalityKind::Max => {
                        ClassExpression::object_max_cardinality(count, property, filler)
                    }
                    CardinalityKind::Exact => {
                        ClassExpression::object_exact_cardinality(count, property, filler)
                    }
                })
            }
        }
    }
}

enum ClassHead {
    Complete(ClassExpression),
    Frame(ClassFrame),
}

impl<R: AsyncRead + Unpin> FunctionalReader<R> {
    pub(super) async fn class_expression(&mut self) -> Result<ClassExpression, ReadError> {
        let token = self.required("class expression").await?;
        self.class_expression_from(token).await
    }

    pub(super) async fn class_expression_from(
        &mut self,
        mut token: Token,
    ) -> Result<ClassExpression, ReadError> {
        let mut frames = std::mem::take(&mut self.class_frames);
        frames.clear();
        let mut nodes = 0;
        loop {
            let expression = if token == Token::Close {
                frames
                    .pop()
                    .ok_or(ReadError::Syntax("class expression"))?
                    .finish()?
            } else {
                if frames.last().is_some_and(|frame| !frame.accepts_operand()) {
                    return Err(ReadError::Syntax("one class filler or complement operand"));
                }
                if frames.len() == EXPRESSION_DEPTH {
                    return Err(ReadError::ClassExpressionLimit {
                        limit: EXPRESSION_DEPTH,
                        dimension: "nesting levels",
                    });
                }
                reserve_class_node(&mut nodes)?;
                if is_iri_token(&token) {
                    ClassExpression::named(self.expand(token)?)
                } else {
                    match self.class_head(token, &mut nodes, frames.len() + 1).await? {
                        ClassHead::Complete(expression) => expression,
                        ClassHead::Frame(frame) => {
                            frames.push(frame);
                            token = match self.ready_token() {
                                Some(token) => token,
                                None => {
                                    self.required("class operand or closing parenthesis")
                                        .await?
                                }
                            };
                            continue;
                        }
                    }
                }
            };
            let Some(frame) = frames.last_mut() else {
                self.class_frames = frames;
                return Ok(expression);
            };
            frame.push(expression);
            token = match self.ready_token() {
                Some(token) => token,
                None => {
                    self.required("class operand or closing parenthesis")
                        .await?
                }
            };
        }
    }

    async fn class_head(
        &mut self,
        token: Token,
        nodes: &mut usize,
        depth: usize,
    ) -> Result<ClassHead, ReadError> {
        let form = match &token {
            Token::Word(word) => match word.as_str() {
                "ObjectIntersectionOf" => BooleanOperator::Intersection,
                "ObjectUnionOf" => BooleanOperator::Union,
                "ObjectComplementOf" => BooleanOperator::Complement,
                "ObjectSomeValuesFrom" => return self.quantifier_head(true).await,
                "ObjectAllValuesFrom" => return self.quantifier_head(false).await,
                "ObjectMinCardinality"
                | "ObjectMaxCardinality"
                | "ObjectExactCardinality"
                | "ObjectHasValue"
                | "ObjectHasSelf"
                | "ObjectOneOf" => {
                    // Boxed like the data restrictions: these constructors
                    // nest property and individual parsers, and inlining
                    // their futures would enlarge every class expression's.
                    return Box::pin(self.object_constructor(word, nodes)).await;
                }
                "DataSomeValuesFrom"
                | "DataAllValuesFrom"
                | "DataHasValue"
                | "DataMinCardinality"
                | "DataMaxCardinality"
                | "DataExactCardinality" => {
                    // Boxed: data restrictions nest data ranges, and inlining
                    // that future would enlarge every class expression's.
                    return Box::pin(self.data_constructor(word, nodes, depth))
                        .await
                        .map(ClassHead::Complete);
                }
                _ if !word.contains(':') => return Err(ReadError::Unsupported(word.to_string())),
                _ => {
                    return self
                        .expand(token)
                        .map(ClassExpression::named)
                        .map(ClassHead::Complete);
                }
            },
            _ => {
                return self
                    .expand(token)
                    .map(ClassExpression::named)
                    .map(ClassHead::Complete);
            }
        };
        self.expect(Token::Open, "opening class expression parenthesis")
            .await?;
        Ok(ClassHead::Frame(ClassFrame::new(ClassForm::Boolean(form))))
    }

    /// The head of an object quantifier, the most common restriction. It
    /// awaits only single tokens; the rare inverse property is boxed, so
    /// the class-expression future stays small.
    async fn quantifier_head(&mut self, some: bool) -> Result<ClassHead, ReadError> {
        self.expect(Token::Open, "opening object expression parenthesis")
            .await?;
        let token = self.required("object property expression").await?;
        let property = if is_inverse_keyword(&token) {
            Box::pin(self.expand_property_expression(token)).await?
        } else {
            self.expand(token).map(ObjectPropertyExpression::named)?
        };
        Ok(ClassHead::Frame(ClassFrame::new(ClassForm::Quantifier {
            some,
            property,
        })))
    }

    async fn object_constructor(
        &mut self,
        keyword: &str,
        nodes: &mut usize,
    ) -> Result<ClassHead, ReadError> {
        self.expect(Token::Open, "opening object expression parenthesis")
            .await?;
        let expression = match keyword {
            "ObjectOneOf" => {
                let mut individuals = Vec::new();
                loop {
                    let token = self
                        .required("individual or closing enumeration parenthesis")
                        .await?;
                    if token == Token::Close {
                        break;
                    }
                    reserve_class_node(nodes)?;
                    individuals.push(self.expand_individual(token)?);
                }
                ClassExpression::object_one_of(individuals)
                    .map_err(|_| ReadError::Syntax("at least one enumeration individual"))?
            }
            "ObjectHasValue" | "ObjectHasSelf" => {
                let property = self.object_property_expression().await?;
                let expression = if keyword == "ObjectHasValue" {
                    ClassExpression::object_has_value(property, self.individual().await?)
                } else {
                    ClassExpression::object_has_self(property)
                };
                self.expect(Token::Close, "closing object restriction parenthesis")
                    .await?;
                expression
            }
            _ => {
                let count = self.cardinality().await?;
                let property = self.object_property_expression().await?;
                let kind = match keyword {
                    "ObjectMinCardinality" => CardinalityKind::Min,
                    "ObjectMaxCardinality" => CardinalityKind::Max,
                    "ObjectExactCardinality" => CardinalityKind::Exact,
                    _ => return Err(ReadError::Unsupported(keyword.to_owned())),
                };
                return Ok(ClassHead::Frame(ClassFrame::new(ClassForm::Cardinality {
                    kind,
                    count,
                    property,
                })));
            }
        };
        Ok(ClassHead::Complete(expression))
    }

    async fn data_constructor(
        &mut self,
        keyword: &str,
        nodes: &mut usize,
        depth: usize,
    ) -> Result<ClassExpression, ReadError> {
        self.expect(Token::Open, "opening data restriction parenthesis")
            .await?;
        let expression = match keyword {
            "DataSomeValuesFrom" | "DataAllValuesFrom" => {
                let mut properties = Vec::new();
                let mut token = self.required("data property or range").await?;
                while is_iri_token(&token) {
                    let next = self
                        .required("data property, range, or closing parenthesis")
                        .await?;
                    if next == Token::Close {
                        self.lookahead = Some(next);
                        break;
                    }
                    reserve_class_node(nodes)?;
                    properties.push(self.expand(token)?);
                    token = next;
                }
                if properties.is_empty() {
                    return Err(ReadError::Syntax(
                        "at least one data property before the data range",
                    ));
                }
                let range = self.class_data_range(token, nodes, depth).await?;
                if keyword == "DataSomeValuesFrom" {
                    ClassExpression::data_some_values_from(properties, range)
                } else {
                    ClassExpression::data_all_values_from(properties, range)
                }
                .map_err(|_| ReadError::Syntax("at least one data property"))?
            }
            "DataHasValue" => {
                let property = self.required_iri().await?;
                let token = self.required("literal value").await?;
                ClassExpression::data_has_value(property, self.literal(token).await?)
            }
            "DataMinCardinality" | "DataMaxCardinality" | "DataExactCardinality" => {
                let count = self.cardinality().await?;
                let property = self.required_iri().await?;
                let token = self
                    .required("data range or closing cardinality parenthesis")
                    .await?;
                let range = if token == Token::Close {
                    self.lookahead = Some(token);
                    None
                } else {
                    Some(self.class_data_range(token, nodes, depth).await?)
                };
                match keyword {
                    "DataMinCardinality" => {
                        ClassExpression::data_min_cardinality(count, property, range)
                    }
                    "DataMaxCardinality" => {
                        ClassExpression::data_max_cardinality(count, property, range)
                    }
                    _ => ClassExpression::data_exact_cardinality(count, property, range),
                }
            }
            _ => return Err(ReadError::Unsupported(keyword.to_owned())),
        };
        self.expect(Token::Close, "closing data restriction parenthesis")
            .await?;
        Ok(expression)
    }

    async fn class_data_range(
        &mut self,
        token: Token,
        nodes: &mut usize,
        depth: usize,
    ) -> Result<DataRange, ReadError> {
        self.data_range_from(token, nodes, depth)
            .await
            .map_err(|error| match error {
                ReadError::DataRangeLimit { limit, dimension } => {
                    ReadError::ClassExpressionLimit { limit, dimension }
                }
                error => error,
            })
    }

    async fn cardinality(&mut self) -> Result<Cardinality, ReadError> {
        let Token::Word(value) = self.required("nonnegative cardinality").await? else {
            return Err(ReadError::Syntax("nonnegative cardinality"));
        };
        Cardinality::try_new(value.into_string())
            .map_err(|_| ReadError::Syntax("nonnegative cardinality"))
    }
}

fn reserve_class_node(nodes: &mut usize) -> Result<(), ReadError> {
    if *nodes == EXPRESSION_NODES {
        return Err(ReadError::ClassExpressionLimit {
            limit: EXPRESSION_NODES,
            dimension: "nodes",
        });
    }
    *nodes += 1;
    Ok(())
}
