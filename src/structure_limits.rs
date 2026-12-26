//! [`StructureLimits`]: how much structure one event may have.

use std::num::NonZeroUsize;

/// Limits on the lists, nesting and nodes of one event, for
/// [`FunctionalReader`](crate::FunctionalReader) and
/// [`FunctionalWriter`](crate::FunctionalWriter). Give both the same limits,
/// and the reader takes what the writer writes.
///
/// The defaults take the axioms of large ontologies: 1,048,576 operands or
/// nodes, and 64 levels of nesting. What an event takes in memory is limited
/// in bytes, by
/// [`FunctionalReader::with_event_bytes_limit`](crate::FunctionalReader::with_event_bytes_limit)
/// and [`WriteLimits::event_bytes`](crate::WriteLimits::event_bytes).
///
/// ```
/// use std::num::NonZeroUsize;
/// use owl_functional_codec::StructureLimits;
///
/// let small = NonZeroUsize::new(1000).expect("not zero");
/// let limits = StructureLimits::new()
///     .with_list_operands(small)
///     .with_expression_nodes(small);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StructureLimits {
    pub(crate) class_operands: usize,
    pub(crate) chain_members: usize,
    pub(crate) list_operands: usize,
    pub(crate) expression_depth: usize,
    pub(crate) expression_nodes: usize,
    pub(crate) annotation_depth: usize,
    pub(crate) annotation_nodes: usize,
}

impl StructureLimits {
    /// The deepest nesting that can be allowed. A deeper one could exhaust
    /// the stack where a nested expression is written, compared or dropped.
    pub const MAX_DEPTH: usize = 256;

    const DEFAULT_COUNT: usize = 1 << 20;
    const DEFAULT_DEPTH: usize = 64;

    /// The default limits.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            class_operands: Self::DEFAULT_COUNT,
            chain_members: Self::DEFAULT_COUNT,
            list_operands: Self::DEFAULT_COUNT,
            expression_depth: Self::DEFAULT_DEPTH,
            expression_nodes: Self::DEFAULT_COUNT,
            annotation_depth: Self::DEFAULT_DEPTH,
            annotation_nodes: Self::DEFAULT_COUNT,
        }
    }

    /// The operands of one `EquivalentClasses`, `DisjointClasses` or
    /// `DisjointUnion` axiom. The class that a `DisjointUnion` defines does
    /// not count.
    #[must_use]
    pub const fn with_class_operands(mut self, limit: NonZeroUsize) -> Self {
        self.class_operands = limit.get();
        self
    }

    /// The members of one `ObjectPropertyChain`.
    #[must_use]
    pub const fn with_chain_members(mut self, limit: NonZeroUsize) -> Self {
        self.chain_members = limit.get();
        self
    }

    /// The operands of every other list in an axiom: the properties of an
    /// equivalence or disjointness axiom, the individuals of a
    /// `SameIndividual` or `DifferentIndividuals`, and the properties of a
    /// `HasKey`, object and data properties together.
    #[must_use]
    pub const fn with_list_operands(mut self, limit: NonZeroUsize) -> Self {
        self.list_operands = limit.get();
        self
    }

    /// The nesting levels of one class expression or data range. More than
    /// [`Self::MAX_DEPTH`] is lowered to it.
    #[must_use]
    pub const fn with_expression_depth(mut self, limit: NonZeroUsize) -> Self {
        self.expression_depth = Self::depth(limit);
        self
    }

    /// The nodes of one class expression or data range, with the members of
    /// its enumerations, its data property lists and its facets.
    #[must_use]
    pub const fn with_expression_nodes(mut self, limit: NonZeroUsize) -> Self {
        self.expression_nodes = limit.get();
        self
    }

    /// The nesting levels of an annotation. More than [`Self::MAX_DEPTH`] is
    /// lowered to it.
    #[must_use]
    pub const fn with_annotation_depth(mut self, limit: NonZeroUsize) -> Self {
        self.annotation_depth = Self::depth(limit);
        self
    }

    /// The annotations of one axiom, or of one ontology annotation with those
    /// nested in it.
    #[must_use]
    pub const fn with_annotation_nodes(mut self, limit: NonZeroUsize) -> Self {
        self.annotation_nodes = limit.get();
        self
    }

    const fn depth(limit: NonZeroUsize) -> usize {
        if limit.get() < Self::MAX_DEPTH {
            limit.get()
        } else {
            Self::MAX_DEPTH
        }
    }
}

impl Default for StructureLimits {
    fn default() -> Self {
        Self::new()
    }
}
