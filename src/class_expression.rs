use owl_structural_model::{
    Cardinality, ClassExpression, DataRange, ObjectPropertyExpression, UnaryDataRange,
};

use crate::class_frame::{CardinalityKind, ClassFrame};
use crate::data_range_arity::DataRangeArity;
use tokio::io::AsyncRead;

use super::{BooleanOperator, ReadError, UNARY_DATA_RANGE};
use super::{FunctionalReader, Token, is_inverse_keyword, is_iri_token};

enum ClassHead {
    Complete(ClassExpression),
    Frame(ClassFrame),
}

impl<R: AsyncRead + Unpin + Send> FunctionalReader<R> {
    pub(super) async fn class_expression(&mut self) -> Result<ClassExpression, ReadError> {
        if let Some(expression) = self.buffered_class_expression() {
            return Ok(expression);
        }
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
                if frames
                    .last_mut()
                    .is_some_and(|frame| !frame.accepts_operand())
                {
                    return Err(ReadError::Syntax("one class filler or complement operand"));
                }
                if frames.len() == self.structure.expression_depth {
                    return Err(ReadError::ClassExpressionLimit {
                        limit: self.structure.expression_depth,
                        dimension: "nesting levels",
                    });
                }
                self.reserve_class_node(&mut nodes)?;
                if is_iri_token(&token) {
                    ClassExpression::named(self.expand(token)?)
                } else {
                    match self.class_head(token, &mut nodes, frames.len() + 1).await? {
                        ClassHead::Complete(expression) => expression,
                        ClassHead::Frame(frame) => {
                            self.event_budget.charge(0)?;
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
                _ if !word.is_prefixed() => return Err(ReadError::Unsupported(word.to_string())),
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
        Ok(ClassHead::Frame(ClassFrame::boolean(form)))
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
        Ok(ClassHead::Frame(ClassFrame::quantifier(some, property)))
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
                    self.reserve_class_node(nodes)?;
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
                return Ok(ClassHead::Frame(ClassFrame::cardinality(
                    kind, count, property,
                )));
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
                    // Expanded before the next token is read, so that an
                    // error is reported at this one.
                    let iri = self.expand(token)?;
                    let next = self
                        .required("data property, range, or closing parenthesis")
                        .await?;
                    if next == Token::Close {
                        self.lookahead = Some(next);
                        token = Token::FullIri(iri);
                        break;
                    }
                    self.reserve_class_node(nodes)?;
                    properties.push(iri);
                    token = next;
                }
                if properties.is_empty() {
                    return Err(ReadError::Syntax(
                        "at least one data property before the data range",
                    ));
                }
                let range = self
                    .class_data_range(token, nodes, depth)
                    .await?
                    .at_property_count(properties.len())?;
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
                    Some(
                        UnaryDataRange::try_new(self.class_data_range(token, nodes, depth).await?)
                            .map_err(|_| ReadError::Syntax(UNARY_DATA_RANGE))?,
                    )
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

    fn reserve_class_node(&self, nodes: &mut usize) -> Result<(), ReadError> {
        let limit = self.structure.expression_nodes;
        if *nodes == limit {
            return Err(ReadError::ClassExpressionLimit {
                limit,
                dimension: "nodes",
            });
        }
        *nodes += 1;
        Ok(())
    }

    async fn cardinality(&mut self) -> Result<Cardinality, ReadError> {
        let Token::Word(value) = self.required("nonnegative cardinality").await? else {
            return Err(ReadError::Syntax("nonnegative cardinality"));
        };
        self.event_budget.charge(value.len())?;
        Cardinality::try_new(value.into_string())
            .map_err(|_| ReadError::Syntax("nonnegative cardinality"))
    }
}
