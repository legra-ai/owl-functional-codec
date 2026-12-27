//! [`Layout`]: opens an axiom that is too long for one line.
//!
//! It works on the line that the encoder made. One pass measures every
//! bracketed part, and a second one writes them, so the time is proportional
//! to the length of the text before and after. Neither pass recurses.

use super::WriteError;

/// How wide a line may be, and what was measured of the current one.
pub(super) struct Layout {
    /// The characters of a line, with its indentation.
    width: usize,
    /// The characters of every bracketed part, in the order in which they
    /// start; [`TOO_WIDE`] if there is a line break in it.
    // bounded: 4 bytes for each part, which takes at least 3 in the event.
    widths: Vec<u32>,
    /// The parts around the current one.
    // bounded: by the depth limits of the encoder.
    open: Vec<Frame>,
    /// The opened text, kept to use its allocation again.
    // bounded: by the event limit.
    text: Vec<u8>,
}

const TOO_WIDE: u32 = u32::MAX;

/// How long the opened text may become.
pub(super) struct Room {
    /// The bytes that are left of the limit.
    pub(super) bytes: usize,
    /// The limit to name in an error.
    pub(super) limit: usize,
}

/// How the parts of an opened construct are placed.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Shape {
    /// Each part has its own line.
    List,
    /// A restriction: so many parts stay on the opening line.
    Restriction(u8),
    /// An annotation, assertion or declaration: annotations have their own
    /// lines, and all the rest shares one.
    Statement,
    /// The datatype has its own line, and so has each facet with its value.
    Facets,
}

/// A construct that is being opened, or measured.
struct Frame {
    shape: Shape,
    /// The parts of it so far.
    parts: usize,
    /// The last of them was an annotation.
    is_below_annotation: bool,
    /// A part has a line of its own.
    has_lines: bool,
}

/// Reads the parts of a line in order.
struct Parts<'a> {
    line: &'a [u8],
    at: usize,
    /// The number of bracketed parts that started.
    groups: usize,
}

