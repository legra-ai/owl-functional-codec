//! Data-range arity in functional syntax (OWL 2 §7, §8.4).
//!
//! Functional syntax spells an n-ary datatype by its IRI alone; the number of
//! data properties in `DataSomeValuesFrom`/`DataAllValuesFrom` gives its
//! arity. The reader parses every range as unary and then lifts it to the
//! property count here.

use owl_structural_model::{DataArity, DataRange};

use crate::ReadError;

const UNARY_ONLY_RANGE: &str = "a data range of arity equal to the number of data properties (DataOneOf and \
     DatatypeRestriction are unary)";

/// Lift a range parsed as unary to the arity of its restriction.
pub(crate) trait DataRangeArity: Sized {
    /// Return the range at `properties` arity; one property keeps it unary.
    fn at_property_count(self, properties: usize) -> Result<Self, ReadError>;
}

impl DataRangeArity for DataRange {
    fn at_property_count(self, properties: usize) -> Result<Self, ReadError> {
        let arity = DataArity::try_new(properties)
            .map_err(|_| ReadError::Syntax("at least one data property"))?;
        if arity.is_unary() {
            return Ok(self);
        }
        self.lift(arity)
    }
}

trait LiftArity: Sized {
    /// A copy of this range at `arity`. Lifting from a reference copies each
    /// name once, whatever the nesting.
    fn lift(&self, arity: DataArity) -> Result<Self, ReadError>;
}

impl LiftArity for DataRange {
    fn lift(&self, arity: DataArity) -> Result<Self, ReadError> {
        match self {
            Self::Datatype(datatype) => Self::nary_datatype(datatype.clone(), arity)
                .map_err(|_| ReadError::Syntax(UNARY_ONLY_RANGE)),
            Self::NaryDatatype { .. } if self.arity() == arity => Ok(self.clone()),
            Self::DataIntersectionOf(operands) => {
                Self::data_intersection_of(lift_operands(operands, arity)?)
                    .map_err(|_| ReadError::Syntax(UNARY_ONLY_RANGE))
            }
            Self::DataUnionOf(operands) => Self::data_union_of(lift_operands(operands, arity)?)
                .map_err(|_| ReadError::Syntax(UNARY_ONLY_RANGE)),
            Self::DataComplementOf(operand) => Ok(Self::data_complement_of(operand.lift(arity)?)),
            Self::NaryDatatype { .. } | Self::DataOneOf(_) | Self::DatatypeRestriction { .. } => {
                Err(ReadError::Syntax(UNARY_ONLY_RANGE))
            }
        }
    }
}

fn lift_operands(operands: &[DataRange], arity: DataArity) -> Result<Vec<DataRange>, ReadError> {
    // bounded: operands of one data range, already admitted by the reader's
    // data-range node budget.
    operands.iter().map(|operand| operand.lift(arity)).collect()
}
