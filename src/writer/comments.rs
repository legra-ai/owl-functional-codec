//! Writing comments around the events.

use owl_structural_model::{Comment, EventComments};
use tokio::io::{AsyncWrite, AsyncWriteExt};

use super::{Encoder, FunctionalWriter, WriteError};
use crate::Stage;

/// What the document has before the next event, as far as empty lines matter.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Space {
    /// An event.
    Any,
    /// An empty line, or nothing: the document starts here.
    Empty,
    /// Comments of the document, without an empty line after them. A header
    /// needs one, or they would be above it.
    Missing,
}

impl Space {
    /// The space after an event, of which `bytes` are written last.
    pub(super) fn after(bytes: &[u8]) -> Self {
        if bytes.ends_with(b"\n\n") {
            Self::Empty
        } else {
            Self::Any
        }
    }

    /// The space after comments of the document, the last of them `last`.
    pub(super) const fn after_comments(last: &Comment) -> Self {
        if last.is_detached() {
            Self::Empty
        } else {
            Self::Missing
        }
    }
}

impl<W: AsyncWrite + Unpin> FunctionalWriter<W> {
    /// Write comments that belong to no event, each on lines of its own:
    /// those of the document before its first event or after
    /// [`Event::End`](crate::Event::End). An empty line follows one that is
    /// [detached](Comment::is_detached).
    ///
    /// Together they are limited as one event is.
    pub async fn write_comments(&mut self, comments: &[Comment]) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        let Some(last) = comments.last() else {
            return Ok(());
        };
        let mut output = Encoder {
            bytes: Vec::new(),
            limit: self.limits.event_bytes.get(),
            structure: self.structure,
            reserved: 0,
            blank_scope: None,
            prefixes: &mut self.prefixes,
        };
        output.own_lines(comments)?;
        let bytes = output.bytes;
        self.stopped = true;
        self.sink.write_all(&bytes).await.map_err(WriteError::Io)?;
        if self.stage == Stage::Done {
            self.sink.flush().await.map_err(WriteError::Io)?;
        }
        self.space = Space::after_comments(last);
        self.stopped = false;
        Ok(())
    }

    /// Write an empty line, to set apart groups of axioms for example. Nothing
    /// is written if there is one already, or at the start of the document.
    ///
    /// A comment that comes last before it reads back as
    /// [detached](Comment::is_detached).
    pub async fn write_empty_line(&mut self) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        if self.space == Space::Empty {
            return Ok(());
        }
        self.stopped = true;
        self.sink.write_all(b"\n").await.map_err(WriteError::Io)?;
        if self.stage == Stage::Done {
            self.sink.flush().await.map_err(WriteError::Io)?;
        }
        self.space = Space::Empty;
        self.stopped = false;
        Ok(())
    }
}

impl Encoder<'_> {
    /// The comments above an event. Without an empty line before a header,
    /// the comments of the document would be above it too.
    pub(super) fn comments_above(
        &mut self,
        comments: EventComments<'_>,
        needs_space: bool,
    ) -> Result<(), WriteError> {
        if needs_space {
            self.append("\n")?;
        }
        self.own_lines(comments.on_own_lines())
    }

    /// The comment beside the event that was just encoded.
    pub(super) fn comment_beside(&mut self, comments: EventComments<'_>) -> Result<(), WriteError> {
        let Some(comment) = comments.at_line_end() else {
            return Ok(());
        };
        // Every event ends with a line break, which now comes later.
        self.bytes.pop();
        self.append(" ")?;
        self.own_lines([comment])
    }

    fn own_lines<'a>(
        &mut self,
        comments: impl IntoIterator<Item = &'a Comment>,
    ) -> Result<(), WriteError> {
        for comment in comments {
            for line in comment.lines() {
                self.append("#")?;
                self.append(line)?;
                self.append("\n")?;
            }
            if comment.is_detached() {
                self.append("\n")?;
            }
        }
        Ok(())
    }
}
