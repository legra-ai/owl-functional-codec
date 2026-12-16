use tokio::io::{AsyncBufReadExt, AsyncRead, BufReader};

use crate::ReadError;

#[derive(PartialEq, Eq)]
pub(super) enum Token {
    Open,
    Close,
    Equals,
    FullIri(String),
    Word(String),
    Quoted(String),
    Datatype,
    Language(String),
}

pub(super) struct Lexer<R> {
    source: BufReader<R>,
    limit: usize,
}

impl<R: AsyncRead + Unpin> Lexer<R> {
    pub(super) fn new(source: R, buffer: usize, limit: usize) -> Self {
        Self {
            source: BufReader::with_capacity(buffer, source),
            limit,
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

    fn extend(&mut self, bytes: &mut Vec<u8>, byte: u8) -> Result<(), ReadError> {
        if bytes.len() == self.limit {
            return Err(ReadError::TokenLimit { limit: self.limit });
        }
        bytes.push(byte);
        self.advance();
        Ok(())
    }

    pub(super) async fn next(&mut self) -> Result<Option<Token>, ReadError> {
        loop {
            let Some(byte) = self.peek().await? else {
                return Ok(None);
            };
            match byte {
                b' ' | b'\t' | b'\r' | b'\n' => self.advance(),
                b'#' => {
                    let mut comment = Vec::new();
                    while let Some(byte) = self.peek().await? {
                        if matches!(byte, b'\r' | b'\n') {
                            break;
                        }
                        self.extend(&mut comment, byte)?;
                    }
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
                    loop {
                        match self.peek().await? {
                            Some(b'>') => {
                                self.advance();
                                let iri = String::from_utf8(iri)
                                    .map_err(|_| ReadError::Syntax("UTF-8 IRI"))?;
                                return Ok(Some(Token::FullIri(iri)));
                            }
                            Some(byte) => self.extend(&mut iri, byte)?,
                            None => return Err(ReadError::Syntax("closing IRI bracket")),
                        }
                    }
                }
                b'"' => {
                    self.advance();
                    let mut bytes = Vec::new();
                    let mut raw = 0;
                    loop {
                        let byte = self
                            .peek()
                            .await?
                            .ok_or(ReadError::Syntax("closing quote"))?;
                        self.advance();
                        if byte == b'"' {
                            break;
                        }
                        raw += 1;
                        let byte = if byte == b'\\' {
                            let escaped = self
                                .peek()
                                .await?
                                .ok_or(ReadError::Syntax("string escape"))?;
                            if !matches!(escaped, b'\\' | b'"') {
                                return Err(ReadError::Syntax("string escape"));
                            }
                            self.advance();
                            raw += 1;
                            escaped
                        } else {
                            byte
                        };
                        if raw > self.limit {
                            return Err(ReadError::TokenLimit { limit: self.limit });
                        }
                        bytes.push(byte);
                    }
                    return String::from_utf8(bytes)
                        .map(|value| Some(Token::Quoted(value)))
                        .map_err(|_| ReadError::Syntax("UTF-8 string"));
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
                    while let Some(byte) = self.peek().await? {
                        if !(byte.is_ascii_alphanumeric() || byte == b'-') {
                            break;
                        }
                        self.extend(&mut tag, byte)?;
                    }
                    return String::from_utf8(tag)
                        .map(|tag| Some(Token::Language(tag)))
                        .map_err(|_| ReadError::Syntax("language tag"));
                }
                b'>' => return Err(ReadError::Syntax("Functional-Style token")),
                _ => {
                    let mut word = Vec::new();
                    while let Some(byte) = self.peek().await? {
                        if matches!(
                            byte,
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
                            break;
                        }
                        self.extend(&mut word, byte)?;
                    }
                    let word =
                        String::from_utf8(word).map_err(|_| ReadError::Syntax("UTF-8 name"))?;
                    return Ok(Some(Token::Word(word)));
                }
            }
        }
    }
}
