//! [`ClassCursor`]: the common class expressions, parsed without awaiting
//! when they lie wholly in the read-ahead buffer.
//!
//! The cursor accepts named classes and the boolean and quantifier
//! constructors over named properties, the bulk of real ontologies. It
//! commits nothing: any other construct, a token that crosses the end of
//! the buffer, a comment, a limit, or an error makes it give up, and the
//! reader parses the same bytes again on its awaiting path, which reports
//! errors exactly as before.

use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, ObjectPropertyExpression};
use rdf_winnow::owl::{OwlName, PrefixedName};
use tokio::io::AsyncRead;

use crate::{
    BooleanOperator, Event, FunctionalReader, Stage, StructureLimits,
    buffered_token::BufferedToken, class_frame::ClassFrame, event_budget::EventBudget,
    lexeme::Lexeme, prefixes::PrefixTable,
};

/// Reads tokens from a buffered chunk without consuming it.
pub(crate) struct ClassCursor<'a> {
    chunk: &'a [u8],
    at: usize,
    prefixes: &'a PrefixTable,
    token_bytes: usize,
    limits: StructureLimits,
    /// What the event may still hold.
    budget: EventBudget,
}

/// What a cursor parsed.
pub(crate) struct Parsed<T> {
    pub(crate) value: T,
    /// The bytes of the chunk it spans.
    pub(crate) consumed: usize,
    /// What the event may hold after it.
    pub(crate) budget: EventBudget,
}

