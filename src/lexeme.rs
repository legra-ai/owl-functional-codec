//! [`Lexeme`]: one Functional-Style token read from a byte window with the
//! `rdf_winnow::owl` productions, validated in the pass that finds its end.

use iri_rfc3987::Iri;
use rdf_winnow::owl::{
    FunctionalPunctuation, OwlName, QuotedString, full_iri, functional_punctuation, owl_comment,
    owl_name, quoted_string,
};
use rdf_winnow::{Input, RdfResult, blank_node_label, lang_tag};
use winnow::error::{ErrMode, StrContext};
use winnow::stream::StreamIsPartial;

use crate::ReadError;

/// A token as lexed, borrowing from the input window.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Lexeme<'a> {
    Punctuation(FunctionalPunctuation),
    /// A full IRI, already parsed as an absolute RFC 3987 IRI.
    Full(Iri<&'a str>),
    Quoted(QuotedString<'a>),
    Language(&'a str),
    /// A keyword, number, or prefixed name whose parts are valid SPARQL 1.0
    /// `PN_PREFIX` and `PN_LOCAL`.
    Name(OwlName<'a>),
    /// A whole blank node, `_:` included; the label is a valid `PN_LOCAL`.
    Blank(&'a str),
    /// A comment's text after `#`.
    Comment,
}

/// Why no lexeme was read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LexFailure {
    /// The window ends inside the token; more input is needed.
    Incomplete,
    /// The bytes are not a Functional-Style token.
    Invalid(&'static str),
}

impl LexFailure {
    /// The reader error for a failure at the end of the input.
    pub(crate) fn into_error(self) -> ReadError {
        match self {
            Self::Incomplete => ReadError::Syntax("Functional-Style token"),
            Self::Invalid(expected) => ReadError::Syntax(expected),
        }
    }
}

/// Labels of the rdf-winnow productions and the reader errors they become.
struct Expected {
    /// When the token is cut short or malformed.
    invalid: &'static str,
    /// When its bytes are not UTF-8.
    utf8: &'static str,
    /// When an escape is not one of the two the syntax allows.
    escape: &'static str,
}

impl<'a> Lexeme<'a> {
    /// Read the lexeme at the start of `input`, which holds no leading
    /// whitespace.
    #[inline]
    pub(crate) fn read(input: &mut Input<'a>) -> Result<Self, LexFailure> {
        let window: &[u8] = input;
        let Some(&first) = window.first() else {
            return Err(if input.is_partial() {
                LexFailure::Incomplete
            } else {
                LexFailure::Invalid("Functional-Style token")
            });
        };
        match first {
            b'(' | b')' | b'=' | b'^' => Self::attempt(
                functional_punctuation(input),
                &Expected::plain("datatype marker"),
            )
            .map(Self::Punctuation),
            b'<' => Self::attempt(full_iri(input), &Expected::IRI).map(Self::Full),
            b'"' => Self::attempt(quoted_string(input), &Expected::STRING).map(Self::Quoted),
            b'@' => Self::language(input),
            b'#' => Self::attempt(owl_comment(input), &Expected::COMMENT).map(|_| Self::Comment),
            b'_' if window.get(1) == Some(&b':') => Self::blank(input),
            b'_' if window.len() == 1 && input.is_partial() => Err(LexFailure::Incomplete),
            b'>' => Err(LexFailure::Invalid("Functional-Style token")),
            _ => Self::name(input),
        }
    }

    #[inline]
    fn name(input: &mut Input<'a>) -> Result<Self, LexFailure> {
        let name = Self::attempt(owl_name(input), &Expected::NAME)?;
        let expected = match name {
            OwlName::Prefixed(_) => "SPARQL 1.0 abbreviated IRI",
            OwlName::Bare(_) => "Functional-Style token",
        };
        Self::bounded(input, expected, Expected::NAME.utf8)?;
        Ok(Self::Name(name))
    }

    fn blank(input: &mut Input<'a>) -> Result<Self, LexFailure> {
        let window: &'a [u8] = input;
        let label = Self::attempt(blank_node_label(input), &Expected::BLANK)?;
        Self::bounded(input, Expected::BLANK.invalid, Expected::BLANK.utf8)?;
        let whole = &window[..label.len() + 2];
        Ok(Self::Blank(
            core::str::from_utf8(whole).expect("a blank label scan is UTF-8"),
        ))
    }

    fn language(input: &mut Input<'a>) -> Result<Self, LexFailure> {
        let expected = Expected::plain("language tag");
        let tag = Self::attempt(lang_tag(input), &expected)?;
        if tag.direction.is_some() {
            return Err(LexFailure::Invalid(expected.invalid));
        }
        Self::bounded(input, expected.invalid, expected.utf8)?;
        Ok(Self::Language(
            core::str::from_utf8(tag.tag).expect("language tags are ASCII"),
        ))
    }

    /// A word-like token must be followed by a delimiter or the end.
    #[inline]
    fn bounded(
        input: &Input<'a>,
        expected: &'static str,
        utf8: &'static str,
    ) -> Result<(), LexFailure> {
        let window: &[u8] = input;
        match window.first() {
            Some(&byte) if FunctionalPunctuation::is_delimiter(byte) => Ok(()),
            Some(&byte) if !byte.is_ascii() && Self::invalid_utf8(window) => {
                Err(LexFailure::Invalid(utf8))
            }
            Some(_) => Err(LexFailure::Invalid(expected)),
            None if input.is_partial() => Err(LexFailure::Incomplete),
            None => Ok(()),
        }
    }

    /// Whether the scalar starting `window` is not UTF-8.
    fn invalid_utf8(window: &[u8]) -> bool {
        let scalar = &window[..window.len().min(4)];
        match core::str::from_utf8(scalar) {
            Ok(_) => false,
            Err(error) => error.valid_up_to() == 0 && error.error_len().is_some(),
        }
    }

    #[inline]
    fn attempt<T>(result: RdfResult<T>, expected: &Expected) -> Result<T, LexFailure> {
        result.map_err(|error| match error {
            ErrMode::Incomplete(_) => LexFailure::Incomplete,
            ErrMode::Backtrack(error) | ErrMode::Cut(error) => {
                let label = error.context().find_map(|context| match context {
                    StrContext::Label(label) => Some(*label),
                    _ => None,
                });
                LexFailure::Invalid(match label {
                    Some(label) if label.ends_with("_utf8") => expected.utf8,
                    Some(label) if label.ends_with("_escape") => expected.escape,
                    _ => expected.invalid,
                })
            }
        })
    }
}

impl Expected {
    const IRI: Self = Self {
        invalid: "absolute RFC 3987 IRI",
        utf8: "UTF-8 IRI",
        escape: "absolute RFC 3987 IRI",
    };
    const STRING: Self = Self {
        invalid: "closing quote",
        utf8: "UTF-8 string",
        escape: "string escape",
    };
    const COMMENT: Self = Self::plain_utf8("comment", "UTF-8 comment");
    const NAME: Self = Self::plain_utf8("Functional-Style token", "UTF-8 name");
    const BLANK: Self = Self::plain_utf8("SPARQL 1.0 blank node label", "UTF-8 name");

    const fn plain(invalid: &'static str) -> Self {
        Self::plain_utf8(invalid, invalid)
    }

    const fn plain_utf8(invalid: &'static str, utf8: &'static str) -> Self {
        Self {
            invalid,
            utf8,
            escape: invalid,
        }
    }
}
