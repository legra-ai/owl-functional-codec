//! Lexing a token that lies wholly inside the read-ahead buffer.

use rdf_winnow::Input;
use winnow::Partial;

use crate::{
    lexeme::{LexFailure, Lexeme},
    lexer::Token,
};

/// The outcome of lexing the start of a buffered chunk without awaiting.
pub(crate) enum BufferedToken {
    /// A token, the whitespace before it, and the bytes both span.
    Complete {
        token: Token,
        skipped: usize,
        consumed: usize,
    },
    /// A comment, the whitespace before it, and the bytes both span.
    Comment { skipped: usize, consumed: usize },
    /// Only whitespace was skipped: the next token crosses the end of the
    /// chunk, is over the token limit, or is an error, all of which the
    /// awaiting lexer reports.
    Deferred { skipped: usize },
}

impl BufferedToken {
    /// Lex the first token of `chunk` if it ends inside `chunk` and is at
    /// most `limit` bytes long.
    pub(crate) fn lex(chunk: &[u8], limit: usize) -> Self {
        let skipped = Self::leading_space(chunk);
        let rest = &chunk[skipped..];
        match Self::lexeme(rest, limit) {
            Some((lexeme, length)) => match Token::of(lexeme) {
                Some(token) => Self::Complete {
                    token,
                    skipped,
                    consumed: skipped + length,
                },
                None => Self::Comment {
                    skipped,
                    consumed: skipped + length,
                },
            },
            None => Self::Deferred { skipped },
        }
    }

    /// The lexeme at the start of `rest` and its length, when it ends
    /// inside `rest` within `limit` bytes.
    #[inline]
    pub(crate) fn lexeme(rest: &[u8], limit: usize) -> Option<(Lexeme<'_>, usize)> {
        let mut input: Input<'_> = Partial::new(rest);
        let lexeme = match Lexeme::read(&mut input) {
            Ok(lexeme) => lexeme,
            Err(LexFailure::Incomplete | LexFailure::Invalid(_)) => return None,
        };
        let left: &[u8] = &input;
        let length = rest.len() - left.len();
        (length <= limit).then_some((lexeme, length))
    }

    /// The number of whitespace bytes `chunk` starts with.
    pub(crate) fn leading_space(chunk: &[u8]) -> usize {
        chunk
            .iter()
            .position(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            .unwrap_or(chunk.len())
    }
}
