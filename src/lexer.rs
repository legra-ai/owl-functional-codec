use std::{future::Future, ops::Range, pin::Pin};

use iri_rfc3987::Iri;
use owl_structural_model::CommentTrack;
use rdf_structural_model::DocumentPosition;
use rdf_winnow::Input;
use tokio::io::AsyncRead;
use winnow::Partial;
use winnow::stream::StreamIsPartial;

use crate::{
    ReadError,
    budget::MemoryPlan,
    buffered_token::BufferedToken,
    buffers::ReaderBuffers,
    end_scan::EndScan,
    lexeme::{LexFailure, Lexeme},
    read_ahead::ReadAhead,
    word::Word,
};

#[derive(PartialEq, Eq)]
pub(super) enum Token {
    Open,
    Close,
    Equals,
    /// An absolute RFC 3987 IRI, parsed when it was lexed.
    FullIri(Iri<String>),
    /// A keyword, number, prefixed name, or blank node, its name parts
    /// validated when it was lexed.
    Word(Word),
    Quoted(String),
    Datatype,
    Language(String),
}

/// The boxed future of [`Lexer::next_unbuffered`]. It is `Send`, so the
/// reader's futures are: a reader can be pulled on a multi-threaded executor.
pub(super) type UnbufferedToken<'a> =
    Pin<Box<dyn Future<Output = Result<Option<Token>, ReadError>> + Send + 'a>>;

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

    /// The token a lexeme denotes; `None` for a comment.
    #[inline]
    pub(super) fn of(lexeme: Lexeme<'_>) -> Option<Self> {
        use rdf_winnow::owl::{FunctionalPunctuation as P, OwlName};
        Some(match lexeme {
            Lexeme::Punctuation(P::Open) => Self::Open,
            Lexeme::Punctuation(P::Close) => Self::Close,
            Lexeme::Punctuation(P::Equals) => Self::Equals,
            Lexeme::Punctuation(P::DatatypeMarker) => Self::Datatype,
            Lexeme::Full(iri) => Self::FullIri(iri.to_owned()),
            Lexeme::Quoted(quoted) => Self::Quoted(quoted.value().into_owned()),
            Lexeme::Language(tag) => Self::Language(tag.to_owned()),
            Lexeme::Name(OwlName::Bare(text)) => Self::Word(Word::new(text)),
            Lexeme::Blank(text) => Self::Word(Word::blank(&text[2..])),
            Lexeme::Name(OwlName::Prefixed(name)) => Self::Word(Word::prefixed(name)),
            Lexeme::Comment => return None,
        })
    }
}

pub(super) struct Lexer<R> {
    source: ReadAhead<R>,
    limit: usize,
    /// The bytes of one token that crosses the end of the read-ahead
    /// buffer, bounded by `limit`.
    spill: Vec<u8>,
    comments: CommentTrack,
}

/// The bytes of a comment, its `#` included.
enum Spelled<'a> {
    /// In the read-ahead buffer.
    Buffered(Range<usize>),
    Spilled(&'a [u8]),
}

impl<R: AsyncRead + Unpin + Send> Lexer<R> {
    /// Reads `source` in the allocations of `buffer` and `spill`.
    pub(super) fn new(source: R, buffer: Vec<u8>, spill: Vec<u8>, limit: usize) -> Self {
        Self {
            source: ReadAhead::new(source, buffer),
            limit,
            spill,
            comments: CommentTrack::default(),
        }
    }

    /// The emptied input and spill buffers.
    pub(super) fn into_buffers(mut self) -> (Vec<u8>, Vec<u8>) {
        self.spill.clear();
        self.spill.shrink_to(ReaderBuffers::MAX_SPILL);
        (self.source.into_buffer(), self.spill)
    }

    pub(super) fn set_plan(&mut self, plan: MemoryPlan) {
        self.source.set_plan(plan);
    }

    pub(super) const fn comments(&self) -> &CommentTrack {
        &self.comments
    }

    pub(super) const fn comments_mut(&mut self) -> &mut CommentTrack {
        &mut self.comments
    }

