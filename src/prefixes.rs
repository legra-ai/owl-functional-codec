//! The document prefix table, backed by [`iri_namespace::PrefixMap`].

use std::collections::HashMap;

use iri_namespace::{Abbreviation, NameSyntax, PrefixLabel, PrefixMap, RedeclarationPolicy};
use iri_rfc3987::Iri;

use crate::{ReadError, event_budget::EventBudget, lexer::Token, word::Word};

/// The prefixes OWL 2 Functional-Style Syntax predefines (§2.4). A document
/// may declare them again only with exactly these namespaces (OWL 2
/// Structural Specification §3.7).
const STANDARD: [(&str, &str); 4] = [
    ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
    ("rdfs", "http://www.w3.org/2000/01/rdf-schema#"),
    ("owl", "http://www.w3.org/2002/07/owl#"),
    ("xsd", "http://www.w3.org/2001/XMLSchema#"),
];

/// The syntax whose prefix and local-name grammar this codec follows
/// (SPARQL 1.0 `PN_PREFIX` and `PN_LOCAL`, no escapes).
const SYNTAX: NameSyntax = NameSyntax::OwlFunctional;

/// Why a prefix declaration was refused.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum PrefixRejection {
    /// Not a `PN_PREFIX`, reserved, or already declared.
    Declaration,
    /// The document already holds the maximum number of declarations.
    Limit,
}

/// A bound prefix and its namespace as an absolute IRI, which expansion
/// extends without parsing it again.
struct Binding {
    label: PrefixLabel<String>,
    namespace: Iri<String>,
}

impl Binding {
    /// Whether this binding's label is `prefix`.
    fn labels(&self, prefix: &str) -> bool {
        let label = self.label.as_str().as_bytes();
        let prefix = prefix.as_bytes();
        label.len() == prefix.len() && label.iter().zip(prefix).all(|(a, b)| a == b)
    }
}

/// A bounded prefix table for one document.
pub(crate) struct PrefixTable {
    map: PrefixMap,
    /// The same bindings as `map`, for expansion. Bounded: the standard
    /// prefixes plus at most `limit` declarations.
    bindings: Vec<Binding>,
    /// Indices into `bindings` by label, once there are more than
    /// [`Self::MAX_SCANNED`]. Bounded as `bindings` is.
    by_label: HashMap<String, usize>,
    declared: usize,
    limit: usize,
}

impl PrefixTable {
    /// The syntax the table abbreviates and expands names in.
    pub(crate) const SYNTAX: NameSyntax = SYNTAX;

    /// The most declarations [`Self::into_standard`] removes: each removal
    /// costs time in proportion to the bindings left.
    const MAX_FORGOTTEN: usize = 16;

    /// The most bindings searched one after another for a label.
    const MAX_SCANNED: usize = 32;

    /// The reader's table: the standard prefixes are bound but not counted,
    /// and no other prefix may be declared until [`Self::set_limit`].
    pub(crate) fn with_standard() -> Self {
        let mut table = Self::empty(0);
        for (label, namespace) in STANDARD {
            let label = PrefixLabel::try_new(label.to_owned()).expect("standard prefix label");
            let namespace = Iri::parse_owned(namespace.to_owned()).expect("standard namespace");
            table.insert(label, namespace);
        }
        table
    }

    /// Admit at most `limit` declarations.
    pub(crate) fn set_limit(&mut self, limit: usize) {
        self.limit = limit;
    }

    /// This table without the prefixes a document declared, as
    /// [`Self::with_standard`] builds it. `None` when the document declared
    /// so many that a new table costs less time and memory.
    pub(crate) fn into_standard(mut self) -> Option<Self> {
        if self.declared > Self::MAX_FORGOTTEN {
            return None;
        }
        for binding in self.bindings.drain(STANDARD.len()..) {
            self.map.undeclare(binding.label.as_str());
        }
        self.declared = 0;
        Some(self)
    }

    /// The writer's table: the standard prefixes abbreviate without a
    /// declaration, and the document may declare `limit` others.
    pub(crate) fn for_writing(limit: usize) -> Self {
        let mut table = Self::with_standard();
        table.set_limit(limit);
        table
    }

    fn empty(limit: usize) -> Self {
        Self {
            map: PrefixMap::new(RedeclarationPolicy::Reject),
            bindings: Vec::new(),
            by_label: HashMap::new(),
            declared: 0,
            limit,
        }
    }

    /// Check that `name` may be declared next.
    pub(crate) fn admit(&self, name: &str) -> Result<PrefixLabel<String>, PrefixRejection> {
        let label = PrefixLabel::try_new(name.to_owned())
            .ok()
            .filter(|label| SYNTAX.accepts_prefix(label))
            .ok_or(PrefixRejection::Declaration)?;
        if Self::is_standard(name) || self.map.get(name).is_some() {
            return Err(PrefixRejection::Declaration);
        }
        if self.declared == self.limit {
            return Err(PrefixRejection::Limit);
        }
        Ok(label)
    }

    /// Bind a label returned by [`Self::admit`].
    pub(crate) fn bind(&mut self, label: PrefixLabel<String>, namespace: Iri<String>) {
        self.insert(label, namespace);
        self.declared += 1;
    }

