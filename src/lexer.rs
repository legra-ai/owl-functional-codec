use std::{future::Future, pin::Pin};

use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

use crate::{ReadError, buffered_token::BufferedToken, stop::Stop, word::Word};

#[derive(PartialEq, Eq)]
pub(super) enum Token {
    Open,
    Close,
    Equals,
    FullIri(String),
    Word(Word),
    Quoted(String),
    Datatype,
    Language(String),
}

/// The boxed future of [`Lexer::next_unbuffered`].
pub(super) type UnbufferedToken<'a> =
    Pin<Box<dyn Future<Output = Result<Option<Token>, ReadError>> + 'a>>;

impl Token {
    /// The byte of a one-byte punctuation token.
    pub(super) fn punctuation(&self) -> Option<u8> {
        match self {
            Self::Open => Some(b'('),
            Self::Close => Some(b')'),
            Self::Equals => Some(b'='),
            _ => None,
        }
    }
}

pub(super) struct Lexer<R> {
    source: BufReader<R>,
    limit: usize,
    /// Reused for bare words, which mostly become inline [`Word`]s.
    scratch: Vec<u8>,
}

impl<R: AsyncRead + Unpin> Lexer<R> {
    pub(super) fn new(source: R, buffer: usize, limit: usize) -> Self {
        Self {
            source: BufReader::with_capacity(buffer, source),
            limit,
            scratch: Vec::new(),
        }
    }

    async fn peek(&mut self) -> Result<Option<u8>, ReadError> {
        Ok(self
            .source
            .fill_buf()
            .await
            .map_err(ReadError::Io)?
            .first()
            .copied())
    }

    fn advance(&mut self) {
        self.source.consume(1);
    }

    /// Skip whitespace a buffered chunk at a time; the next byte, if any.
    async fn skip_whitespace(&mut self) -> Result<Option<u8>, ReadError> {
        loop {
            let buffer = self.source.fill_buf().await.map_err(ReadError::Io)?;
            if buffer.is_empty() {
                return Ok(None);
            }
            match buffer
                .iter()
                .position(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
            {
                Some(index) => {
                    let byte = buffer[index];
                    self.source.consume(index);
                    return Ok(Some(byte));
                }
                None => {
                    let consumed = buffer.len();
                    self.source.consume(consumed);
                }
            }
        }
    }

    /// Copy bytes into `bytes` up to the first byte `stop` matches, a
    /// buffered chunk at a time, bounded by `budget` bytes. Returns that
    /// byte, unconsumed, or `None` at the end of input.
    async fn scan(
        &mut self,
        bytes: &mut Vec<u8>,
        stop: Stop,
        budget: usize,
    ) -> Result<Option<u8>, ReadError> {
        let limit = self.limit;
        loop {
            let buffer = self.source.fill_buf().await.map_err(ReadError::Io)?;
            if buffer.is_empty() {
                return Ok(None);
            }
            let end = buffer.iter().position(|&byte| stop.stops(byte));
            let run = end.unwrap_or(buffer.len());
            if run > budget - bytes.len() {
                return Err(ReadError::TokenLimit { limit });
            }
            bytes.extend_from_slice(&buffer[..run]);
            let found = end.map(|index| buffer[index]);
            self.source.consume(run);
            if found.is_some() {
                return Ok(found);
            }
        }
    }

    /// The next token when it lies wholly in the bytes already buffered,
    /// without awaiting. `None` leaves the rest to [`Self::next`].
    pub(super) fn buffered(&mut self) -> Option<Token> {
        match BufferedToken::lex(self.source.buffer(), self.limit) {
            BufferedToken::Complete { token, consumed } => {
                self.source.consume(consumed);
                Some(token)
            }
            BufferedToken::Deferred { skipped } => {
                self.source.consume(skipped);
                None
            }
        }
    }

    /// The bytes already buffered, for parsers that consume them only
    /// once they succeed.
    pub(super) fn buffer(&self) -> &[u8] {
        self.source.buffer()
    }

    /// Consume `count` bytes of [`Self::buffer`].
    pub(super) fn consume(&mut self, count: usize) {
        self.source.consume(count);
    }

    /// Consume the one-byte token `byte` when it is the next token in the
    /// bytes already buffered, without building a [`Token`]. Leading
    /// whitespace is skipped either way; any other byte is left for
    /// [`Self::buffered`] or [`Self::next`].
    pub(super) fn take_buffered(&mut self, byte: u8) -> bool {
        let buffer = self.source.buffer();
        let skipped = BufferedToken::leading_space(buffer);
        let found = buffer.get(skipped) == Some(&byte);
        self.source.consume(skipped + usize::from(found));
        found
    }

    /// [`Self::next`] behind a box, for callers that have already tried
    /// [`Self::buffered`]: only tokens that cross the end of the read-ahead
    /// buffer get here, so the parser's futures carry a pointer instead of
    /// the byte-wise lexer's state.
    #[cold]
    pub(super) fn next_unbuffered(&mut self) -> UnbufferedToken<'_> {
        Box::pin(self.next())
    }