    /// Where the last token starts, or the end of the document once it is
    /// reached.
    pub(super) fn token_position(&self) -> DocumentPosition {
        self.source.token_position()
    }

    /// Remember the last token as the start of a prefix declaration, header or
    /// axiom.
    pub(super) fn mark_statement(&mut self) {
        self.source.mark_statement();
    }

    /// Remember the next token as such a start. It is in the buffer.
    #[inline]
    pub(super) fn mark_buffered_statement(&mut self) {
        self.source.mark_buffered_statement();
    }

    /// Where the production starts that was remembered last.
    pub(super) fn statement_position(&mut self) -> DocumentPosition {
        self.source.statement_position()
    }

    /// Let [`Self::token_position`] be the token remembered by
    /// [`Self::mark_statement`].
    pub(super) fn return_to_statement(&mut self) {
        self.source.return_to_statement();
    }

    /// Tell `comments` of a lexed one. Its text and position take time to
    /// find, and only the first position counts when none is kept.
    fn pass_comment(comments: &mut CommentTrack, source: &mut ReadAhead<R>, spelled: Spelled<'_>) {
        if !comments.is_capturing()
            && let Some(first) = comments.seen().first()
        {
            comments.comment("", first);
            return;
        }
        let position = source.comment_position();
        let spelled = match spelled {
            Spelled::Buffered(range) => &source.buffer()[range],
            Spelled::Spilled(spelled) => spelled,
        };
        let text = str::from_utf8(&spelled[1..]).expect("a comment is lexed as UTF-8");
        comments.comment(text, position);
    }

    /// Skip whitespace a buffered chunk at a time; whether a byte follows.
    async fn skip_whitespace(&mut self) -> Result<bool, ReadError> {
        loop {
            let buffer = self.source.fill().await.map_err(ReadError::Io)?;
            if buffer.is_empty() {
                return Ok(false);
            }
            let skipped = BufferedToken::leading_space(buffer);
            let more = skipped < buffer.len();
            self.comments.space(&buffer[..skipped]);
            self.source.consume(skipped);
            if more {
                return Ok(true);
            }
        }
    }

    /// The next token when it lies wholly in the bytes already buffered,
    /// without awaiting. `None` leaves the rest to [`Self::next`].
    pub(super) fn buffered(&mut self) -> Option<Token> {
        loop {
            let buffer = self.source.buffer();
            match BufferedToken::lex(buffer, self.limit) {
                BufferedToken::Complete {
                    token,
                    skipped,
                    consumed,
                } => {
                    if self.comments.is_capturing() {
                        self.comments.space(&buffer[..skipped]);
                        self.comments.token();
                    }
                    self.source.mark_token(skipped);
                    self.source.consume(consumed);
                    return Some(token);
                }
                BufferedToken::Comment { skipped, consumed } => {
                    self.comments.space(&buffer[..skipped]);
                    self.source.mark_token(skipped);
                    let spelled = Spelled::Buffered(skipped..consumed);
                    Self::pass_comment(&mut self.comments, &mut self.source, spelled);
                    self.source.consume(consumed);
                    if self.comments.exceeded().is_some() {
                        return None;
                    }
                }
                BufferedToken::Deferred { skipped } => {
                    self.comments.space(&buffer[..skipped]);
                    self.source.consume(skipped);
                    return None;
                }
            }
        }
    }

    /// The bytes already buffered, for parsers that consume them only
    /// once they succeed. They pass no comment.
    pub(super) fn buffer(&self) -> &[u8] {
        self.source.buffer()
    }

    /// Consume `count` bytes of [`Self::buffer`].
    pub(super) fn consume(&mut self, count: usize) {
        if self.comments.is_capturing() {
            let buffer = self.source.buffer();
            self.comments
                .space(&buffer[..BufferedToken::leading_space(buffer)]);
            self.comments.token();
        }
        self.source.mark_token(0);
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
        if self.comments.is_capturing() {
            self.comments.space(&buffer[..skipped]);
            if found {
                self.comments.token();
            }
        }
        self.source.mark_token(skipped);
        self.source.consume(skipped + usize::from(found));
        found
    }

