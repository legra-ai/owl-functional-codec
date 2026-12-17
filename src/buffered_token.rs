//! Lexing a token that lies wholly inside the read-ahead buffer.

use crate::{lexer::Token, stop::Stop, word::Word};

/// The outcome of lexing the start of a buffered chunk without awaiting.
pub(crate) enum BufferedToken {
    /// A token and the bytes it spans, leading whitespace included.
    Complete { token: Token, consumed: usize },
    /// Only whitespace was skipped: the next token may cross the end of the
    /// chunk, or is a comment, escape or error that the byte-wise lexer
    /// handles.
    Deferred { skipped: usize },
}

impl BufferedToken {
    /// Lex the first token of `chunk` if it ends inside `chunk` and is at
    /// most `limit` bytes long.
    pub(crate) fn lex(chunk: &[u8], limit: usize) -> Self {
        let skipped = Self::leading_space(chunk);
        let rest = &chunk[skipped..];
        match Self::token(rest, limit) {
            Some((token, length)) => Self::Complete {
                token,
                consumed: skipped + length,
            },
            None => Self::Deferred { skipped },
        }
    }

    /// The number of whitespace bytes `chunk` starts with.
    pub(crate) fn leading_space(chunk: &[u8]) -> usize {
        chunk
            .iter()
            .position(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            .unwrap_or(chunk.len())
    }

    fn token(rest: &[u8], limit: usize) -> Option<(Token, usize)> {
        let (&first, body) = rest.split_first()?;
        match first {
            b'(' => Some((Token::Open, 1)),
            b')' => Some((Token::Close, 1)),
            b'=' => Some((Token::Equals, 1)),
            b'<' => {
                let end = Self::run(body, limit, Stop::Iri)?;
                let iri = String::from_utf8(body[..end].to_vec()).ok()?;
                Some((Token::FullIri(iri), end + 2))
            }
            b'"' => {
                let end = Self::run(body, limit, Stop::Quoted)?;
                if body[end] != b'"' {
                    return None;
                }
                let text = String::from_utf8(body[..end].to_vec()).ok()?;
                Some((Token::Quoted(text), end + 2))
            }
            b'^' => (body.first() == Some(&b'^')).then_some((Token::Datatype, 2)),
            b'@' => {
                let end = Self::run(body, limit, Stop::Language)?;
                let tag = String::from_utf8(body[..end].to_vec()).ok()?;
                Some((Token::Language(tag), end + 1))
            }
            b'#' | b'>' => None,
            _ => {
                let end = Self::run(rest, limit, Stop::Word)?;
                Some((Token::Word(Word::from_utf8(&rest[..end])?), end))
            }
        }
    }

    /// The length of the run before the first byte `stop` matches, when that
    /// byte is in `bytes` and the run is within `limit`.
    pub(crate) fn run(bytes: &[u8], limit: usize, stop: Stop) -> Option<usize> {
        let end = bytes.iter().position(|&byte| stop.stops(byte))?;
        (end <= limit).then_some(end)
    }
}