/// What starts or ends at a place in the line.
enum Mark<'a> {
    /// A name, number or literal.
    Atom(&'a [u8]),
    /// The keyword of a bracketed part, which has no bracket in it.
    Open(&'a [u8]),
    Close,
}

impl Shape {
    /// How a construct is opened; `None` if it never is.
    fn of(keyword: &[u8]) -> Option<Self> {
        Some(match keyword {
            b"ObjectInverseOf" => return None,
            b"Declaration"
            | b"Annotation"
            | b"AnnotationAssertion"
            | b"ObjectPropertyAssertion"
            | b"NegativeObjectPropertyAssertion"
            | b"DataPropertyAssertion"
            | b"NegativeDataPropertyAssertion" => Self::Statement,
            b"ObjectSomeValuesFrom"
            | b"ObjectAllValuesFrom"
            | b"ObjectHasValue"
            | b"DataSomeValuesFrom"
            | b"DataAllValuesFrom"
            | b"DataHasValue" => Self::Restriction(1),
            b"ObjectMinCardinality"
            | b"ObjectMaxCardinality"
            | b"ObjectExactCardinality"
            | b"DataMinCardinality"
            | b"DataMaxCardinality"
            | b"DataExactCardinality" => Self::Restriction(2),
            b"DatatypeRestriction" => Self::Facets,
            _ => Self::List,
        })
    }
}

impl Frame {
    const fn new(shape: Shape) -> Self {
        Self {
            shape,
            parts: 0,
            is_below_annotation: false,
            has_lines: false,
        }
    }

    /// Count the next part, and tell whether it starts a line.
    fn place(&mut self, is_annotation: bool) -> bool {
        let index = self.parts;
        self.parts += 1;
        let is_below_annotation = std::mem::replace(&mut self.is_below_annotation, is_annotation);
        let starts = match self.shape {
            Shape::List => true,
            Shape::Restriction(head) => index >= usize::from(head),
            // The annotations come first. Without them all stays on one line.
            Shape::Statement => is_annotation || is_below_annotation,
            Shape::Facets => index == 0 || index % 2 == 1,
        };
        self.has_lines |= starts;
        starts
    }

    /// Whether a part on a line of its own may be opened.
    const fn opens_parts(&self, is_annotation: bool) -> bool {
        !matches!(self.shape, Shape::Statement) || is_annotation
    }
}

impl<'a> Parts<'a> {
    const fn new(line: &'a [u8]) -> Self {
        Self {
            line,
            at: 0,
            groups: 0,
        }
    }

    /// The next mark. The spaces before it are passed.
    fn next(&mut self) -> Option<Mark<'a>> {
        while self.line.get(self.at) == Some(&b' ') {
            self.at += 1;
        }
        let start = self.at;
        if *self.line.get(start)? == b')' {
            self.at += 1;
            return Some(Mark::Close);
        }
        while let Some(&byte) = self.line.get(self.at) {
            match byte {
                b'(' => {
                    let keyword = &self.line[start..self.at];
                    self.at += 1;
                    self.groups += 1;
                    return Some(Mark::Open(keyword));
                }
                b' ' | b')' => break,
                b'"' => self.pass_text(),
                b'<' => self.pass_through(b'>'),
                _ => self.at += 1,
            }
        }
        Some(Mark::Atom(&self.line[start..self.at]))
    }

    /// Pass a quoted text, in which a backslash comes before a quote.
    fn pass_text(&mut self) {
        self.at += 1;
        let ends = |byte: &u8| matches!(byte, b'"' | b'\\');
        while let Some(length) = self.line[self.at..].iter().position(ends) {
            self.at += length;
            if self.line[self.at] == b'"' {
                self.at += 1;
                return;
            }
            // The backslash and what it stands before.
            self.at += 2;
        }
        self.at = self.line.len();
    }

    fn pass_through(&mut self, end: u8) {
        let rest = &self.line[self.at..];
        let length = rest.iter().position(|&byte| byte == end);
        self.at += length.map_or(rest.len(), |length| length + 1);
    }

    /// Pass the rest of a bracketed part of which the keyword was read, and
    /// return its text from `start`.
    fn whole(&mut self, start: usize) -> &'a [u8] {
        let mut depth = 1usize;
        while depth > 0 {
            match self.next() {
                Some(Mark::Open(_)) => depth += 1,
                Some(Mark::Close) => depth -= 1,
                Some(Mark::Atom(_)) => {}
                None => break,
            }
        }
        &self.line[start..self.at]
    }
}

impl Layout {
    const INDENT: usize = 4;

    pub(super) const fn new(width: usize) -> Self {
        Self {
            width,
            widths: Vec::new(),
            open: Vec::new(),
            text: Vec::new(),
        }
    }

    /// Lay out the event that starts at `start` in `bytes`, which is one line
    /// but for the line breaks in its literals.
    pub(super) fn apply(
        &mut self,
        bytes: &mut Vec<u8>,
        start: usize,
        room: &Room,
    ) -> Result<(), WriteError> {
        let Some(line) = bytes[start..].strip_suffix(b"\n") else {
            return Ok(());
        };
        if line.len() <= self.width && !Self::has_break(line) || Self::is_plain_statement(line) {
            return Ok(());
        }
        self.measure(line);
        if self.widths.first().is_none_or(|&width| self.fits(width, 0)) {
            return Ok(());
        }
        self.write(line, room)?;
        bytes.truncate(start);
        bytes.extend_from_slice(&self.text);
        Ok(())
    }

    /// Whether this is a statement without annotations. It stays as it is,
    /// and most of the long lines of an ontology are such definitions.
    fn is_plain_statement(line: &[u8]) -> bool {
        let mut parts = Parts::new(line);
        let Some(Mark::Open(keyword)) = parts.next() else {
            return false;
        };
        Shape::of(keyword) == Some(Shape::Statement)
            && !line[parts.at..].starts_with(b"Annotation(")
    }

    fn has_break(text: &[u8]) -> bool {
        text.iter()
            .fold(false, |has, byte| has | matches!(byte, b'\n' | b'\r'))
    }

