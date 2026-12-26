//! [`Comment`] and [`CommentPlace`]: a comment and the event it belongs to.

use rdf_structural_model::DocumentPosition;

/// One comment of a document, without the `#`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Comment {
    text: String,
    position: DocumentPosition,
    is_detached: bool,
}

impl Comment {
    /// A comment that starts at `position`. Its text is all that stands
    /// between the `#` and the end of the line, white space included. It
    /// `is_detached` if there is an empty line between the comment and what
    /// comes after it.
    #[must_use]
    pub const fn new(text: String, position: DocumentPosition, is_detached: bool) -> Self {
        Self {
            text,
            position,
            is_detached,
        }
    }

    /// The text after the `#`.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Where the comment starts in the document.
    #[must_use]
    pub const fn position(&self) -> DocumentPosition {
        self.position
    }

    /// Whether an empty line follows.
    #[must_use]
    pub const fn is_detached(&self) -> bool {
        self.is_detached
    }

    /// The memory that the comment takes, inline and on the heap.
    #[must_use]
    pub const fn bytes(&self) -> usize {
        size_of::<Self>() + self.text.len()
    }

    pub(crate) const fn detach(&mut self) {
        self.is_detached = true;
    }
}

/// Which event of a document. The first that
/// [`FunctionalReader::next_event`](crate::FunctionalReader::next_event)
/// returns has the number 0, whatever its kind.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct EventNumber(u64);

impl EventNumber {
    /// The event that has `number` others before it.
    #[must_use]
    pub const fn new(number: u64) -> Self {
        Self(number)
    }

    /// The number of events before it.
    #[must_use]
    pub const fn get(self) -> u64 {
        self.0
    }
}

/// What a comment belongs to. A program that changes the order of the axioms
/// can move the comment with its event.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CommentPlace {
    /// At the top: it belongs to the document.
    Start,
    /// Above an event, on a line of its own. Above
    /// [`Event::End`](crate::Event::End) are the comments after the last
    /// axiom and before the closing parenthesis.
    Above(EventNumber),
    /// Between the first and the last token of an event.
    Within(EventNumber),
    /// After an event, on the line where it ends.
    Beside(EventNumber),
    /// After the closing parenthesis of the ontology.
    End,
}

/// The comments that a reader has seen. They are not part of the ontology,
/// so a program that writes the document again without asking for them loses
/// them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Comments {
    count: u64,
    first: Option<DocumentPosition>,
}

impl Comments {
    /// The number of comments. A comment goes on to the end of its line.
    #[must_use]
    pub const fn count(self) -> u64 {
        self.count
    }

    /// Where the first one starts.
    #[must_use]
    pub const fn first(self) -> Option<DocumentPosition> {
        self.first
    }

    pub(crate) fn add(&mut self, position: DocumentPosition) {
        self.count += 1;
        self.first.get_or_insert(position);
    }
}
