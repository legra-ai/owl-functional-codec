//! The writer's memory of the namespace the previous IRI abbreviated with.

use iri_namespace::{Abbreviation, PrefixLabel};

use crate::prefixes::PrefixTable;

/// A namespace that abbreviated an earlier IRI and that no other declared
/// namespace extends, so the longest-namespace match for any IRI starting
/// with it is this namespace itself.
struct Leaf {
    label: PrefixLabel<String>,
    namespace: String,
}

/// Skips the namespace trie for consecutive IRIs in the same namespace.
///
/// A hit yields exactly what [`PrefixTable::abbreviate`] would: the cached
/// namespace is the deepest declared namespace for every IRI it prefixes, and
/// the local part is checked with the same grammar.
#[derive(Default)]
pub(crate) struct NamespaceCache {
    leaf: Option<Leaf>,
}

/// A prefixed name produced from the cache.
pub(crate) struct CachedName<'a> {
    pub(crate) prefix: &'a str,
    pub(crate) local: &'a str,
}

impl NamespaceCache {
    /// The length of the cached namespace when it abbreviates `iri`.
    pub(crate) fn hit(&self, iri: &str) -> Option<usize> {
        let leaf = self.leaf.as_ref()?;
        let local = iri.strip_prefix(leaf.namespace.as_str())?;
        PrefixTable::writes_local_verbatim(local).then_some(leaf.namespace.len())
    }

    /// The prefixed name for `iri` after [`Self::hit`] returned `namespace`.
    pub(crate) fn name<'a>(&'a self, iri: &'a str, namespace: usize) -> CachedName<'a> {
        let leaf = self.leaf.as_ref().expect("a hit has a cached namespace");
        CachedName {
            prefix: leaf.label.as_str(),
            local: &iri[namespace..],
        }
    }

    /// Remember the namespace of `abbreviation`, an abbreviation of `iri`,
    /// unless another declared namespace extends it.
    pub(crate) fn learn(&mut self, table: &PrefixTable, iri: &str, abbreviation: &Abbreviation) {
        let Abbreviation::Prefixed { prefix, local } = abbreviation else {
            return;
        };
        let namespace = &iri[..iri.len() - local.as_str().len()];
        if PrefixTable::writes_local_verbatim(local.as_str()) && !table.extends(namespace) {
            self.leaf = Some(Leaf {
                label: (*prefix).clone(),
                namespace: namespace.to_owned(),
            });
        }
    }

    /// Forget the cached namespace; a new declaration may extend it.
    pub(crate) fn clear(&mut self) {
        self.leaf = None;
    }
}
