//! The document prefix table, backed by [`iri_namespace::PrefixMap`].

use iri_namespace::{
    Abbreviation, LocalGrammar, NameSyntax, PrefixLabel, PrefixMap, RedeclarationPolicy,
};
use iri_rfc3987::Iri;

use crate::{ReadError, checked_iri, lexer::Token, word::Word};

/// The prefixes OWL 2 Functional-Style Syntax predefines (§2.4). A document
/// may not redeclare them.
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
    declared: usize,
    limit: usize,
}

impl PrefixTable {
    /// The syntax the table abbreviates and expands names in.
    pub(crate) const SYNTAX: NameSyntax = SYNTAX;

    /// The reader's table: the standard prefixes are bound but not counted.
    pub(crate) fn with_standard(limit: usize) -> Self {
        let mut table = Self::empty(limit);
        for (label, namespace) in STANDARD {
            let label = PrefixLabel::try_new(label.to_owned()).expect("standard prefix label");
            let namespace = Iri::parse_owned(namespace.to_owned()).expect("standard namespace");
            table.insert(label, namespace);
        }
        table
    }

    /// The writer's table: only prefixes the document declares abbreviate.
    pub(crate) fn empty(limit: usize) -> Self {
        Self {
            map: PrefixMap::new(RedeclarationPolicy::Reject),
            bindings: Vec::new(),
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
        self.map
            .declare(label, namespace)
            .expect("an admitted or standard label is unbound");
    }

    /// The IRI a full-IRI or prefixed-name token denotes.
    pub(crate) fn expand_token(
        &self,
        token: Token,
        token_bytes: usize,
    ) -> Result<Iri<String>, ReadError> {
        match token {
            Token::FullIri(iri) => checked_iri(iri),
            Token::Word(name) => self.expand(&name, token_bytes),
            _ => Err(ReadError::Syntax("IRI")),
        }
    }

    /// Expand an abbreviated IRI, bounding the expansion by `token_bytes`.
    ///
    /// The prefix is found among the few bindings without hashing, the local
    /// name is validated once, and only the namespace's last component is
    /// read again with it: every bound label was admitted as a `PN_PREFIX`,
    /// and every namespace was parsed when it was bound.
    pub(crate) fn expand(&self, name: &str, token_bytes: usize) -> Result<Iri<String>, ReadError> {
        let invalid = ReadError::Syntax("SPARQL 1.0 abbreviated IRI");
        let (prefix, local) =
            Word::split_prefixed(name).ok_or(ReadError::Syntax("abbreviated IRI"))?;
        let Some(binding) = self.binding(prefix) else {
            let valid_prefix =
                PrefixLabel::try_new(prefix).is_ok_and(|label| SYNTAX.accepts_prefix(&label));
            return Err(if valid_prefix && Self::valid_local(local) {
                ReadError::UnknownPrefix(prefix.to_owned())
            } else {
                invalid
            });
        };
        let namespace = binding.namespace.as_str().len();
        if namespace > token_bytes || local.len() > token_bytes - namespace {
            return Err(if Self::valid_local(local) {
                ReadError::TokenLimit { limit: token_bytes }
            } else {
                invalid
            });
        }
        let suffix = SYNTAX
            .local_grammar()
            .and_then(|grammar| grammar.unescape(local).ok())
            .ok_or(invalid)?;
        binding
            .namespace
            .with_suffix(suffix.as_str())
            .map_err(|_| ReadError::Syntax("absolute RFC 3987 IRI"))
    }

    /// The binding of `prefix`. Declared bindings, which a document uses
    /// most, are searched before the standard ones, and labels are compared
    /// inline: a `memcmp` call per candidate label dominated expansion.
    fn binding(&self, prefix: &str) -> Option<&Binding> {
        self.bindings
            .iter()
            .rev()
            .find(|binding| binding.labels(prefix))
    }

    /// Abbreviate `iri` with the longest declared namespace: a prefixed name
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

    /// Whether `label` is a SPARQL 1.0 `PN_LOCAL`, as used by local names
    /// and blank node labels.
    pub(crate) fn valid_local(label: &str) -> bool {
        LocalGrammar::PnLocalSparql10.validate(label).is_ok()
    }

    fn is_standard(name: &str) -> bool {
        STANDARD.iter().any(|(label, _)| *label == name)
    }
}
