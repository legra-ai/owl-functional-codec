//! [`ReadError`]: why a document could not be read further.

use std::{fmt, io};

use iri_rfc3987::Iri;

/// A syntax, capability, resource, or source error.
#[derive(Debug)]
pub enum ReadError {
    Io(io::Error),
    Syntax(&'static str),
    Unsupported(String),
    TokenLimit {
        limit: usize,
    },
    PrefixLimit {
        limit: usize,
    },
    ClassOperandLimit {
        limit: usize,
    },
    ClassExpressionLimit {
        limit: usize,
        dimension: &'static str,
    },
    IndividualOperandLimit {
        limit: usize,
    },
    DataPropertyOperandLimit {
        limit: usize,
    },
    DataRangeLimit {
        limit: usize,
        dimension: &'static str,
    },
    ObjectPropertyOperandLimit {
        limit: usize,
    },
    PropertyChainLimit {
        limit: usize,
    },
    KeyOperandLimit {
        limit: usize,
    },
    AnnotationLimit {
        limit: usize,
        dimension: &'static str,
    },
    /// The names, literals and nested expressions of one event exceed
    /// [`FunctionalReader::with_event_bytes_limit`](crate::FunctionalReader::with_event_bytes_limit).
    EventLimit {
        limit: usize,
    },
    /// The comments that are held take more bytes than
    /// [`FunctionalReader::with_comments`](crate::FunctionalReader::with_comments)
    /// allows.
    CommentLimit {
        limit: usize,
    },
    PrefixDeclaration,
    /// A standard prefix (`owl`, `rdf`, `rdfs`, `xsd`) was declared with a
    /// namespace other than its predefined one.
    StandardPrefixNamespace {
        prefix: String,
        namespace: Iri<String>,
    },
    UnknownPrefix(String),
    Stopped,
}

impl fmt::Display for ReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "Functional-Style input failed: {error}"),
            Self::Syntax(expected) => write!(f, "expected {expected}"),
            Self::Unsupported(production) => {
                write!(f, "unsupported Functional-Style construct {production:?}")
            }
            Self::TokenLimit { limit } => write!(f, "token exceeds {limit} bytes"),
            Self::PrefixLimit { limit } => {
                write!(f, "document exceeds {limit} prefix declarations")
            }
            Self::ClassOperandLimit { limit } => {
                write!(f, "class axiom exceeds {limit} list operands")
            }
            Self::ClassExpressionLimit { limit, dimension } => {
                write!(f, "class expression exceeds {limit} {dimension}")
            }
            Self::IndividualOperandLimit { limit } => {
                write!(f, "individual list exceeds {limit} operands")
            }
            Self::DataPropertyOperandLimit { limit } => {
                write!(f, "data property list exceeds {limit} operands")
            }
            Self::DataRangeLimit { limit, dimension } => {
                write!(f, "data range exceeds {limit} {dimension}")
            }
            Self::ObjectPropertyOperandLimit { limit } => {
                write!(f, "object property list exceeds {limit} operands")
            }
            Self::KeyOperandLimit { limit } => {
                write!(f, "key exceeds {limit} property operands")
            }
            Self::PropertyChainLimit { limit } => {
                write!(f, "object property chain exceeds {limit} members")
            }
            Self::AnnotationLimit { limit, dimension } => {
                write!(f, "axiom annotations exceed {limit} {dimension}")
            }
            Self::EventLimit { limit } => write!(f, "event exceeds {limit} bytes"),
            Self::CommentLimit { limit } => {
                write!(f, "comments that are held exceed {limit} bytes")
            }
            Self::PrefixDeclaration => {
                f.write_str("invalid, duplicate, or reserved prefix declaration")
            }
            Self::StandardPrefixNamespace { prefix, namespace } => write!(
                f,
                "standard prefix {prefix:?} cannot be declared as {:?}",
                namespace.as_str()
            ),
            Self::UnknownPrefix(prefix) => write!(f, "undeclared prefix {prefix:?}"),
            Self::Stopped => {
                f.write_str("reader stopped after an unsuccessful or interrupted event")
            }
        }
    }
}

impl std::error::Error for ReadError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl ReadError {
    /// Whether the document is at fault, so that a place in it says where.
    pub(crate) const fn is_in_document(&self) -> bool {
        !matches!(self, Self::Io(_) | Self::Stopped)
    }
}
