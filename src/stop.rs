//! [`Stop`]: the byte classes that end a token run.

/// Byte classes the lexer scans for, one table lookup per byte.
#[derive(Clone, Copy)]
pub(crate) enum Stop {
    /// End of a bare word (whitespace or a delimiter).
    Word,
    /// End of a full IRI.
    Iri,
    /// End of a comment line.
    Comment,
    /// A closing quote or an escape inside a string.
    Quoted,
    /// End of a language tag.
    Language,
}

/// One bit per [`Stop`] class, set for the bytes that end its run.
const CLASSES: [u8; 256] = Stop::classes();

impl Stop {
    const fn bit(self) -> u8 {
        1 << self as u8
    }

    const fn classes() -> [u8; 256] {
        let mut table = [0_u8; 256];
        let mut byte = 0;
        while byte < 256 {
            let b = byte as u8;
            let mut bits = 0;
            if matches!(
                b,
                b' ' | b'\t'
                    | b'\r'
                    | b'\n'
                    | b'#'
                    | b'('
                    | b')'
                    | b'='
                    | b'<'
                    | b'>'
                    | b'@'
                    | b'^'
                    | b'"'
            ) {
                bits |= Self::Word.bit();
            }
            if b == b'>' {
                bits |= Self::Iri.bit();
            }
            if matches!(b, b'\r' | b'\n') {
                bits |= Self::Comment.bit();
            }
            if matches!(b, b'"' | b'\\') {
                bits |= Self::Quoted.bit();
            }
            if !(b.is_ascii_alphanumeric() || b == b'-') {
                bits |= Self::Language.bit();
            }
            table[byte] = bits;
            byte += 1;
        }
        table
    }

    /// Whether `byte` ends a run of this class.
    pub(crate) fn stops(self, byte: u8) -> bool {
        CLASSES[usize::from(byte)] & self.bit() != 0
    }
}
