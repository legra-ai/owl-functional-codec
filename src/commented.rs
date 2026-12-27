//! Reading comments with what they belong to.

use std::num::NonZeroUsize;

use tokio::io::AsyncRead;

use crate::{Comment, CommentPlace, FunctionalReader, Occurrences};

impl<R: AsyncRead + Unpin + Send> FunctionalReader<R> {
    /// Keep the comments, for [`Self::take_comments`]. Set this before
    /// reading. At most `limit` bytes of comments are held, those that were
    /// not taken yet included; more is
    /// [`ReadError::CommentLimit`](crate::ReadError::CommentLimit).
    #[must_use]
    pub fn with_comments(mut self, limit: NonZeroUsize) -> Self {
        self.lexer.comments_mut().capture(limit);
        self
    }

    /// The comments whose place is known and that were not taken yet, in the
    /// order of the document. Call it after every event, [`Event::End`]
    /// included; then none is missing.
    ///
    /// A comment with a line of its own belongs to the event that comes
    /// next. A comment at the end of a line belongs to the event that ends
    /// there, the last one if there are several. It comes with the event
    /// after that, because an event is returned before the rest of its line
    /// is read. A comment between the tokens of an event is within it.
    /// Comments before the first prefix belong to the document, as do those
    /// before a header without prefixes if an empty line follows.
    ///
    /// [`Event::End`]: crate::Event::End
    #[must_use]
    pub fn take_comments(&mut self) -> Vec<(CommentPlace, Comment)> {
        self.lexer.comments_mut().take()
    }

    /// The number of comments that were read so far, kept or not: after
    /// [`Event::End`](crate::Event::End), all of them.
    pub const fn comments(&self) -> Occurrences {
        self.lexer.comments().seen()
    }
}
