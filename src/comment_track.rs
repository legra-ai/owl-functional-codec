//! [`CommentTrack`]: counts the comments that the lexer passes, and on
//! request keeps them and finds what each belongs to.

use std::collections::VecDeque;

use rdf_structural_model::DocumentPosition;

use crate::{
    Event, ReadError,
    comment::{Comment, CommentPlace, Comments, EventNumber},
};

/// What the lexer tells about comments and what stands around them.
#[derive(Default)]
pub(crate) struct CommentTrack {
    seen: Comments,
    capture: Option<Box<Capture>>,
}

impl CommentTrack {
    pub(crate) const fn seen(&self) -> Comments {
        self.seen
    }

    pub(crate) fn capture(&mut self, limit: usize) {
        self.capture = Some(Box::new(Capture::new(limit)));
    }

    pub(crate) const fn is_capturing(&self) -> bool {
        self.capture.is_some()
    }

    /// The lexer passed these bytes, all of them white space.
    #[inline]
    pub(crate) fn space(&mut self, bytes: &[u8]) {
        if let Some(capture) = &mut self.capture {
            capture.space(bytes);
        }
    }

    /// The lexer passed a token, or several without a comment between them.
    #[inline]
    pub(crate) fn token(&mut self) {
        if let Some(capture) = &mut self.capture {
            capture.token();
        }
    }

    /// The lexer passed a comment, `#` included.
    pub(crate) fn comment(&mut self, bytes: &[u8], position: DocumentPosition) {
        self.seen.add(position);
        if let Some(capture) = &mut self.capture {
            capture.comment(bytes, position);
        }
    }

    /// The error if the comments held are more than the limit.
    pub(crate) fn check(&self) -> Result<(), ReadError> {
        match &self.capture {
            Some(capture) if capture.is_full => Err(ReadError::CommentLimit {
                limit: capture.limit,
            }),
            _ => Ok(()),
        }
    }

    /// The number of the token that the parser takes next. `held_back` ones
    /// were lexed but not used.
    pub(crate) fn next_token(&self, held_back: bool) -> u64 {
        self.capture
            .as_ref()
            .map_or(0, |capture| capture.tokens - u64::from(held_back))
    }

    /// `event` was read from the tokens from `first` up to `end`.
    #[inline]
    pub(crate) fn event(&mut self, event: &Event, first: u64, end: u64) {
        if let Some(capture) = &mut self.capture {
            capture.event(event, first, end);
        }
    }

    pub(crate) fn take(&mut self) -> Vec<(CommentPlace, Comment)> {
        self.capture
            .as_mut()
            .map(|capture| capture.take())
            .unwrap_or_default()
    }
}

/// A comment and the tokens around it.
struct Scanned {
    comment: Comment,
    /// The number of tokens before it.
    before: u64,
    /// Nothing but white space comes before it on its line.
    is_alone: bool,
}

struct Capture {
    /// The comments after the last event.
    // bounded: with `placed`, by `limit` bytes.
    scanned: VecDeque<Scanned>,
    // bounded: see `scanned`.
    placed: Vec<(CommentPlace, Comment)>,
    /// The bytes of `scanned` and `placed`.
    held: usize,
    limit: usize,
    /// A comment did not fit.
    is_full: bool,
    /// The tokens lexed so far.
    tokens: u64,
    /// The line breaks since the last token or comment.
    breaks: usize,
    /// The last byte was a carriage return.
    is_after_return: bool,
    /// The events read so far.
    events: u64,
}

impl Capture {
    const fn new(limit: usize) -> Self {
        Self {
            scanned: VecDeque::new(),
            placed: Vec::new(),
            held: 0,
            limit,
            is_full: false,
            tokens: 0,
            // The first line has nothing before it.
            breaks: 1,
            is_after_return: false,
            events: 0,
        }
    }

    fn space(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            // `\r\n` is one line break.
            let is_return = byte == b'\r';
            self.breaks += usize::from(is_return || byte == b'\n' && !self.is_after_return);
            self.is_after_return = is_return;
        }
    }

    /// The comment before this place has an empty line after it, if there is
    /// one: the first line break ends the comment itself.
    fn detach(&mut self) {
        if self.breaks > 1
            && let Some(last) = self.scanned.back_mut()
            // A token since the comment has cleared the line breaks.
            && last.before == self.tokens
        {
            last.comment.detach();
        }
        self.breaks = 0;
        self.is_after_return = false;
    }

    fn token(&mut self) {
        self.detach();
        self.tokens += 1;
    }

    fn comment(&mut self, bytes: &[u8], position: DocumentPosition) {
        let is_alone = self.breaks > 0;
        self.detach();
        let text = &bytes[1..];
        let bytes = size_of::<Comment>() + text.len();
        if bytes > self.limit - self.held {
            self.is_full = true;
            return;
        }
        self.held += bytes;
        let text = str::from_utf8(text).expect("a comment is lexed as UTF-8");
        self.scanned.push_back(Scanned {
            comment: Comment::new(text.to_owned(), position, false),
            before: self.tokens,
            is_alone,
        });
    }

    fn event(&mut self, event: &Event, first: u64, end: u64) {
        let number = EventNumber::new(self.events);
        let previous = self.events.checked_sub(1).map(EventNumber::new);
        self.events += 1;
        let start = self.placed.len();
        while let Some(next) = self.scanned.front()
            && (next.before <= first || next.before < end)
            && let Some(next) = self.scanned.pop_front()
        {
            let place = match previous {
                _ if next.before > first => CommentPlace::Within(number),
                Some(previous) if !next.is_alone => CommentPlace::Beside(previous),
                _ => CommentPlace::Above(number),
            };
            self.placed.push((place, next.comment));
        }
        if previous.is_none() {
            self.settle_start(start, event);
        }
        if matches!(event, Event::End) {
            let rest = self.scanned.drain(..);
            self.placed
                .extend(rest.map(|last| (CommentPlace::End, last.comment)));
        }
    }

    /// The comments before the first prefix are those of the document. So
    /// are those before a header without prefixes, but for the ones directly
    /// above it.
    fn settle_start(&mut self, start: usize, first: &Event) {
        let above = self.placed[start..]
            .iter_mut()
            .take_while(|(place, _)| matches!(place, CommentPlace::Above(_)));
        let above = above.collect::<Vec<_>>();
        let of_document = match first {
            Event::Prefix { .. } => above.len(),
            _ => above
                .iter()
                .rposition(|(_, comment)| comment.is_detached())
                .map_or(0, |last| last + 1),
        };
        for (place, _) in above.into_iter().take(of_document) {
            *place = CommentPlace::Start;
        }
    }

    fn take(&mut self) -> Vec<(CommentPlace, Comment)> {
        let taken = std::mem::take(&mut self.placed);
        self.held -= taken
            .iter()
            .map(|(_, comment)| comment.bytes())
            .sum::<usize>();
        taken
    }
}
