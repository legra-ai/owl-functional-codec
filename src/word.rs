//! [`Word`]: a bare token's text, inline when short.

use std::ops::Deref;

use rdf_winnow::owl::PrefixedName;

/// Bytes a [`Word`] holds without a heap allocation: keywords and the
/// prefixed names of most ontologies fit.
const INLINE: usize = 30;

/// The UTF-8 text of a bare word: a keyword, a prefixed name, a blank node
/// label or a number. Short words, the common case, are stored inline so
/// lexing them allocates nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Word {
    /// `colon` is the offset of the `:` of a prefixed name or blank node,
    /// [`NO_COLON`] for a bare word.
    Inline {
        len: u8,
        colon: u8,
        bytes: [u8; INLINE],
    },
    Heap(String),
}

/// The `colon` of an inline [`Word`] without one.
const NO_COLON: u8 = u8::MAX;

impl Word {
    /// The word for `text`, which the lexer read as one name.
    pub(crate) fn new(text: &str) -> Self {
        Self::from_parts(text, None)
    }

    /// The word for a prefixed name the lexer read: `prefix:local`.
    pub(crate) fn prefixed(name: PrefixedName<'_>) -> Self {
        Self::from_parts(name.prefix(), Some(name.local()))
    }

    /// The word for a blank node the lexer read, `_:` and its label.
    pub(crate) fn blank(label: &str) -> Self {
        Self::from_parts("_", Some(label))
    }

    /// `head`, then `:` and `tail` when there is one.
    #[inline]
    fn from_parts(head: &str, tail: Option<&str>) -> Self {
        let len = head.len() + tail.map_or(0, |tail| tail.len() + 1);
        match u8::try_from(len) {
            Ok(short) if len <= INLINE => {
                let mut bytes = [0; INLINE];
                bytes[..head.len()].copy_from_slice(head.as_bytes());
                let mut colon = NO_COLON;
                if let Some(tail) = tail {
                    bytes[head.len()] = b':';
                    bytes[head.len() + 1..len].copy_from_slice(tail.as_bytes());
                    colon = u8::try_from(head.len()).expect("an inline word is short");
                }
                Self::Inline {
                    len: short,
                    colon,
                    bytes,
                }
            }
            _ => {
                let mut text = String::with_capacity(len);
                text.push_str(head);
                if let Some(tail) = tail {
                    text.push(':');
                    text.push_str(tail);
                }
                Self::Heap(text)
            }
        }
    }

    /// The prefix and local part of a prefixed name or blank node (whose
    /// prefix is `_`); `None` for a bare word.
    pub(crate) fn parts(&self) -> Option<(&str, &str)> {
        let text = self.as_str();
        let colon = match self {
            Self::Inline { colon, .. } if *colon == NO_COLON => return None,
            Self::Inline { colon, .. } => usize::from(*colon),
            Self::Heap(text) => text.bytes().position(|byte| byte == b':')?,
        };
        Some((&text[..colon], &text[colon + 1..]))
    }

    /// Whether the word is a prefixed name (or blank node label).
    pub(crate) fn is_prefixed(&self) -> bool {
        match self {
            Self::Inline { colon, .. } => *colon != NO_COLON,
            Self::Heap(text) => text.contains(':'),
        }
    }

    /// The word as an owned string.
    pub(crate) fn into_string(self) -> String {
        match self {
            Self::Heap(text) => text,
            inline @ Self::Inline { .. } => inline.as_str().to_owned(),
        }
    }

    pub(crate) fn as_str(&self) -> &str {
        match self {
            Self::Inline { len, bytes, .. } => {
                // SAFETY: the bytes were copied from `str`s, split only at
                // the ASCII `:` between them.
                unsafe { std::str::from_utf8_unchecked(&bytes[..usize::from(*len)]) }
            }
            Self::Heap(text) => text,
        }
    }
}

impl Deref for Word {
    type Target = str;

    fn deref(&self) -> &str {
        self.as_str()
    }
}

impl PartialEq<str> for Word {
    fn eq(&self, other: &str) -> bool {
        self.as_str() == other
    }
}

impl PartialEq<&str> for Word {
    fn eq(&self, other: &&str) -> bool {
        self.as_str() == *other
    }
}

#[cfg(test)]
mod tests {
    use super::Word;

    #[test]
    fn short_words_are_inline_and_long_words_on_the_heap() {
        let short = Word::new("ObjectSomeValuesFrom");
        assert!(matches!(short, Word::Inline { .. }));
        assert_eq!(short, "ObjectSomeValuesFrom");
        let long = "ex:".to_owned() + &"a".repeat(40);
        let word = Word::new(&long);
        assert!(matches!(word, Word::Heap(_)));
        assert_eq!(word.into_string(), long);
    }
}