/// A token as the cursor reads it, borrowed from the chunk and validated
/// by the lexer: the cursor gives up on every other kind.
enum Item<'a> {
    Close,
    /// A bare word, such as a keyword.
    Keyword(&'a str),
    /// A prefixed name.
    Prefixed(PrefixedName<'a>),
    /// A full IRI.
    Iri(Iri<&'a str>),
}

/// The start of a class expression: complete, or a constructor whose
/// operands follow.
enum Head {
    Complete(ClassExpression),
    Frame(ClassFrame),
}

impl<'a> ClassCursor<'a> {
    pub(crate) fn new(
        chunk: &'a [u8],
        prefixes: &'a PrefixTable,
        token_bytes: usize,
        limits: StructureLimits,
        budget: EventBudget,
    ) -> Self {
        Self {
            chunk,
            at: 0,
            prefixes,
            token_bytes,
            limits,
            budget,
        }
    }

    fn parsed<T>(self, value: T) -> Parsed<T> {
        Parsed {
            value,
            consumed: self.at,
            budget: self.budget,
        }
    }

    /// Parse one class expression from the start of the chunk. Returns it
    /// and the bytes it spans, or `None` to leave the chunk to the
    /// awaiting parser. `frames` is scratch space.
    pub(crate) fn class_expression(
        mut self,
        frames: &mut Vec<ClassFrame>,
    ) -> Option<Parsed<ClassExpression>> {
        let expression = self.expression(frames)?;
        Some(self.parsed(expression))
    }

    /// Parse one unannotated `SubClassOf`, `EquivalentClasses` or
    /// `DisjointClasses` axiom, keyword included, from the start of the
    /// chunk, within the limits. Returns it and
    /// the bytes it spans, or `None` as [`Self::class_expression`] does.
    pub(crate) fn class_axiom(
        mut self,
        frames: &mut Vec<ClassFrame>,
    ) -> Option<Parsed<Box<Axiom>>> {
        let Item::Keyword(keyword) = self.item()? else {
            return None;
        };
        let axiom = match keyword {
            "SubClassOf" => {
                self.punctuation(b'(')?;
                let sub = self.expression(frames)?;
                let sup = self.expression(frames)?;
                Box::new(Axiom::sub_class_of(sub, sup))
            }
            "EquivalentClasses" | "DisjointClasses" => {
                self.punctuation(b'(')?;
                // Two operands is the common count.
                let mut classes = Vec::with_capacity(2);
                while !self.closes() {
                    if classes.len() == self.limits.class_operands {
                        return None;
                    }
                    classes.push(self.expression(frames)?);
                }
                return if keyword == "EquivalentClasses" {
                    Axiom::equivalent_classes(classes)
                } else {
                    Axiom::disjoint_classes(classes)
                }
                .ok()
                .map(|axiom| self.parsed(Box::new(axiom)));
            }
            _ => return None,
        };
        self.punctuation(b')')?;
        Some(self.parsed(axiom))
    }

    fn expression(&mut self, frames: &mut Vec<ClassFrame>) -> Option<ClassExpression> {
        frames.clear();
        let mut nodes = 0;
        loop {
            let item = self.item()?;
            let expression = if let Item::Close = item {
                frames.pop()?.finish().ok()?
            } else {
                let full = frames
                    .last_mut()
                    .is_some_and(|frame| !frame.accepts_operand());
                if full
                    || frames.len() == self.limits.expression_depth
                    || nodes == self.limits.expression_nodes
                {
                    return None;
                }
                nodes += 1;
                match self.head(item)? {
                    Head::Complete(expression) => expression,
                    Head::Frame(frame) => {
                        self.budget.charge(0).ok()?;
                        frames.push(frame);
                        continue;
                    }
                }
            };
            match frames.last_mut() {
                Some(frame) => frame.push(expression),
                None => return Some(expression),
            }
        }
    }

    fn head(&mut self, item: Item<'a>) -> Option<Head> {
        let keyword = match item {
            Item::Close => return None,
            Item::Iri(_) | Item::Prefixed(_) => {
                return self
                    .iri(item)
                    .map(ClassExpression::named)
                    .map(Head::Complete);
            }
            Item::Keyword(keyword) => keyword,
        };
        let frame = match keyword {
            "ObjectIntersectionOf" => ClassFrame::boolean(BooleanOperator::Intersection),
            "ObjectUnionOf" => ClassFrame::boolean(BooleanOperator::Union),
            "ObjectComplementOf" => ClassFrame::boolean(BooleanOperator::Complement),
            "ObjectSomeValuesFrom" | "ObjectAllValuesFrom" => {
                self.punctuation(b'(')?;
                let property = self.item()?;
                let property = ObjectPropertyExpression::named(self.iri(property)?);
                let some = keyword == "ObjectSomeValuesFrom";
                return Some(Head::Frame(ClassFrame::quantifier(some, property)));
            }
            _ => return None,
        };
        self.punctuation(b'(')?;
        Some(Head::Frame(frame))
    }

    /// The IRI a full IRI or prefixed name denotes; `None` for anything
    /// else, keywords included.
    fn iri(&mut self, item: Item<'_>) -> Option<Iri<String>> {
        match item {
            Item::Iri(iri) => {
                self.budget.charge(iri.as_str().len()).ok()?;
                Some(iri.to_owned())
            }
            Item::Prefixed(name) => self
                .prefixes
                .expand_parts(
                    name.prefix(),
                    name.local(),
                    self.token_bytes,
                    &mut self.budget,
                )
                .ok(),
            Item::Close | Item::Keyword(_) => None,
        }
    }

    /// The next item when it lies wholly in the chunk, bounded by the
    /// token limit as the reader's lexer bounds it.
    fn item(&mut self) -> Option<Item<'a>> {
        let chunk: &'a [u8] = self.chunk;
        let rest = &chunk[self.at..];
        let start = BufferedToken::leading_space(rest);
        if rest.get(start) == Some(&b')') {
            self.at += start + 1;
            return Some(Item::Close);
        }
        let (lexeme, length) = BufferedToken::lexeme(&rest[start..], self.token_bytes)?;
        let item = match lexeme {
            Lexeme::Full(iri) => Item::Iri(iri),
            Lexeme::Name(OwlName::Bare(keyword)) => Item::Keyword(keyword),
            Lexeme::Name(OwlName::Prefixed(name)) => Item::Prefixed(name),
            _ => return None,
        };
        self.at += start + length;
        Some(item)
    }

    /// Step over a closing parenthesis when it comes next.
    fn closes(&mut self) -> bool {
        self.punctuation(b')').is_some()
    }

    /// Step over the one-byte token `byte` when it comes next.
    fn punctuation(&mut self, byte: u8) -> Option<()> {
        let rest = &self.chunk[self.at..];
        let skipped = BufferedToken::leading_space(rest);
        (rest.get(skipped) == Some(&byte)).then(|| self.at += skipped + 1)
    }
}

impl<R: AsyncRead + Unpin + Send> FunctionalReader<R> {
    /// The next class expression when it lies wholly in the buffered bytes
    /// and [`ClassCursor`] accepts it; `None` consumes nothing.
    pub(crate) fn buffered_class_expression(&mut self) -> Option<ClassExpression> {
        if self.lookahead.is_some() {
            return None;
        }
        let mut frames = std::mem::take(&mut self.class_frames);
        let cursor = ClassCursor::new(
            self.lexer.buffer(),
            &self.prefixes,
            self.limits.token_bytes.get(),
            self.structure,
            self.event_budget,
        );
        let parsed = cursor.class_expression(&mut frames);
        self.class_frames = frames;
        let expression = parsed?;
        self.lexer.consume(expression.consumed);
        self.event_budget = expression.budget;
        Some(expression.value)
    }

    /// The next event when it is a class axiom [`ClassCursor::class_axiom`]
    /// accepts, lying wholly in the buffered bytes; `None` consumes nothing.
    /// Hot axioms thus skip building the event parser's future.
    pub(crate) fn buffered_class_axiom(&mut self) -> Option<Event> {
        let in_body = matches!(
            self.stage,
            Stage::Imports | Stage::Annotations | Stage::Axioms
        );
        if !in_body || self.lookahead.is_some() {
            return None;
        }
        let mut frames = std::mem::take(&mut self.class_frames);
        let cursor = ClassCursor::new(
            self.lexer.buffer(),
            &self.prefixes,
            self.limits.token_bytes.get(),
            self.structure,
            self.event_budget,
        );
        let parsed = cursor.class_axiom(&mut frames);
        self.class_frames = frames;
        let axiom = parsed?;
        self.lexer.mark_buffered_statement();
        self.lexer.consume(axiom.consumed);
        self.stage = Stage::Axioms;
        Some(Event::Axiom(axiom.value))
    }
}
