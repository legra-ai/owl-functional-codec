use owl_structural_model::{Cardinality, ClassExpression, ObjectPropertyExpression};
use tokio::io::AsyncRead;

use super::{BooleanOperator, CLASS_EXPRESSION_DEPTH, CLASS_EXPRESSION_NODES, ReadError};
use super::{FunctionalReader, Token};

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

struct ClassFrame {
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

    fn accepts_operand(&self) -> bool {
        matches!(
            self.form,
            ClassForm::Boolean(BooleanOperator::Intersection | BooleanOperator::Union)
        ) || self.operands.is_empty()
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
        let mut frames: Vec<ClassFrame> = Vec::new();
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
                if frames.len() == CLASS_EXPRESSION_DEPTH {
                    return Err(ReadError::ClassExpressionLimit {
                        limit: CLASS_EXPRESSION_DEPTH,
                        dimension: "nesting levels",
                    });
                }
                reserve_class_node(&mut nodes)?;
                match self.class_head(token, &mut nodes).await? {
                    ClassHead::Complete(expression) => expression,
                    ClassHead::Frame(frame) => {
                        frames.push(frame);
                        token = self
                            .required("class operand or closing parenthesis")
                            .await?;
                        continue;
                    }
                }
            };
            let Some(frame) = frames.last_mut() else {
                return Ok(expression);
            };
            frame.operands.push(expression);
            token = self
                .required("class operand or closing parenthesis")
                .await?;
        }
    }

    async fn class_head(
        &mut self,
        token: Token,
        nodes: &mut usize,
    ) -> Result<ClassHead, ReadError> {
        let form = match &token {
            Token::Word(word) => match word.as_str() {
                "ObjectIntersectionOf" => BooleanOperator::Intersection,
                "ObjectUnionOf" => BooleanOperator::Union,
                "ObjectComplementOf" => BooleanOperator::Complement,
                "ObjectSomeValuesFrom"
                | "ObjectAllValuesFrom"
                | "ObjectMinCardinality"
                | "ObjectMaxCardinality"
                | "ObjectExactCardinality"
                | "ObjectHasValue"
                | "ObjectHasSelf"
                | "ObjectOneOf" => return self.object_constructor(word, nodes).await,
                _ if !word.contains(':') => return Err(ReadError::Unsupported(word.clone())),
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
                    ClassExpression::object_has_value(property, self.named_individual().await?)
                } else {
                    ClassExpression::object_has_self(property)
                };
                self.expect(Token::Close, "closing object restriction parenthesis")
                    .await?;
                expression
            }
            "ObjectSomeValuesFrom" | "ObjectAllValuesFrom" => {
                let property = self.object_property_expression().await?;
                return Ok(ClassHead::Frame(ClassFrame::new(ClassForm::Quantifier {
                    some: keyword == "ObjectSomeValuesFrom",
                    property,
                })));
            }
            _ => {
                let Token::Word(value) = self.required("nonnegative cardinality").await? else {
                    return Err(ReadError::Syntax("nonnegative cardinality"));
                };
                let count = Cardinality::try_new(value)
                    .map_err(|_| ReadError::Syntax("nonnegative cardinality"))?;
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
}

fn reserve_class_node(nodes: &mut usize) -> Result<(), ReadError> {
    if *nodes == CLASS_EXPRESSION_NODES {
        return Err(ReadError::ClassExpressionLimit {
            limit: CLASS_EXPRESSION_NODES,
            dimension: "nodes",
        });
    }
    *nodes += 1;
    Ok(())
}
