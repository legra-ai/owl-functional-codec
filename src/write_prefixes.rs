//! The writer's prefixes and the names it writes with them.

use iri_namespace::{
    Abbreviator, IriForm, IriPlace, PrefixBinding, PrefixLabel, PrefixMap, PrefixedName,
    RedeclarationPolicy,
};
use iri_rfc3987::Iri;

use crate::prefixes::{PrefixRejection, PrefixTable, SYNTAX};

/// The prefixes of the document being written: the standard ones, which need
/// no declaration, and at most `limit` others.
pub(crate) struct WritePrefixes {
    names: Abbreviator,
    declared: usize,
    limit: usize,
}

impl WritePrefixes {
    /// The standard prefixes, with room for `limit` declarations.
    pub(crate) fn new(limit: usize) -> Self {
        let mut map = PrefixMap::new(RedeclarationPolicy::Reject);
        for (label, namespace) in PrefixTable::standard() {
            map.declare(label, namespace)
                .expect("the standard labels are distinct");
        }
        Self {
            names: Abbreviator::new(map, SYNTAX),
            declared: 0,
            limit,
        }
    }

    /// Check that `name` may be declared next.
    pub(crate) fn admit(&self, name: &str) -> Result<PrefixLabel<String>, PrefixRejection> {
        PrefixTable::admit_to(self.names.prefixes(), name, self.declared == self.limit)
    }

    /// Bind a label returned by [`Self::admit`].
    pub(crate) fn bind(&mut self, label: PrefixLabel<String>, namespace: Iri<String>) {
        self.names
            .declare_binding(PrefixBinding::new(label, namespace))
            .expect("an admitted label is unbound");
        self.declared += 1;
    }

    /// The prefixed name of `iri`, or `None` when it is written in full.
    #[inline]
    pub(crate) fn name<'a>(
        &'a mut self,
        iri: &'a str,
        place: IriPlace,
    ) -> Option<PrefixedName<'a>> {
        match self.names.abbreviate(iri, place) {
            IriForm::Prefixed(name) => Some(name),
            _ => None,
        }
    }
}
