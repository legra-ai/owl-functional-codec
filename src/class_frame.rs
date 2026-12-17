//! [`ClassFrame`]: an open class constructor awaiting its operands.

use owl_structural_model::{Cardinality, ClassExpression, ObjectPropertyExpression};

use crate::{BooleanOperator, ReadError};

/// Which object cardinality restriction a frame builds.
pub(crate) enum CardinalityKind {
    Min,
    Max,
    Exact,
}

/// The n-ary boolean class constructors.
pub(crate) enum NaryClass {
    Intersection,
    Union,
}

/// An open class constructor. Single-operand constructors hold their
/// operand boxed, as the model stores it, so finishing one moves no
/// expression and allocates nothing more.
pub(crate) enum ClassFrame {
    Nary {
        class: NaryClass,
        operands: Vec<ClassExpression>,
    },
    Complement {
        operand: Option<Box<ClassExpression>>,
    },
    Quantifier {
        some: bool,
        property: ObjectPropertyExpression,
        filler: Option<Box<ClassExpression>>,
    },
    Cardinality {
        kind: CardinalityKind,
        count: Cardinality,
        property: ObjectPropertyExpression,
        filler: Option<Box<ClassExpression>>,
    },
}

impl ClassFrame {
    pub(crate) fn boolean(operator: BooleanOperator) -> Self {
        let class = match operator {
            BooleanOperator::Intersection => NaryClass::Intersection,
            BooleanOperator::Union => NaryClass::Union,
            BooleanOperator::Complement => return Self::Complement { operand: None },
        };
        Self::Nary {
            class,
            operands: Vec::new(),
        }
    }

    pub(crate) fn quantifier(some: bool, property: ObjectPropertyExpression) -> Self {
        Self::Quantifier {
            some,
            property,
            filler: None,
        }
    }

    pub(crate) fn cardinality(
        kind: CardinalityKind,
        count: Cardinality,
        property: ObjectPropertyExpression,
    ) -> Self {
        Self::Cardinality {
            kind,
            count,
            property,
            filler: None,
        }
    }

    /// The single-operand slot, if this constructor has one.
    fn slot(&mut self) -> Option<&mut Option<Box<ClassExpression>>> {
        match self {
            Self::Nary { .. } => None,
            Self::Complement { operand: slot }
            | Self::Quantifier { filler: slot, .. }
            | Self::Cardinality { filler: slot, .. } => Some(slot),
        }
    }

    /// Add an operand that [`Self::accepts_operand`] admitted. An n-ary
    /// constructor's first operand reserves exactly two, the common count,
    /// rather than the default four.
    pub(crate) fn push(&mut self, operand: ClassExpression) {
        if let Self::Nary { operands, .. } = self {
            if operands.capacity() == 0 {
                operands.reserve_exact(2);
            }
            operands.push(operand);
        } else if let Some(slot) = self.slot() {
            *slot = Some(Box::new(operand));
        }
    }

    pub(crate) fn accepts_operand(&mut self) -> bool {
        self.slot().is_none_or(|slot| slot.is_none())
    }

    pub(crate) fn finish(self) -> Result<ClassExpression, ReadError> {
        match self {
            Self::Nary { class, operands } => match class {
                NaryClass::Intersection => ClassExpression::object_intersection_of(operands),
                NaryClass::Union => ClassExpression::object_union_of(operands),
            }
            .map_err(|_| ReadError::Syntax("at least two boolean class operands")),
            Self::Complement { operand } => operand
                .map(ClassExpression::ObjectComplementOf)
                .ok_or(ReadError::Syntax("one class complement operand")),
            Self::Quantifier {
                some,
                property,
                filler,
            } => {
                let filler = filler.ok_or(ReadError::Syntax("class restriction filler"))?;
                Ok(if some {
                    ClassExpression::ObjectSomeValuesFrom { property, filler }
                } else {
                    ClassExpression::ObjectAllValuesFrom { property, filler }
                })
            }
            Self::Cardinality {
                kind,
                count: cardinality,
                property,
                filler,
            } => {
                let filler = filler.unwrap_or_else(|| Box::new(ClassExpression::thing()));
                Ok(match kind {
                    CardinalityKind::Min => ClassExpression::ObjectMinCardinality {
                        cardinality,
                        property,
                        filler,
                    },
                    CardinalityKind::Max => ClassExpression::ObjectMaxCardinality {
                        cardinality,
                        property,
                        filler,
                    },
                    CardinalityKind::Exact => ClassExpression::ObjectExactCardinality {
                        cardinality,
                        property,
                        filler,
                    },
                })
            }
        }
    }
}
