//! The sizes the caller's memory budget allows the input buffer.

use memory_budget::reader::{MemoryBudget, MemoryBudgetError};

/// How large the input buffer starts and how far it may grow, in bytes.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct MemoryPlan {
    /// The buffer before the source has filled it.
    first_input: usize,
    /// The size up to which reads that fill the buffer double it.
    max_input: usize,
}

impl MemoryPlan {
    /// The smallest budget.
    pub(crate) const MINIMUM: MemoryBudget = MemoryBudget::new(512);
    /// The budget of a reader that was given none.
    pub(crate) const DEFAULT: MemoryBudget = MemoryBudget::new(Self::FIRST_INPUT);
    /// The plan for [`Self::DEFAULT`].
    pub(crate) const DEFAULT_PLAN: Self = Self {
        first_input: Self::FIRST_INPUT,
        max_input: Self::FIRST_INPUT,
    };

    /// The largest first buffer, so that a slow source never pays for a
    /// large budget.
    pub(crate) const FIRST_INPUT: usize = 8192;

    /// Plan for `budget`, refused below [`Self::MINIMUM`]. The input buffer
    /// is the reader's only working buffer, so it gets all of it.
    pub(crate) fn try_new(budget: MemoryBudget) -> Result<Self, MemoryBudgetError> {
        let max_input = budget.at_least(Self::MINIMUM)?.bytes();
        Ok(Self {
            first_input: max_input.min(Self::FIRST_INPUT),
            max_input,
        })
    }

    /// The first size of the buffer.
    pub(crate) const fn first_input(self) -> usize {
        self.first_input
    }

    /// The size up to which the buffer may grow.
    pub(crate) const fn max_input(self) -> usize {
        self.max_input
    }
}

#[cfg(test)]
mod tests {
    use super::{MemoryBudget, MemoryPlan};

    fn sizes(budget: usize) -> (usize, usize) {
        let plan = MemoryPlan::try_new(MemoryBudget::new(budget)).unwrap();
        (plan.first_input(), plan.max_input())
    }

    #[test]
    fn a_budget_below_the_minimum_is_refused() {
        let error = MemoryPlan::try_new(MemoryBudget::new(511)).unwrap_err();
        assert_eq!(error.requested().bytes(), 511);
        assert_eq!(error.minimum(), MemoryPlan::MINIMUM);
    }

    #[test]
    fn the_whole_budget_goes_to_the_input_buffer() {
        assert_eq!(sizes(512), (512, 512));
        assert_eq!(sizes(8192), (8192, 8192));
        assert_eq!(sizes(1 << 16), (8192, 1 << 16));
        let default = MemoryPlan::try_new(MemoryPlan::DEFAULT).unwrap();
        assert_eq!(default, MemoryPlan::DEFAULT_PLAN);
    }
}
