//! [`ReadAhead`]: the input buffer, sized by the memory budget.

use std::io;

use tokio::io::{AsyncRead, AsyncReadExt};

use crate::budget::MemoryPlan;

/// Buffers a source. It reads only when no byte is left, one read at a time
/// and only while polled, so no byte that has arrived waits for a later one.
pub(crate) struct ReadAhead<R> {
    source: R,
    // bounded: at most `max_capacity`.
    bytes: Vec<u8>,
    /// `bytes[start..]` is not consumed yet; at most `bytes.len()`.
    start: usize,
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

    /// Empty the buffer, whose bytes are all consumed, and give it its
    /// planned size, which is returned.
    fn make_room(&mut self) -> usize {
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
        self.capacity
    }
}

impl<R: AsyncRead + Unpin> ReadAhead<R> {
    /// The bytes not consumed yet, after one read when there are none;
    /// empty at the end of the source.
    pub(crate) async fn fill(&mut self) -> io::Result<&[u8]> {
        if self.start == self.bytes.len() {
            let room = self.make_room();
            let count = self.source.read_buf(&mut self.bytes).await?;
            if count >= room {
                // The source may have had more to give.
                self.capacity = (2 * room).min(self.max_capacity);
            }
        }
        Ok(self.buffer())
    }
}
