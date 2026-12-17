//! [`Word`]: a bare token's text, inline when short.

use std::ops::Deref;

/// Bytes a [`Word`] holds without a heap allocation: keywords and the
/// prefixed names of most ontologies fit.
const INLINE: usize = 30;

/// The UTF-8 text of a bare word: a keyword, a prefixed name, a blank node
/// label or a number. Short words, the common case, are stored inline so
/// lexing them allocates nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Word {
    Inline { len: u8, bytes: [u8; INLINE] },
    Heap(String),
}

impl Word {
    /// The word for `bytes`, if they are UTF-8.
    pub(crate) fn from_utf8(bytes: &[u8]) -> Option<Self> {
        if !bytes.is_ascii() {
            std::str::from_utf8(bytes).ok()?;
        }
        Some(match u8::try_from(bytes.len()) {
            Ok(len) if bytes.len() <= INLINE => {
                let mut inline = [0; INLINE];
                inline[..bytes.len()].copy_from_slice(bytes);
                Self::Inline { len, bytes: inline }
            }
            _ => Self::Heap(String::from_utf8(bytes.to_vec()).ok()?),
        })
    }

    /// The word split at its first `:` into a prefix and a local part, when
    /// it is a prefixed name. Words are short, so an inline scan beats the
    /// `memchr` call behind [`str::split_once`].
    pub(crate) fn split_prefixed(text: &str) -> Option<(&str, &str)> {
        let colon = text.bytes().position(|byte| byte == b':')?;
        Some((&text[..colon], &text[colon + 1..]))
    }

    /// Whether the word is a prefixed name (or blank node label).
    pub(crate) fn is_prefixed(&self) -> bool {
        self.bytes().any(|byte| byte == b':')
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
            Self::Inline { len, bytes } => {
                // SAFETY: `from_utf8` checked that these bytes are ASCII or UTF-8.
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
        let short = Word::from_utf8(b"ObjectSomeValuesFrom").expect("UTF-8");
        assert!(matches!(short, Word::Inline { .. }));
        assert_eq!(short, "ObjectSomeValuesFrom");
        let long = "ex:".to_owned() + &"a".repeat(40);
        let word = Word::from_utf8(long.as_bytes()).expect("UTF-8");
        assert!(matches!(word, Word::Heap(_)));
        assert_eq!(word.into_string(), long);
        assert!(Word::from_utf8(&[0xff]).is_none());
    }
}
