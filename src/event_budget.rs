//! [`EventBudget`]: how much one event may hold.

use crate::ReadError;

/// The size of the event being read, checked before the event grows.
///
/// The operand and node limits count names, not bytes, and a short prefixed
/// name can stand for a long namespace. This bounds the bytes of an event
/// whatever its shape.
#[derive(Clone, Copy, Debug)]
pub(crate) struct EventBudget {
    limit: usize,
    used: usize,
}

impl EventBudget {
    /// The least default limit.
    const DEFAULT: usize = 64 << 20;

    /// Bytes charged for the structure around a name, literal or nested
    /// expression.
    const STRUCTURE: usize = 256;

    pub(crate) const fn new(limit: usize) -> Self {
        Self { limit, used: 0 }
    }

    /// The default for tokens of at most `token_bytes`: a few of the longest
    /// tokens always fit.
    pub(crate) fn for_tokens(token_bytes: usize) -> Self {
        Self::new(Self::DEFAULT.max(token_bytes.saturating_mul(4)))
    }

    /// Forget the previous event.
    pub(crate) const fn start_event(&mut self) {
        self.used = 0;
    }

    /// Count a part of the event with `text` bytes of its own.
    #[inline]
    pub(crate) const fn charge(&mut self, text: usize) -> Result<(), ReadError> {
        let used = self
            .used
            .saturating_add(text)
            .saturating_add(Self::STRUCTURE);
        if used > self.limit {
            return Err(ReadError::EventLimit { limit: self.limit });
        }
        self.used = used;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use owl_structural_model::{ClassExpression, DataRange, FacetRestriction, OwlLiteral};

    use super::EventBudget;

    #[test]
    fn the_charge_covers_the_structure() {
        for size in [
            size_of::<ClassExpression>(),
            size_of::<DataRange>(),
            // A facet and its literal are charged separately.
            size_of::<FacetRestriction>() / 2,
            size_of::<OwlLiteral>(),
        ] {
            assert!(size <= EventBudget::STRUCTURE, "{size}");
        }
    }

    #[test]
    fn a_new_event_has_the_whole_budget() {
        let mut budget = EventBudget::new(500);
        assert!(budget.charge(100).is_ok());
        assert!(budget.charge(0).is_err());
        assert!(budget.charge(usize::MAX).is_err());
        budget.start_event();
        assert!(budget.charge(244).is_ok());
    }
}
