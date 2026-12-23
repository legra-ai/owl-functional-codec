//! [`EndScan`]: when a token that arrives in pieces is worth lexing again.

use rdf_winnow::owl::FunctionalPunctuation;

/// Follows the bytes of one token that crosses the end of the input buffer.
///
/// Lexing starts at the token's first byte every time, so lexing after each
/// read would cost the square of the token's length when a source delivers a
/// few bytes at a time. Each byte is instead examined once for the end of the
/// token, and an unfinished token is lexed again only when it has doubled.
pub(crate) struct EndScan {
    /// Bytes examined for the end of the token.
    examined: usize,
    /// Bytes there were when the token was lexed last.
    lexed: usize,
    /// Whether an odd number of backslashes ends the examined bytes.
    escaped: bool,
}

impl EndScan {
    /// Tokens this short are lexed after every read.
    const SHORT: usize = 64;

    pub(crate) const fn new() -> Self {
        Self {
            examined: 0,
            lexed: 0,
            escaped: false,
        }
    }

    /// Whether to lex `token`, which has grown since the last call: it may be
    /// complete, or an error in it is due.
    pub(crate) fn is_due(&mut self, token: &[u8]) -> bool {
        let ended = self.examine(token);
        let due = ended || token.len() <= Self::SHORT || token.len() / 2 >= self.lexed;
        if due {
            self.lexed = token.len();
        }
        due
    }

    /// Whether the bytes not examined yet hold the end of the token.
    fn examine(&mut self, token: &[u8]) -> bool {
        let Some((&first, rest)) = token.split_first() else {
            return false;
        };
        let added = &rest[self.examined.min(rest.len())..];
        self.examined = rest.len();
        match first {
            b'"' => added.iter().any(|&byte| self.closes_string(byte)),
            b'<' => added.contains(&b'>'),
            b'#' => added.iter().any(|byte| matches!(byte, b'\n' | b'\r')),
            _ => added
                .iter()
                .any(|&byte| FunctionalPunctuation::is_delimiter(byte)),
        }
    }

    fn closes_string(&mut self, byte: u8) -> bool {
        let escaped = std::mem::replace(&mut self.escaped, false);
        self.escaped = byte == b'\\' && !escaped;
        byte == b'"' && !escaped
    }
}

#[cfg(test)]
mod tests {
    use super::EndScan;

    /// How often `token` is lexed when it arrives byte by byte.
    fn attempts(token: &str) -> (usize, bool) {
        let mut scan = EndScan::new();
        let mut last = false;
        let count = (1..=token.len())
            .filter(|&end| {
                last = scan.is_due(&token.as_bytes()[..end]);
                last
            })
            .count();
        (count, last)
    }

    #[test]
    fn a_token_is_lexed_a_logarithmic_number_of_times_and_at_its_end() {
        let long = "a".repeat(100_000);
        for token in [
            format!("\"{long}\""),
            format!("\"{}\"", "\\\"\\\\".repeat(25_000)),
            format!("<urn:{long}>"),
            format!("#{long}\n"),
            format!(":{long})"),
            format!("_:{long} "),
        ] {
            let (count, last) = attempts(&token);
            assert!(last, "the end of {} is missed", &token[..5]);
            assert!(count < EndScan::SHORT + 14, "{count} attempts");
        }
    }
}