    fn insert(&mut self, label: PrefixLabel<String>, namespace: Iri<String>) {
        self.bindings.push(Binding {
            label: label.clone(),
            namespace: namespace.clone(),
        });
        if self.bindings.len() > Self::MAX_SCANNED {
            let indexed = self.by_label.len();
            let added = self.bindings.iter().enumerate().skip(indexed);
            self.by_label
                .extend(added.map(|(index, binding)| (binding.label.as_str().to_owned(), index)));
        }
        self.map
            .declare(label, namespace)
            .expect("an admitted or standard label is unbound");
    }

    /// The IRI a full-IRI or prefixed-name token denotes.
    pub(crate) fn expand_token(
        &self,
        token: Token,
        token_bytes: usize,
        budget: &mut EventBudget,
    ) -> Result<Iri<String>, ReadError> {
        match token {
            Token::FullIri(iri) => budget.charge(iri.as_str().len()).map(|()| iri),
            Token::Word(name) => self.expand(&name, token_bytes, budget),
            _ => Err(ReadError::Syntax("IRI")),
        }
    }

    /// Expand an abbreviated IRI the lexer read, bounding the expansion by
    /// `token_bytes` and charging it to `budget`.
    ///
    /// The lexer validated the prefix as a `PN_PREFIX` and the local part
    /// as a SPARQL 1.0 `PN_LOCAL`, which has no escapes, so the local part
    /// is its own suffix. The prefix is found among few bindings
    /// without hashing, and only the namespace's last component is read
    /// again with the local part: every namespace was parsed when it was
    /// bound.
    pub(crate) fn expand(
        &self,
        name: &Word,
        token_bytes: usize,
        budget: &mut EventBudget,
    ) -> Result<Iri<String>, ReadError> {
        match name.parts() {
            // A blank node is lexed as `_:label`; `_` is no `PN_PREFIX`.
            Some(("_", _)) => Err(ReadError::Syntax("IRI, not a blank node")),
            Some((prefix, local)) => self.expand_parts(prefix, local, token_bytes, budget),
            None => Err(ReadError::Syntax("abbreviated IRI")),
        }
    }

    /// [`Self::expand`] for a name already split at its colon.
    pub(crate) fn expand_parts(
        &self,
        prefix: &str,
        local: &str,
        token_bytes: usize,
        budget: &mut EventBudget,
    ) -> Result<Iri<String>, ReadError> {
        // `prefix:` alone is a prefixName; abbreviatedIRI needs a local part.
        if local.is_empty() {
            return Err(ReadError::Syntax("SPARQL 1.0 abbreviated IRI"));
        }
        let binding = self
            .binding(prefix)
            .ok_or_else(|| ReadError::UnknownPrefix(prefix.to_owned()))?;
        let namespace = binding.namespace.as_str().len();
        if namespace > token_bytes || local.len() > token_bytes - namespace {
            return Err(ReadError::TokenLimit { limit: token_bytes });
        }
        budget.charge(namespace + local.len())?;
        binding
            .namespace
            .with_suffix(local)
            .map_err(|_| ReadError::Syntax("absolute RFC 3987 IRI"))
    }

    /// The binding of `prefix`. Declared bindings, which a document uses
    /// most, are searched before the standard ones, and labels are compared
    /// inline: a `memcmp` call per candidate label dominated expansion.
    /// Many bindings are hashed instead, so that a name costs no more in a
    /// document that declares thousands of prefixes.
    fn binding(&self, prefix: &str) -> Option<&Binding> {
        if !self.by_label.is_empty() {
            let index = *self.by_label.get(prefix)?;
            return self.bindings.get(index);
        }
        self.bindings
            .iter()
            .rev()
            .find(|binding| binding.labels(prefix))
    }

    /// Abbreviate `iri` with the longest bound namespace: a prefixed name
    /// when the local part is a SPARQL 1.0 `PN_LOCAL`, else the full IRI.
    pub(crate) fn abbreviate<'a>(&'a self, iri: &'a str) -> Abbreviation<'a> {
        self.map.abbreviate_str(iri, SYNTAX)
    }

    /// Whether `local` is written as itself in a prefixed name: SPARQL 1.0
    /// `PN_LOCAL` has no escapes, so a valid local name is its own lexical
    /// form.
    pub(crate) fn writes_local_verbatim(local: &str) -> bool {
        SYNTAX
            .local_grammar()
            .and_then(|grammar| grammar.escape(local).ok())
            .is_some_and(|escaped| escaped.as_str() == local)
    }

    /// Whether a declared namespace strictly extends `namespace`.
    pub(crate) fn extends(&self, namespace: &str) -> bool {
        self.map.iter().any(|binding| {
            let other = binding.namespace().as_str();
            other.len() > namespace.len() && other.starts_with(namespace)
        })
    }

    /// The namespace OWL 2 predefines for `name`, if it is a standard prefix.
    pub(crate) fn standard_namespace(name: &str) -> Option<&'static str> {
        STANDARD
            .iter()
            .find(|(label, _)| *label == name)
            .map(|(_, namespace)| *namespace)
    }

    fn is_standard(name: &str) -> bool {
        STANDARD.iter().any(|(label, _)| *label == name)
    }
}
