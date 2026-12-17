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
use tokio::io::AsyncRead;

use crate::{
    BooleanOperator, EXPRESSION_DEPTH, EXPRESSION_NODES, Event, FunctionalReader, Stage,
    buffered_token::BufferedToken, checked_iri, class_frame::ClassFrame, prefixes::PrefixTable,
    stop::Stop, word::Word,
};

/// Reads tokens from a buffered chunk without consuming it.
pub(crate) struct ClassCursor<'a> {
    chunk: &'a [u8],
    at: usize,
    prefixes: &'a PrefixTable,
    token_bytes: usize,
}

/// A token as the cursor reads it, borrowed from the chunk: the cursor
/// gives up on every other kind.
enum Lexeme<'a> {
    Close,
    /// A bare word: a keyword or a prefixed name.
    Name(&'a str),
    /// The text of a full IRI, between its brackets.
    Iri(&'a str),
}

/// The start of a class expression: complete, or a constructor whose
/// operands follow.
enum Head {
    Complete(ClassExpression),
    Frame(ClassFrame),
}

impl<'a> ClassCursor<'a> {
    pub(crate) fn new(chunk: &'a [u8], prefixes: &'a PrefixTable, token_bytes: usize) -> Self {
        Self {
            chunk,
            at: 0,
            prefixes,
            token_bytes,
        }
    }

    /// Parse one class expression from the start of the chunk. Returns it
    /// and the bytes it spans, or `None` to leave the chunk to the
    /// awaiting parser. `frames` is scratch space.
    pub(crate) fn class_expression(
        mut self,
        frames: &mut Vec<ClassFrame>,
    ) -> Option<(ClassExpression, usize)> {
        let expression = self.expression(frames)?;
        Some((expression, self.at))
    }

    /// Parse one unannotated `SubClassOf`, `EquivalentClasses` or
    /// `DisjointClasses` axiom, keyword included, from the start of the
    /// chunk, with at most `operand_limit` list operands. Returns it and
    /// the bytes it spans, or `None` as [`Self::class_expression`] does.
    pub(crate) fn class_axiom(
        mut self,
        frames: &mut Vec<ClassFrame>,
        operand_limit: usize,
    ) -> Option<(Box<Axiom>, usize)> {
        let Lexeme::Name(keyword) = self.lexeme()? else {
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
                    if classes.len() == operand_limit {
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
                .map(|axiom| (Box::new(axiom), self.at));
            }
            _ => return None,
        };
        self.punctuation(b')')?;
        Some((axiom, self.at))
    }

    fn expression(&mut self, frames: &mut Vec<ClassFrame>) -> Option<ClassExpression> {
        frames.clear();
        let mut nodes = 0;
        loop {
            let lexeme = self.lexeme()?;
            let expression = if let Lexeme::Close = lexeme {
                frames.pop()?.finish().ok()?
            } else {
                let full = frames
                    .last_mut()
                    .is_some_and(|frame| !frame.accepts_operand());
                if full || frames.len() == EXPRESSION_DEPTH || nodes == EXPRESSION_NODES {
                    return None;
                }
                nodes += 1;
                match self.head(lexeme)? {
                    Head::Complete(expression) => expression,
                    Head::Frame(frame) => {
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

    fn head(&mut self, lexeme: Lexeme<'a>) -> Option<Head> {
        let keyword = match lexeme {
            Lexeme::Close => return None,
            Lexeme::Iri(_) => {
                return self
                    .iri(lexeme)
                    .map(ClassExpression::named)
                    .map(Head::Complete);
            }
            Lexeme::Name(name) if Word::split_prefixed(name).is_some() => {
                return self
                    .iri(lexeme)
                    .map(ClassExpression::named)
                    .map(Head::Complete);
            }
            Lexeme::Name(keyword) => keyword,
        };
        let frame = match keyword {
            "ObjectIntersectionOf" => ClassFrame::boolean(BooleanOperator::Intersection),
            "ObjectUnionOf" => ClassFrame::boolean(BooleanOperator::Union),
            "ObjectComplementOf" => ClassFrame::boolean(BooleanOperator::Complement),
            "ObjectSomeValuesFrom" | "ObjectAllValuesFrom" => {
                self.punctuation(b'(')?;
                let property = self.lexeme()?;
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
    fn iri(&self, lexeme: Lexeme<'_>) -> Option<Iri<String>> {
        match lexeme {
            Lexeme::Iri(text) => checked_iri(text.to_owned()).ok(),
            Lexeme::Name(name) if Word::split_prefixed(name).is_some() => {
                self.prefixes.expand(name, self.token_bytes).ok()
            }
            _ => None,
        }
    }

    /// The next lexeme when it lies wholly in the chunk. Words and IRIs
    /// are bounded by the token limit, as the reader's lexer bounds them.
    fn lexeme(&mut self) -> Option<Lexeme<'a>> {
        let chunk: &'a [u8] = self.chunk;
        let rest = &chunk[self.at..];
        let start = BufferedToken::leading_space(rest);
        let token = &rest[start..];
        let (lexeme, length) = match token.first()? {
            b')' => (Lexeme::Close, 1),
            b'<' => {
                let body = &token[1..];
                let end = BufferedToken::run(body, self.token_bytes, Stop::Iri)?;
                (
                    Lexeme::Iri(std::str::from_utf8(&body[..end]).ok()?),
                    end + 2,
                )
            }
            byte if Stop::Word.stops(*byte) => return None,
            _ => {
                let end = BufferedToken::run(token, self.token_bytes, Stop::Word)?;
                (Lexeme::Name(std::str::from_utf8(&token[..end]).ok()?), end)
            }
        };
        self.at += start + length;
        Some(lexeme)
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

impl<R: AsyncRead + Unpin> FunctionalReader<R> {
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
        );
        let parsed = cursor.class_expression(&mut frames);
        self.class_frames = frames;
        let (expression, consumed) = parsed?;
        self.lexer.consume(consumed);
        Some(expression)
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
        );
        let parsed = cursor.class_axiom(&mut frames, self.class_operand_limit);
        self.class_frames = frames;
        let (axiom, consumed) = parsed?;
        self.lexer.consume(consumed);
        self.stage = Stage::Axioms;
        Some(Event::Axiom(axiom))
    }
}