    pub(super) async fn next(&mut self) -> Result<Option<Token>, ReadError> {
        if let Some(token) = self.buffered() {
            return Ok(Some(token));
        }
        let chunk = self.source.fill_buf().await.map_err(ReadError::Io)?;
        match BufferedToken::lex(chunk, self.limit) {
            BufferedToken::Complete { token, consumed } => {
                self.source.consume(consumed);
                return Ok(Some(token));
            }
            BufferedToken::Deferred { skipped } => self.source.consume(skipped),
        }
        loop {
            let Some(byte) = self.skip_whitespace().await? else {
                return Ok(None);
            };
            match byte {
                b'#' => {
                    let mut comment = Vec::new();
                    self.scan(&mut comment, Stop::Comment, self.limit).await?;
                    std::str::from_utf8(&comment)
                        .map_err(|_| ReadError::Syntax("UTF-8 comment"))?;
                }
                b'(' | b')' | b'=' => {
                    self.advance();
                    return Ok(Some(match byte {
                        b'(' => Token::Open,
                        b')' => Token::Close,
                        _ => Token::Equals,
                    }));
                }
                b'<' => {
                    self.advance();
                    let mut iri = Vec::new();
                    if self.scan(&mut iri, Stop::Iri, self.limit).await?.is_none() {
                        return Err(ReadError::Syntax("closing IRI bracket"));
                    }
                    self.advance();
                    let iri = String::from_utf8(iri).map_err(|_| ReadError::Syntax("UTF-8 IRI"))?;
                    return Ok(Some(Token::FullIri(iri)));
                }
                b'"' => {
                    self.advance();
                    return self.quoted().await.map(Some);
                }
                b'^' => {
                    self.advance();
                    if self.peek().await? != Some(b'^') {
                        return Err(ReadError::Syntax("datatype marker"));
                    }
                    self.advance();
                    return Ok(Some(Token::Datatype));
                }
                b'@' => {
                    self.advance();
                    let mut tag = Vec::new();
                    self.scan(&mut tag, Stop::Language, self.limit).await?;
                    return String::from_utf8(tag)
                        .map(|tag| Some(Token::Language(tag)))
                        .map_err(|_| ReadError::Syntax("language tag"));
                }
                b'>' => return Err(ReadError::Syntax("Functional-Style token")),
                _ => {
                    let mut bytes = std::mem::take(&mut self.scratch);
                    bytes.clear();
                    let scanned = self.scan(&mut bytes, Stop::Word, self.limit).await;
                    let word = Word::from_utf8(&bytes);
                    self.scratch = bytes;
                    scanned?;
                    let word = word.ok_or(ReadError::Syntax("UTF-8 name"))?;
                    return Ok(Some(Token::Word(word)));
                }
            }
        }
    }

    /// A quoted string after its opening quote. The limit bounds the raw
    /// bytes, escapes included.
    async fn quoted(&mut self) -> Result<Token, ReadError> {
        let mut bytes = Vec::new();
        let mut escapes = 0;
        loop {
            let budget = self.limit - escapes;
            match self
                .scan(&mut bytes, Stop::Quoted, budget)
                .await?
                .ok_or(ReadError::Syntax("closing quote"))?
            {
                b'"' => {
                    self.advance();
                    break;
                }
                _ => {
                    self.advance();
                    let escaped = self
                        .peek()
                        .await?
                        .ok_or(ReadError::Syntax("string escape"))?;
                    if !matches!(escaped, b'\\' | b'"') {
                        return Err(ReadError::Syntax("string escape"));
                    }
                    self.advance();
                    escapes += 1;
                    if bytes.len() + 1 + escapes > self.limit {
                        return Err(ReadError::TokenLimit { limit: self.limit });
                    }
                    bytes.push(escaped);
                }
            }
        }
        String::from_utf8(bytes)
            .map(Token::Quoted)
            .map_err(|_| ReadError::Syntax("UTF-8 string"))
    }
}