    /// Whether a part of `width` characters fits at this depth.
    fn fits(&self, width: u32, depth: usize) -> bool {
        width != TOO_WIDE && width as usize + depth * Self::INDENT <= self.width
    }

    /// Find the width of every bracketed part.
    fn measure(&mut self, line: &[u8]) {
        self.widths.clear();
        // Then every byte is a character of the same line.
        let is_plain = line.is_ascii() && !Self::has_break(line);
        // bounded: by the depth limits of the encoder.
        let mut open: Vec<(usize, usize, usize)> = Vec::new();
        let mut parts = Parts::new(line);
        let (mut counted, mut characters, mut breaks) = (0, 0, 0);
        while let Some(mark) = parts.next() {
            let (before, breaks_before) = (characters, breaks);
            let text = &line[counted..parts.at];
            counted = parts.at;
            if is_plain {
                characters += text.len();
            } else {
                for &byte in text {
                    // The other bytes of a character start with the bits 10.
                    characters += usize::from(byte & 0xC0 != 0x80);
                    breaks += usize::from(matches!(byte, b'\n' | b'\r'));
                }
            }
            match mark {
                Mark::Open(_) => {
                    // The space before a part does not count for it.
                    let space = usize::from(text.first() == Some(&b' '));
                    open.push((self.widths.len(), before + space, breaks_before));
                    self.widths.push(TOO_WIDE);
                }
                Mark::Close => {
                    if let Some((index, start, breaks_before)) = open.pop()
                        && breaks == breaks_before
                    {
                        self.widths[index] = u32::try_from(characters - start).unwrap_or(TOO_WIDE);
                    }
                }
                Mark::Atom(_) => {}
            }
        }
    }

    /// Write `line` with every part opened that does not fit.
    fn write(&mut self, line: &[u8], room: &Room) -> Result<(), WriteError> {
        self.text.clear();
        self.open.clear();
        let mut parts = Parts::new(line);
        while let Some(mark) = parts.next() {
            let (keyword, text) = match mark {
                Mark::Close => {
                    if let Some(closed) = self.open.pop() {
                        if closed.has_lines {
                            self.start_line(room)?;
                        }
                        self.append(b")", room)?;
                    }
                    continue;
                }
                Mark::Atom(text) => (None, text),
                Mark::Open(keyword) => (Some(keyword), keyword),
            };
            let depth = self.open.len();
            let mut may_open = true;
            if let Some(around) = self.open.last_mut() {
                let is_annotation = keyword == Some(b"Annotation");
                let is_first = around.parts == 0;
                let starts_line = around.place(is_annotation);
                may_open = starts_line && around.opens_parts(is_annotation);
                if starts_line {
                    self.start_line(room)?;
                } else if !is_first {
                    self.append(b" ", room)?;
                }
            }
            let Some(keyword) = keyword else {
                self.append(text, room)?;
                continue;
            };
            let start = parts.at - keyword.len() - 1;
            let width = self.widths[parts.groups - 1];
            match Shape::of(keyword) {
                Some(shape) if may_open && !self.fits(width, depth) => {
                    self.append(&line[start..parts.at], room)?;
                    self.open.push(Frame::new(shape));
                }
                _ => self.append(parts.whole(start), room)?,
            }
        }
        self.append(b"\n", room)
    }

    /// Start a line in the construct that is open now.
    fn start_line(&mut self, room: &Room) -> Result<(), WriteError> {
        const SPACES: [u8; 64] = [b' '; 64];
        self.append(b"\n", room)?;
        let mut spaces = self.open.len() * Self::INDENT;
        while spaces > 0 {
            let some = spaces.min(SPACES.len());
            self.append(&SPACES[..some], room)?;
            spaces -= some;
        }
        Ok(())
    }

    fn append(&mut self, text: &[u8], room: &Room) -> Result<(), WriteError> {
        if text.len() > room.bytes - self.text.len() {
            return Err(WriteError::EventLimit { limit: room.limit });
        }
        self.text.extend_from_slice(text);
        Ok(())
    }
}