    /// [`Self::next`] behind a box, for callers that have already tried
    /// [`Self::buffered`]: only tokens that cross the end of the read-ahead
    /// buffer get here, so the parser's futures carry a pointer instead of
    /// the spilling lexer's state.
    #[cold]
    pub(super) fn next_unbuffered(&mut self) -> UnbufferedToken<'_> {
        Box::pin(self.next())
    }

    pub(super) async fn next(&mut self) -> Result<Option<Token>, ReadError> {
        loop {
            if let Some(token) = self.buffered() {
                return Ok(Some(token));
            }
            if let Some(limit) = self.comments.exceeded() {
                let limit = limit.get();
                return Err(ReadError::CommentLimit { limit });
            }
            let more = self.skip_whitespace().await?;
            self.source.mark_token(0);
            if !more {
                return Ok(None);
            }
            if let Some(token) = self.lex().await? {
                self.comments.token();
                return Ok(Some(token));
            }
        }
    }

    /// Lex the token at the start of the buffer, reading more input while
    /// the token crosses its end; `None` after a comment. Only the token's
    /// bytes are consumed.
    async fn lex(&mut self) -> Result<Option<Token>, ReadError> {
        let limit = self.limit;
        // One byte more than a token may have shows that it has ended. Never
        // looking further makes the outcome independent of what is buffered.
        let most = limit.saturating_add(1);
        let buffer = self.source.fill().await.map_err(ReadError::Io)?;
        let window = &buffer[..buffer.len().min(most)];
        match Self::lexed(window, window.is_empty(), limit)? {
            Err(LexFailure::Incomplete) if window.len() > limit => {
                return Err(ReadError::TokenLimit { limit });
            }
            Err(LexFailure::Incomplete) if !window.is_empty() => {}
            Err(failure) => return Err(failure.into_error()),
            Ok((token, used)) => {
                if token.is_none() {
                    let spelled = Spelled::Buffered(0..used);
                    Self::pass_comment(&mut self.comments, &mut self.source, spelled);
                }
                self.source.consume(used);
                return Ok(token);
            }
        }
        self.spill.clear();
        let mut end = EndScan::new();
        loop {
            let buffer = self.source.fill().await.map_err(ReadError::Io)?;
            let eof = buffer.is_empty();
            let held = self.spill.len();
            let taken = buffer.len().min(most.saturating_sub(held));
            self.spill.extend_from_slice(&buffer[..taken]);
            let due = end.is_due(&self.spill) || eof || self.spill.len() > limit;
            if !due {
                self.source.consume(taken);
                continue;
            }
            match Self::lexed(&self.spill, eof, limit)? {
                Err(LexFailure::Incomplete) if !eof => {
                    if self.spill.len() > limit {
                        return Err(ReadError::TokenLimit { limit });
                    }
                    self.source.consume(taken);
                }
                Err(failure) => return Err(failure.into_error()),
                Ok((token, used)) => {
                    if token.is_none() {
                        let spelled = Spelled::Spilled(&self.spill[..used]);
                        Self::pass_comment(&mut self.comments, &mut self.source, spelled);
                    }
                    self.source.consume(used - held);
                    return Ok(token);
                }
            }
        }
    }

    /// Lex one token from `bytes`, complete when `eof`, with the number of
    /// bytes it spans. A token over `limit` bytes is a [`ReadError`].
    fn lexed(
        bytes: &[u8],
        eof: bool,
        limit: usize,
    ) -> Result<Result<(Option<Token>, usize), LexFailure>, ReadError> {
        let mut input: Input<'_> = Partial::new(bytes);
        if eof {
            let _ = input.complete();
        }
        let lexeme = match Lexeme::read(&mut input) {
            Ok(lexeme) => lexeme,
            Err(failure) => return Ok(Err(failure)),
        };
        let rest: &[u8] = &input;
        let used = bytes.len() - rest.len();
        if used > limit {
            return Err(ReadError::TokenLimit { limit });
        }
        Ok(Ok((Token::of(lexeme), used)))
    }
}
