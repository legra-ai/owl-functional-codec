//! The allocations one reader hands to the next, and the reader's memory
//! settings.

use memory_budget::reader::{MemoryBudget, MemoryBudgetError};
use tokio::io::AsyncRead;

use crate::{
    AXIOM_OPERANDS, FunctionalReader, Limits, Stage, budget::MemoryPlan, class_frame::ClassFrame,
    event_budget::EventBudget, lexer::Lexer, prefixes::PrefixTable,
};

/// The buffers of a finished, failed or abandoned reader, for reading
/// another document with [`FunctionalReader::with_buffers`].
///
/// Reading many small documents this way allocates the input buffer and
/// builds the table of the four standard prefixes once. No state of the
/// previous document remains: its prefixes, blank node scope, limits and
/// unread bytes are dropped when the buffers are taken.
///
/// The buffers hold no source, so a pool of them keeps no file open. They
/// retain at most the memory budget of the reader they came from and about
/// 4 KiB more. A reader with a smaller budget releases what exceeds it.
#[derive(Default)]
pub struct ReaderBuffers {
    pub(crate) input: Vec<u8>,
    /// Scratch space for a token that crosses the end of the input buffer.
    pub(crate) spill: Vec<u8>,
    /// The standard prefixes only.
    prefixes: Option<PrefixTable>,
    /// Empty.
    class_frames: Vec<ClassFrame>,
}

impl ReaderBuffers {
    /// The most scratch space for a split token that is kept.
    pub(crate) const MAX_SPILL: usize = 1024;
    /// The most open class constructors that room is kept for.
    const MAX_FRAMES: usize = 16;

    /// Buffers that no reader has used yet.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for ReaderBuffers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReaderBuffers").finish_non_exhaustive()
    }
}

impl<R: AsyncRead + Unpin + Send> FunctionalReader<R> {
    /// The smallest memory budget, 512 bytes.
    pub const MINIMUM_MEMORY_BUDGET: MemoryBudget = MemoryPlan::MINIMUM;

    /// The default memory budget: an input buffer of
    /// [`Self::READ_AHEAD_BYTES`].
    pub const DEFAULT_MEMORY_BUDGET: MemoryBudget = MemoryPlan::DEFAULT;

    /// Read `source` in the buffers of an earlier reader. Only allocations
    /// are reused: every setting starts at its default, as in [`Self::new`].
    #[must_use]
    pub fn with_buffers(source: R, limits: Limits, buffers: ReaderBuffers) -> Self {
        let mut prefixes = buffers.prefixes.unwrap_or_else(PrefixTable::with_standard);
        prefixes.set_limit(limits.prefixes);
        Self {
            lexer: Lexer::new(
                source,
                buffers.input,
                buffers.spill,
                limits.token_bytes.get(),
            ),
            limits,
            class_operand_limit: AXIOM_OPERANDS,
            property_chain_limit: AXIOM_OPERANDS,
            prefixes,
            lookahead: None,
            class_frames: buffers.class_frames,
            blank_scope: None,
            event_budget: EventBudget::for_tokens(limits.token_bytes.get()),
            stage: Stage::Prefixes,
            stopped: false,
            failed_at: None,
        }
    }

    /// Drop the source and everything read from it, and keep the buffers for
    /// another document. The document need not have ended.
    #[must_use]
    pub fn into_buffers(self) -> ReaderBuffers {
        let Self {
            lexer,
            prefixes,
            mut class_frames,
            ..
        } = self;
        let (input, spill) = lexer.into_buffers();
        class_frames.clear();
        class_frames.shrink_to(ReaderBuffers::MAX_FRAMES);
        ReaderBuffers {
            input,
            spill,
            prefixes: prefixes.into_standard(),
            class_frames,
        }
    }

    /// Set the budget of the input buffer. It changes speed and memory,
    /// never which events are read or when an event is returned.
    ///
    /// The budget is *not* a cap on the reader's whole heap. What a document
    /// forces the reader to hold comes on top, each part under its own
    /// limit: a token that crosses the end of the buffer, the prefix table,
    /// and the event being read. The README lists every part.
    ///
    /// A budget above the default starts at the default and doubles only
    /// while reads fill the buffer, so a slow source never pays for it.
    ///
    /// # Errors
    ///
    /// A budget below [`Self::MINIMUM_MEMORY_BUDGET`].
    pub fn with_memory_budget(mut self, budget: MemoryBudget) -> Result<Self, MemoryBudgetError> {
        self.lexer.set_plan(MemoryPlan::try_new(budget)?);
        Ok(self)
    }
}
