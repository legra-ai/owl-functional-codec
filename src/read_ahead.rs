//! [`ReadAhead`]: the input buffer, sized by the memory budget.

use std::io;

use rdf_structural_model::DocumentPosition;
use rdf_winnow::ByteOrderMark;
use tokio::io::{AsyncRead, AsyncReadExt};

use crate::{budget::MemoryPlan, buffered_token::BufferedToken};

/// Where a token starts.
#[derive(Clone, Copy)]
enum TokenStart {
    /// At this index of the buffer.
    Buffered(usize),
    /// In bytes that have left the buffer.
    Passed(DocumentPosition),
}

/// Buffers a source. It reads only when no byte is left, one read at a time
/// and only while polled, so no byte that has arrived waits for a later one.
/// A byte order mark at the start of the document counts as consumed.
pub(crate) struct ReadAhead<R> {
    source: R,
    // bounded: at most `max_capacity`.
    bytes: Vec<u8>,
    /// `bytes[start..]` is not consumed yet; at most `bytes.len()`.
    start: usize,
    /// Whether the document has begun, after a byte order mark if it has one.
    begun: bool,
    /// The document position of the buffer's first byte. Lines are counted
    /// only over text that leaves the buffer.
    front: DocumentPosition,
    /// The place of the last comment in the buffer, or `front`, from which
    /// the next one is counted.
    counted: (usize, DocumentPosition),
    /// The same for the last production whose place was asked for.
    counted_statement: (usize, DocumentPosition),
    /// Where the last token starts.
    token: TokenStart,
    /// Where the production being read starts.
    statement: TokenStart,
    /// The size of the buffer from the next read on.
    capacity: usize,
    /// The size up to which reads that fill the buffer double it.
    max_capacity: usize,
}

impl<R> ReadAhead<R> {
    /// Reads `source` into `buffer`, whatever it held before.
    pub(crate) fn new(source: R, mut buffer: Vec<u8>) -> Self {
        buffer.clear();
        let plan = MemoryPlan::DEFAULT_PLAN;
        Self {
            source,
            bytes: buffer,
            start: 0,
            begun: false,
            front: DocumentPosition::START,
            counted: (0, DocumentPosition::START),
            counted_statement: (0, DocumentPosition::START),
            token: TokenStart::Buffered(0),
            statement: TokenStart::Buffered(0),
            capacity: plan.first_input(),
            max_capacity: plan.max_input(),
        }
    }

    /// Size the buffer by `plan` from the next read on.
    pub(crate) fn set_plan(&mut self, plan: MemoryPlan) {
        self.capacity = plan.first_input();
        self.max_capacity = plan.max_input();
    }

    /// The emptied buffer, no larger than planned.
    pub(crate) fn into_buffer(mut self) -> Vec<u8> {
        self.bytes.clear();
        self.bytes.shrink_to(self.max_capacity);
        self.bytes
    }

    /// The bytes read but not consumed.
    pub(crate) fn buffer(&self) -> &[u8] {
        &self.bytes[self.start..]
    }

    pub(crate) fn consume(&mut self, count: usize) {
        self.start = (self.start + count).min(self.bytes.len());
    }

    /// Record that a token starts `skipped` bytes after the consumed ones.
    #[inline]
    pub(crate) fn mark_token(&mut self, skipped: usize) {
        self.token = TokenStart::Buffered(self.start + skipped);
    }

    /// The document position [`Self::mark_token`] recorded last.
    pub(crate) fn token_position(&self) -> DocumentPosition {
        self.position(self.token)
    }

    /// The document position of the comment that [`Self::mark_token`]
    /// recorded, for comments in the order of the document: the bytes
    /// before it are counted once for all of them.
    pub(crate) fn comment_position(&mut self) -> DocumentPosition {
        match self.token {
            TokenStart::Buffered(index) => {
                let (from, position) = self.counted;
                let position = position.after(&self.bytes[from..index]);
                self.counted = (index, position);
                position
            }
            TokenStart::Passed(position) => position,
        }
    }

    pub(crate) fn mark_statement(&mut self) {
        self.statement = self.token;
    }

    /// Record that a production starts at the first byte of the buffer that
    /// is not whitespace.
    #[inline]
    pub(crate) fn mark_buffered_statement(&mut self) {
        let skipped = BufferedToken::leading_space(self.buffer());
        self.statement = TokenStart::Buffered(self.start + skipped);
    }

    /// The document position of the production that was marked last. Calls
    /// follow the order of the document, so its bytes are counted once for all
    /// of them.
    pub(crate) fn statement_position(&mut self) -> DocumentPosition {
        match self.statement {
            TokenStart::Buffered(index) => {
                let (from, position) = self.counted_statement;
                let position = position.after(&self.bytes[from..index]);
                self.counted_statement = (index, position);
                position
            }
            TokenStart::Passed(position) => position,
        }
    }

    pub(crate) fn return_to_statement(&mut self) {
        self.token = self.statement;
    }

    fn position(&self, start: TokenStart) -> DocumentPosition {
        match start {
            TokenStart::Buffered(index) => self.front.after(&self.bytes[..index]),
            TokenStart::Passed(position) => position,
        }
    }

    /// Empty the buffer, whose bytes are all consumed, and give it its
    /// planned size.
    fn make_room(&mut self) {
        self.token = TokenStart::Passed(self.position(self.token));
        self.statement = TokenStart::Passed(self.position(self.statement));
        self.front = self.front.after(&self.bytes);
        self.counted = (0, self.front);
        self.counted_statement = (0, self.front);
        self.bytes.clear();
        self.start = 0;
        // A larger buffer left by an earlier document is used in full,
        // within the plan.
        self.bytes.shrink_to(self.max_capacity);
        self.capacity = self.capacity.max(self.bytes.capacity());
        if self.bytes.capacity() < self.capacity {
            // Nothing needs copying, so the old buffer goes first.
            self.bytes = Vec::new();
            self.bytes.reserve_exact(self.capacity);
        }
    }

    /// Start after a byte order mark if the document has one. Until a byte
    /// follows it, or shows that there is none, nothing is unconsumed and the
    /// next read adds to the buffer.
    #[cold]
    fn begin(&mut self, complete: bool) {
        let skip = ByteOrderMark::skip(&self.bytes, complete);
        self.start = skip.unwrap_or(self.bytes.len());
        self.begun = complete || self.start < self.bytes.len();
    }
}

impl<R: AsyncRead + Unpin> ReadAhead<R> {
    /// The bytes not consumed yet, after one read when there are none;
    /// empty at the end of the source.
    pub(crate) async fn fill(&mut self) -> io::Result<&[u8]> {
        while self.start == self.bytes.len() {
            if self.begun || self.bytes.is_empty() {
                self.make_room();
            }
            let count = self.source.read_buf(&mut self.bytes).await?;
            if count >= self.capacity {
                // The source may have had more to give.
                self.capacity = (2 * self.capacity).min(self.max_capacity);
            }
            if !self.begun {
                self.begin(count == 0);
            }
            if count == 0 {
                break;
            }
        }
        Ok(self.buffer())
    }
}
