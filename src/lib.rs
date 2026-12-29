//! Asynchronous reader and writer for a subset of OWL 2 Functional-Style Syntax.

mod annotation;
mod budget;
mod buffered_token;
mod buffers;
mod class_cursor;
mod class_expression;
mod class_frame;
mod commented;
mod data_range_arity;
mod end_scan;
mod event_budget;
#[cfg(feature = "format")]
mod format;
mod lexeme;
mod lexer;
mod prefixes;
mod read_ahead;
mod read_error;
mod structure_limits;
mod word;
mod write_prefixes;
mod writer;

pub use buffers::ReaderBuffers;
#[cfg(feature = "format")]
pub use format::FunctionalFormat;
pub use memory_budget::reader::{MemoryBudget, MemoryBudgetError};
pub use owl_structural_model::{Comment, CommentPlace, EventComments, EventNumber, Occurrences};
pub use rdf_structural_model::DocumentPosition;
pub use read_error::ReadError;
pub use structure_limits::StructureLimits;
pub use writer::{FunctionalWriter, WriteError, WriteLimits};

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, Axiom, AxiomAnnotations, BlankNodeId, DataRange, Entity, EntityKind, EventRole,
    FacetRestriction, Individual, KeyProperties, ObjectPropertyChain, ObjectPropertyExpression,
    OntologyId, OwlLiteral, SubObjectPropertyExpression, UnaryDataRange, UnorderedPair,
};
use rdf_structural_model::RDF_PLAIN_LITERAL;
use tokio::io::AsyncRead;

use event_budget::EventBudget;
use lexer::{Lexer, Token};
use prefixes::{PrefixRejection, PrefixTable};

/// Syntax error for an n-ary range where OWL 2 requires a unary one.
const UNARY_DATA_RANGE: &str = "a unary data range";

enum BooleanOperator {
    Intersection,
    Union,
    Complement,
}

impl BooleanOperator {
    fn finish_range(self, operands: Vec<DataRange>) -> Result<DataRange, ReadError> {
        match self {
            Self::Intersection => DataRange::data_intersection_of(operands),
            Self::Union => DataRange::data_union_of(operands),
            Self::Complement => {
                let [operand]: [_; 1] = operands
                    .try_into()
                    .map_err(|_| ReadError::Syntax("one complement operand"))?;
                return Ok(DataRange::data_complement_of(operand));
            }
        }
        .map_err(|_| ReadError::Syntax("at least two data range operands"))
    }
}

/// Document resource limits. The token limit also bounds comments and expanded IRIs.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub token_bytes: NonZeroUsize,
    pub prefixes: usize,
}

/// A document event. Exhaust the reader and require `End` before accepting
/// a complete ontology. Earlier events can precede an error.
#[derive(Debug, PartialEq, Eq)]
pub enum Event {
    Prefix {
        name: String,
        namespace: Iri<String>,
    },
    Ontology(OntologyId),
    Import(Iri<String>),
    OntologyAnnotation(Box<Annotation>),
    Axiom(Box<Axiom>),
    End,
}

#[derive(PartialEq, Eq)]
enum Stage {
    Prefixes,
    Imports,
    Annotations,
    Axioms,
    Done,
}

/// A UTF-8 Functional-Style document reader with bounded read-ahead,
/// tokens, and a bounded prefix table. Cancelling an in-flight call stops
/// the reader because the call may have consumed part of a production.
///
/// One byte order mark at the very start of the source is skipped. It counts
/// in positions, which are those in the source.
pub struct FunctionalReader<R> {
    lexer: Lexer<R>,
    limits: Limits,
    structure: StructureLimits,
    prefixes: PrefixTable,
    lookahead: Option<Token>,
    /// Open class constructors, reused across class expressions.
    class_frames: Vec<class_frame::ClassFrame>,
    blank_scope: Option<Iri<String>>,
    /// What the event being read may still hold.
    event_budget: EventBudget,
    stage: Stage,
    stopped: bool,
    failed_at: Option<DocumentPosition>,
    /// Whether an event was returned.
    has_event: bool,
}

impl<R: AsyncRead + Unpin + Send> FunctionalReader<R> {
    /// The default input buffer, see [`Self::with_memory_budget`].
    pub const READ_AHEAD_BYTES: usize = budget::MemoryPlan::FIRST_INPUT;

    pub fn new(source: R, limits: Limits) -> Self {
        Self::with_buffers(source, limits, ReaderBuffers::new())
    }

    /// Set how much structure one event may have. This replaces what
    /// [`Self::with_class_operand_limit`] and
    /// [`Self::with_property_chain_limit`] set before.
    #[must_use]
    pub fn with_structure_limits(mut self, limits: StructureLimits) -> Self {
        self.structure = limits;
        self
    }

    /// Set the maximum number of list operands in one n-ary class axiom, as
    /// [`StructureLimits::with_class_operands`] does.
    pub fn with_class_operand_limit(mut self, limit: NonZeroUsize) -> Self {
        self.structure = self.structure.with_class_operands(limit);
        self
    }

    /// Set the maximum number of members in one object property chain, as
    /// [`StructureLimits::with_chain_members`] does.
    pub fn with_property_chain_limit(mut self, limit: NonZeroUsize) -> Self {
        self.structure = self.structure.with_chain_members(limit);
        self
    }

    /// Set the maximum size of one event, which bounds the memory it takes.
    ///
    /// Every IRI, literal and blank node counts with its text after prefix
    /// expansion, including the document scope of a blank node, and 256 bytes
    /// for the structure around it; so does every nested class expression and
    /// data range. The default is 64 MiB, or four times
    /// [`Limits::token_bytes`] if that is more.
    #[must_use]
    pub fn with_event_bytes_limit(mut self, limit: NonZeroUsize) -> Self {
        self.event_budget = EventBudget::new(limit.get());
        self
    }

    /// Set the application-owned document scope used for anonymous individuals.
    ///
    /// The scope is independent of the ontology IRI. Use a distinct scope
    /// for each independently parsed document.
    #[must_use]
    pub fn with_blank_node_scope(mut self, scope: Iri<String>) -> Self {
        self.blank_scope = Some(scope);
        self
    }

    /// Where the document could not be read further: the byte offset and line
    /// at which the last token that was read starts, or the end of the
    /// document if it ended too early. An axiom or header keyword that is
    /// unknown or out of place is reported where the keyword starts.
    ///
    /// `None` until reading fails, and also when that says nothing about the
    /// document: the source failed, a read was cancelled, or the reader had
    /// stopped already. The position does not depend on how the source
    /// divides the document into reads.
    pub const fn error_position(&self) -> Option<DocumentPosition> {
        self.failed_at
    }

    /// Where the last event starts that [`Self::next_event`] returned: the
    /// byte offset and line of its keyword, or of the closing parenthesis for
    /// [`Event::End`]. Comments above it come before that.
    ///
    /// `None` before the first event, and after reading failed or was
    /// cancelled. Lines are counted only when this is called, and each part of
    /// the document once.
    pub fn event_position(&mut self) -> Option<DocumentPosition> {
        (self.has_event && !self.stopped).then(|| self.lexer.statement_position())
    }

    /// Read the next event; `None` after [`Event::End`].
    ///
    /// Dropping the future once it was polled and before it is ready stops
    /// the reader, because a part of an event may have been consumed: every
    /// later call returns [`ReadError::Stopped`].
    pub async fn next_event(&mut self) -> Result<Option<Event>, ReadError> {
        if self.stopped {
            return Err(ReadError::Stopped);
        }
        if self.stage == Stage::Done {
            return Ok(None);
        }
        self.event_budget.start_event();
        if let Some(event) = self.buffered_class_axiom() {
            self.has_event = true;
            self.end_event(&event);
            return Ok(Some(event));
        }
        self.stopped = true;
        match self.parse_event().await {
            Ok(event) => {
                self.stopped = false;
                self.has_event = true;
                self.end_event(&event);
                Ok(Some(event))
            }
            Err(error) => {
                self.failed_at = error.is_in_document().then(|| self.lexer.token_position());
                Err(error)
            }
        }
    }

    /// Give the comments of `event`, which was just read, their place.
    #[inline]
    fn end_event(&mut self, event: &Event) {
        if !self.lexer.comments().is_capturing() {
            return;
        }
        let role = match event {
            Event::Prefix { .. } => EventRole::Prefix,
            Event::End => EventRole::End,
            _ => EventRole::Content,
        };
        let is_ahead = self.lookahead.is_some();
        self.lexer.comments_mut().event(role, is_ahead);
    }

    async fn parse_event(&mut self) -> Result<Event, ReadError> {
        let token = match self.lookahead.take() {
            Some(token) => token,
            None => self.required("ontology production").await?,
        };
        self.lexer.mark_statement();
        if self.stage == Stage::Prefixes {
            let Token::Word(keyword) = token else {
                return Err(ReadError::Syntax("Prefix or Ontology"));
            };
            self.expect(Token::Open, "opening parenthesis").await?;
            return match keyword.as_str() {
                "Prefix" => self.prefix().await,
                "Ontology" => self.ontology().await,
                _ => Err(self.misplaced(ReadError::Syntax("Prefix or Ontology"))),
            };
        }
        match token {
            Token::Close => {
                if self.lexer.next_unbuffered().await?.is_some() {
                    return Err(ReadError::Syntax("end of document"));
                }
                self.stage = Stage::Done;
                Ok(Event::End)
            }
            Token::Word(keyword) => {
                if keyword == "Annotation" {
                    if self.stage == Stage::Axioms {
                        return Err(ReadError::Syntax("ontology annotations before axioms"));
                    }
                    let annotation = Box::pin(self.annotation(&mut 0)).await?;
                    self.stage = Stage::Annotations;
                    return Ok(Event::OntologyAnnotation(Box::new(annotation)));
                }
                self.expect(Token::Open, "opening parenthesis").await?;
                let annotations = if keyword == "Import" {
                    AxiomAnnotations::empty()
                } else {
                    self.axiom_annotations().await?
                };
                let mut closing_consumed = false;
                let event = match keyword.as_str() {
                    "Import" if self.stage == Stage::Imports => {
                        Event::Import(self.required_iri().await?)
                    }
                    "Import" => {
                        return Err(self.misplaced(ReadError::Syntax(
                            "imports before ontology annotations and axioms",
                        )));
                    }
                    "Declaration" => Event::Axiom(Box::new(self.declaration().await?)),
                    "SubClassOf" => {
                        let sub = self.class_expression().await?;
                        let sup = self.class_expression().await?;
                        Event::Axiom(Box::new(Axiom::sub_class_of(sub, sup)))
                    }
                    "SubObjectPropertyOf" => {
                        let token = self.required("subproperty expression").await?;
                        let sub = if matches!(&token, Token::Word(keyword) if keyword == "ObjectPropertyChain")
                        {
                            SubObjectPropertyExpression::Chain(
                                Box::pin(self.property_chain()).await?,
                            )
                        } else {
                            SubObjectPropertyExpression::Property(
                                self.expand_property_expression(token).await?,
                            )
                        };
                        let sup = self.object_property_expression().await?;
                        Event::Axiom(Box::new(Axiom::sub_object_property_of(sub, sup)))
                    }
                    "EquivalentObjectProperties" | "DisjointObjectProperties" => {
                        let mut properties = Vec::new();
                        loop {
                            let token = self
                                .required("object property or closing parenthesis")
                                .await?;
                            if token == Token::Close {
                                break;
                            }
                            if properties.len() == self.structure.list_operands {
                                return Err(ReadError::ObjectPropertyOperandLimit {
                                    limit: self.structure.list_operands,
                                });
                            }
                            properties.push(self.expand_property_expression(token).await?);
                        }
                        let axiom = if keyword == "EquivalentObjectProperties" {
                            Axiom::equivalent_object_properties(properties)
                        } else {
                            Axiom::disjoint_object_properties(properties)
                        }
                        .map_err(|_| ReadError::Syntax("at least two object property operands"))?;
                        closing_consumed = true;
                        Event::Axiom(Box::new(axiom))
                    }
                    "InverseObjectProperties" => {
                        let first = self.object_property_expression().await?;
                        let second = self.object_property_expression().await?;
                        Event::Axiom(Box::new(Axiom::InverseObjectProperties {
                            properties: UnorderedPair::new(first, second),
                            annotations: AxiomAnnotations::empty(),
                        }))
                    }
                    "ObjectPropertyDomain" | "ObjectPropertyRange" => {
                        let property = self.object_property_expression().await?;
                        let class = self.class_expression().await?;
                        let annotations = AxiomAnnotations::empty();
                        let axiom = if keyword == "ObjectPropertyDomain" {
                            Axiom::ObjectPropertyDomain {
                                property,
                                domain: class,
                                annotations,
                            }
                        } else {
                            Axiom::ObjectPropertyRange {
                                property,
                                range: class,
                                annotations,
                            }
                        };
                        Event::Axiom(Box::new(axiom))
                    }
                    "DataPropertyDomain"
                    | "DataPropertyRange"
                    | "DatatypeDefinition"
                    | "FunctionalDataProperty"
                    | "SubDataPropertyOf" => {
                        let property = self.required_iri().await?;
                        let axiom = match keyword.as_str() {
                            "DataPropertyDomain" => Axiom::data_property_domain(
                                property,
                                self.class_expression().await?,
                            ),
                            "DataPropertyRange" => Axiom::data_property_range(
                                property,
                                UnaryDataRange::try_new(Box::pin(self.data_range()).await?)
                                    .map_err(|_| ReadError::Syntax(UNARY_DATA_RANGE))?,
                            ),
                            "DatatypeDefinition" => Axiom::datatype_definition(
                                property,
                                Box::pin(self.data_range()).await?,
                            ),
                            "SubDataPropertyOf" => {
                                Axiom::sub_data_property_of(property, self.required_iri().await?)
                            }
                            _ => Axiom::functional_data_property(property),
                        };
                        Event::Axiom(Box::new(axiom))
                    }
                    "EquivalentDataProperties" | "DisjointDataProperties" => {
                        let mut properties = Vec::new();
                        loop {
                            let token = self
                                .required("data property or closing parenthesis")
                                .await?;
                            if token == Token::Close {
                                break;
                            }
                            if properties.len() == self.structure.list_operands {
                                return Err(ReadError::DataPropertyOperandLimit {
                                    limit: self.structure.list_operands,
                                });
                            }
                            properties.push(self.expand(token)?);
                        }
                        let axiom = if keyword == "EquivalentDataProperties" {
                            Axiom::equivalent_data_properties(properties)
                        } else {
                            Axiom::disjoint_data_properties(properties)
                        }
                        .map_err(|_| ReadError::Syntax("at least two data property operands"))?;
                        closing_consumed = true;
                        Event::Axiom(Box::new(axiom))
                    }
                    "SameIndividual" | "DifferentIndividuals" => {
                        let mut individuals = Vec::new();
                        loop {
                            let token = self
                                .required("named individual or closing parenthesis")
                                .await?;
                            if token == Token::Close {
                                break;
                            }
                            if individuals.len() == self.structure.list_operands {
                                return Err(ReadError::IndividualOperandLimit {
                                    limit: self.structure.list_operands,
                                });
                            }
                            individuals.push(self.expand_individual(token)?);
                        }
                        let axiom = if keyword == "SameIndividual" {
                            Axiom::same_individual(individuals)
                        } else {
                            Axiom::different_individuals(individuals)
                        }
                        .map_err(|_| ReadError::Syntax("at least two individuals"))?;
                        closing_consumed = true;
                        Event::Axiom(Box::new(axiom))
                    }
                    "DataPropertyAssertion" | "NegativeDataPropertyAssertion" => {
                        let property = self.required_iri().await?;
                        let source = self.individual().await?;
                        let token = self.required("quoted string").await?;
                        let value = self.literal(token).await?;
                        let annotations = AxiomAnnotations::empty();
                        let axiom = if keyword == "NegativeDataPropertyAssertion" {
                            Axiom::NegativeDataPropertyAssertion {
                                property,
                                source,
                                value,
                                annotations,
                            }
                        } else {
                            Axiom::DataPropertyAssertion {
                                property,
                                source,
                                value,
                                annotations,
                            }
                        };
                        Event::Axiom(Box::new(axiom))
                    }
                    "HasKey" => Event::Axiom(Box::new(Box::pin(self.has_key()).await?)),
                    "AnnotationAssertion" => {
                        Event::Axiom(Box::new(self.annotation_assertion().await?))
                    }
                    "SubAnnotationPropertyOf"
                    | "AnnotationPropertyDomain"
                    | "AnnotationPropertyRange" => {
                        let property = self.required_iri().await?;
                        let target = self.required_iri().await?;
                        let axiom = match keyword.as_str() {
                            "SubAnnotationPropertyOf" => {
                                Axiom::sub_annotation_property_of(property, target)
                            }
                            "AnnotationPropertyDomain" => {
                                Axiom::annotation_property_domain(property, target)
                            }
                            _ => Axiom::annotation_property_range(property, target),
                        };
                        Event::Axiom(Box::new(axiom))
                    }
                    "ClassAssertion" => {
                        let class = self.class_expression().await?;
                        let individual = self.individual().await?;
                        Event::Axiom(Box::new(Axiom::class_assertion(class, individual)))
                    }
                    "ObjectPropertyAssertion" | "NegativeObjectPropertyAssertion" => {
                        let property = self.object_property_expression().await?;
                        let source = self.individual().await?;
                        let target = self.individual().await?;
                        let axiom = if keyword == "ObjectPropertyAssertion" {
                            Axiom::object_property_assertion(property, source, target)
                        } else {
                            Axiom::negative_object_property_assertion(property, source, target)
                        };
                        Event::Axiom(Box::new(axiom))
                    }
                    "EquivalentClasses" | "DisjointClasses" | "DisjointUnion" => {
                        let axiom = self.nary_class_axiom(&keyword).await?;
                        closing_consumed = true;
                        Event::Axiom(Box::new(axiom))
                    }
                    _ => {
                        let Some(build) = property_characteristic(&keyword) else {
                            let error = ReadError::Unsupported(keyword.into_string());
                            return Err(self.misplaced(error));
                        };
                        Event::Axiom(Box::new(build(self.object_property_expression().await?)))
                    }
                };
                if !closing_consumed {
                    self.expect(Token::Close, "closing parenthesis").await?;
                }
                let Event::Axiom(axiom) = event else {
                    return Ok(event);
                };
                self.stage = Stage::Axioms;
                // Most axioms carry no annotations: keep their box rather
                // than move the axiom out and into a new one.
                if annotations.is_empty() {
                    return Ok(Event::Axiom(axiom));
                }
                Ok(Event::Axiom(Box::new(axiom.with_annotations(annotations))))
            }
            _ => Err(ReadError::Syntax(
                "import, ontology annotation, axiom, or closing parenthesis",
            )),
        }
    }

    /// An error about the keyword that starts the production being read, so
    /// that it is reported there.
    fn misplaced(&mut self, error: ReadError) -> ReadError {
        self.lexer.return_to_statement();
        error
    }

    async fn prefix(&mut self) -> Result<Event, ReadError> {
        let Token::Word(name) = self.required("prefix name").await? else {
            return Err(ReadError::PrefixDeclaration);
        };
        let name = name.strip_suffix(':').ok_or(ReadError::PrefixDeclaration)?;
        if let Some(standard) = PrefixTable::standard_namespace(name) {
            return self.standard_prefix(name, standard).await;
        }
        let label = self
            .prefixes
            .admit(name)
            .map_err(|rejection| match rejection {
                PrefixRejection::Declaration => ReadError::PrefixDeclaration,
                PrefixRejection::Limit => ReadError::PrefixLimit {
                    limit: self.limits.prefixes,
                },
            })?;
        self.expect(Token::Equals, "prefix equals sign").await?;
        let Token::FullIri(namespace) = self.required("full namespace IRI").await? else {
            return Err(ReadError::Syntax("full namespace IRI"));
        };
        self.expect(Token::Close, "closing prefix parenthesis")
            .await?;
        self.prefixes.bind(label, namespace.clone());
        Ok(Event::Prefix {
            name: name.to_owned(),
            namespace,
        })
    }

    /// A declaration of a predefined prefix, accepted only with its own
    /// namespace. The table already binds it, so nothing is bound or counted.
    async fn standard_prefix(
        &mut self,
        name: &str,
        standard: &'static str,
    ) -> Result<Event, ReadError> {
        self.expect(Token::Equals, "prefix equals sign").await?;
        let Token::FullIri(namespace) = self.required("full namespace IRI").await? else {
            return Err(ReadError::Syntax("full namespace IRI"));
        };
        if namespace.as_str() != standard {
            return Err(ReadError::StandardPrefixNamespace {
                prefix: name.to_owned(),
                namespace,
            });
        }
        self.expect(Token::Close, "closing prefix parenthesis")
            .await?;
        Ok(Event::Prefix {
            name: name.to_owned(),
            namespace,
        })
    }

    async fn ontology(&mut self) -> Result<Event, ReadError> {
        let first = self.required("ontology header or body").await?;
        let id = if is_iri_token(&first) {
            let name = self.expand(first)?;
            let second = self.required("ontology version or body").await?;
            if is_iri_token(&second) {
                OntologyId::versioned(name, self.expand(second)?)
            } else {
                self.lookahead = Some(second);
                OntologyId::named(name)
            }
        } else {
            self.lookahead = Some(first);
            OntologyId::anonymous()
        };
        self.stage = Stage::Imports;
        Ok(Event::Ontology(id))
    }

    async fn declaration(&mut self) -> Result<Axiom, ReadError> {
        let Token::Word(kind) = self.required("entity kind").await? else {
            return Err(ReadError::Syntax("entity kind"));
        };
        let kind = match kind.as_str() {
            "Class" => EntityKind::Class,
            "Datatype" => EntityKind::Datatype,
            "ObjectProperty" => EntityKind::ObjectProperty,
            "DataProperty" => EntityKind::DataProperty,
            "AnnotationProperty" => EntityKind::AnnotationProperty,
            "NamedIndividual" => EntityKind::NamedIndividual,
            _ => return Err(ReadError::Syntax("standard entity kind")),
        };
        self.expect(Token::Open, "opening entity parenthesis")
            .await?;
        let iri = self.required_iri().await?;
        self.expect(Token::Close, "closing entity parenthesis")
            .await?;
        Ok(Axiom::declaration(Entity::new(kind, iri)))
    }

    async fn property_chain(&mut self) -> Result<ObjectPropertyChain, ReadError> {
        self.expect(Token::Open, "opening object property chain parenthesis")
            .await?;
        let mut members = Vec::new();
        loop {
            let token = self
                .required("object property chain member or closing parenthesis")
                .await?;
            if token == Token::Close {
                break;
            }
            if members.len() == self.structure.chain_members {
                return Err(ReadError::PropertyChainLimit {
                    limit: self.structure.chain_members,
                });
            }
            members.push(self.expand_property_expression(token).await?);
        }
        ObjectPropertyChain::try_new(members)
            .map_err(|_| ReadError::Syntax("at least two object property chain members"))
    }

    async fn individual(&mut self) -> Result<Individual, ReadError> {
        let token = self.required("individual").await?;
        self.expand_individual(token)
    }

    fn expand_individual(&mut self, token: Token) -> Result<Individual, ReadError> {
        if let Token::Word(word) = &token
            && let Some(label) = word.strip_prefix("_:")
        {
            // The lexer read the label as a SPARQL 1.0 blank node label.
            let scope = self.blank_scope.as_ref().ok_or_else(|| {
                ReadError::Unsupported("anonymous individual requires a document scope".to_owned())
            })?;
            let limit = self.limits.token_bytes.get();
            if scope.as_str().len() > limit {
                return Err(ReadError::TokenLimit { limit });
            }
            self.event_budget
                .charge(scope.as_str().len().saturating_add(label.len()))?;
            return BlankNodeId::try_new(scope.clone(), label.to_owned())
                .map(Individual::Anonymous)
                .map_err(|_| ReadError::Syntax("blank node identity"));
        }
        self.expand(token).map(Individual::Named)
    }

    async fn object_property_expression(&mut self) -> Result<ObjectPropertyExpression, ReadError> {
        let token = self.required("object property expression").await?;
        self.expand_property_expression(token).await
    }

    async fn expand_property_expression(
        &mut self,
        token: Token,
    ) -> Result<ObjectPropertyExpression, ReadError> {
        if !is_inverse_keyword(&token) {
            return self.expand(token).map(ObjectPropertyExpression::named);
        }
        self.expect(Token::Open, "opening inverse parenthesis")
            .await?;
        let iri = self.required_iri().await?;
        self.expect(Token::Close, "closing inverse parenthesis")
            .await?;
        Ok(ObjectPropertyExpression::inverse_of(iri))
    }

    async fn nary_class_axiom(&mut self, keyword: &str) -> Result<Axiom, ReadError> {
        let head = if keyword == "DisjointUnion" {
            Some(self.required_iri().await?)
        } else {
            None
        };
        let mut classes = Vec::new();
        loop {
            if classes.len() < self.structure.class_operands
                && let Some(class) = self.buffered_class_expression()
            {
                classes.push(class);
                continue;
            }
            let token = self
                .required("class operand or closing parenthesis")
                .await?;
            if token == Token::Close {
                break;
            }
            if classes.len() == self.structure.class_operands {
                return Err(ReadError::ClassOperandLimit {
                    limit: self.structure.class_operands,
                });
            }
            classes.push(self.class_expression_from(token).await?);
        }
        match head {
            Some(class) => Axiom::disjoint_union(class, classes),
            None if keyword == "EquivalentClasses" => Axiom::equivalent_classes(classes),
            None => Axiom::disjoint_classes(classes),
        }
        .map_err(|_| ReadError::Syntax("at least two class list operands"))
    }

    async fn data_range(&mut self) -> Result<DataRange, ReadError> {
        let token = self.required("data range").await?;
        let mut nodes = 0;
        self.data_range_from(token, &mut nodes, 0).await
    }

    async fn data_range_from(
        &mut self,
        mut token: Token,
        nodes: &mut usize,
        enclosing_depth: usize,
    ) -> Result<DataRange, ReadError> {
        let mut frames: Vec<(BooleanOperator, Vec<DataRange>)> = Vec::new();
        loop {
            let range = if token == Token::Close {
                let (operator, operands) = frames.pop().ok_or(ReadError::Syntax("data range"))?;
                operator.finish_range(operands)?
            } else {
                if matches!(frames.last(), Some((BooleanOperator::Complement, operands)) if !operands.is_empty())
                {
                    return Err(ReadError::Syntax("one complement operand"));
                }
                if enclosing_depth + frames.len() >= self.structure.expression_depth {
                    return Err(ReadError::DataRangeLimit {
                        limit: self.structure.expression_depth,
                        dimension: "nesting levels",
                    });
                }
                self.reserve_data_range_node(nodes)?;
                let operator = match &token {
                    Token::Word(word) => match word.as_str() {
                        "DataIntersectionOf" => Some(BooleanOperator::Intersection),
                        "DataUnionOf" => Some(BooleanOperator::Union),
                        "DataComplementOf" => Some(BooleanOperator::Complement),
                        _ => None,
                    },
                    _ => None,
                };
                if let Some(operator) = operator {
                    self.event_budget.charge(0)?;
                    self.expect(Token::Open, "opening data range parenthesis")
                        .await?;
                    frames.push((operator, Vec::new()));
                    token = self.required("data range or closing parenthesis").await?;
                    continue;
                }
                self.range_leaf(token, nodes).await?
            };
            let Some((_, operands)) = frames.last_mut() else {
                return Ok(range);
            };
            operands.push(range);
            token = self.required("data range or closing parenthesis").await?;
        }
    }

    fn reserve_data_range_node(&self, nodes: &mut usize) -> Result<(), ReadError> {
        let limit = self.structure.expression_nodes;
        if *nodes == limit {
            return Err(ReadError::DataRangeLimit {
                limit,
                dimension: "nodes",
            });
        }
        *nodes += 1;
        Ok(())
    }

    async fn range_leaf(
        &mut self,
        token: Token,
        nodes: &mut usize,
    ) -> Result<DataRange, ReadError> {
        let Token::Word(name) = &token else {
            return Ok(DataRange::datatype(self.expand(token)?));
        };
        match name.as_str() {
            "DataOneOf" => {
                self.expect(Token::Open, "opening enumeration parenthesis")
                    .await?;
                let mut literals = Vec::new();
                loop {
                    let token = self
                        .required("literal or closing enumeration parenthesis")
                        .await?;
                    if token == Token::Close {
                        break;
                    }
                    self.reserve_data_range_node(nodes)?;
                    literals.push(self.literal(token).await?);
                }
                DataRange::data_one_of(literals)
                    .map_err(|_| ReadError::Syntax("at least one enumeration literal"))
            }
            "DatatypeRestriction" => {
                self.expect(Token::Open, "opening restriction parenthesis")
                    .await?;
                let datatype = self.required_iri().await?;
                let mut facets = Vec::new();
                loop {
                    let token = self
                        .required("facet IRI or closing restriction parenthesis")
                        .await?;
                    if token == Token::Close {
                        break;
                    }
                    self.reserve_data_range_node(nodes)?;
                    let facet = self.expand(token)?;
                    let token = self.required("facet literal").await?;
                    facets.push(FacetRestriction::new(facet, self.literal(token).await?));
                }
                DataRange::datatype_restriction(datatype, facets)
                    .map_err(|_| ReadError::Syntax("at least one facet and literal pair"))
            }
            _ => Ok(DataRange::datatype(self.expand(token)?)),
        }
    }

    async fn literal(&mut self, token: Token) -> Result<OwlLiteral, ReadError> {
        let Token::Quoted(value) = token else {
            return Err(ReadError::Syntax("quoted string"));
        };
        self.event_budget.charge(value.len())?;
        match self.required("literal suffix or following token").await? {
            Token::Datatype => {
                let datatype = self.required_iri().await?;
                if datatype.as_str() == RDF_PLAIN_LITERAL {
                    return Ok(OwlLiteral::from_plain_literal(value));
                }
                OwlLiteral::typed(value, datatype)
                    .map_err(|_| ReadError::Syntax("typed literal metadata"))
            }
            Token::Language(tag) => {
                self.event_budget.charge(tag.len())?;
                let tag = rdf_structural_model::LanguageTag::try_new(tag)
                    .map_err(|_| ReadError::Syntax("language tag"))?;
                Ok(OwlLiteral::language_tagged(value, tag))
            }
            token => {
                self.lookahead = Some(token);
                Ok(OwlLiteral::string(value))
            }
        }
    }

    async fn has_key(&mut self) -> Result<Axiom, ReadError> {
        let class = self.class_expression().await?;
        self.expect(Token::Open, "opening object key group parenthesis")
            .await?;
        let mut object_properties = Vec::new();
        loop {
            let token = self
                .required("object property or closing key group parenthesis")
                .await?;
            if token == Token::Close {
                break;
            }
            if object_properties.len() == self.structure.list_operands {
                return Err(ReadError::KeyOperandLimit {
                    limit: self.structure.list_operands,
                });
            }
            object_properties.push(self.expand_property_expression(token).await?);
        }

        self.expect(Token::Open, "opening data key group parenthesis")
            .await?;
        let mut data_properties = Vec::new();
        let remaining = self.structure.list_operands - object_properties.len();
        loop {
            let token = self
                .required("data property or closing key group parenthesis")
                .await?;
            if token == Token::Close {
                break;
            }
            if data_properties.len() == remaining {
                return Err(ReadError::KeyOperandLimit {
                    limit: self.structure.list_operands,
                });
            }
            data_properties.push(self.expand(token)?);
        }
        let properties = KeyProperties::try_new(object_properties, data_properties)
            .map_err(|_| ReadError::Syntax("at least one key property"))?;
        Ok(Axiom::has_key(class, properties))
    }

    async fn required_iri(&mut self) -> Result<Iri<String>, ReadError> {
        let token = self.required("IRI").await?;
        self.expand(token)
    }

    async fn required(&mut self, expected: &'static str) -> Result<Token, ReadError> {
        if let Some(token) = self.ready_token() {
            return Ok(token);
        }
        self.lexer
            .next_unbuffered()
            .await?
            .ok_or(ReadError::Syntax(expected))
    }

    /// The lookahead token or a token already buffered, without awaiting.
    /// Hot callers try this before awaiting [`Self::required`], so the
    /// common case builds no future.
    fn ready_token(&mut self) -> Option<Token> {
        self.lookahead.take().or_else(|| self.lexer.buffered())
    }

    async fn expect(&mut self, token: Token, expected: &'static str) -> Result<(), ReadError> {
        if self.lookahead.is_none()
            && let Some(byte) = token.punctuation()
            && self.lexer.take_buffered(byte)
        {
            return Ok(());
        }
        let actual = match self.ready_token() {
            Some(actual) => actual,
            None => self.required(expected).await?,
        };
        if actual == token {
            Ok(())
        } else {
            Err(ReadError::Syntax(expected))
        }
    }

    fn expand(&mut self, token: Token) -> Result<Iri<String>, ReadError> {
        self.prefixes
            .expand_token(token, self.limits.token_bytes.get(), &mut self.event_budget)
    }
}

/// Whether `token` opens an `ObjectInverseOf` property expression.
fn is_inverse_keyword(token: &Token) -> bool {
    matches!(token, Token::Word(keyword) if keyword == "ObjectInverseOf")
}

fn is_iri_token(token: &Token) -> bool {
    matches!(token, Token::FullIri(_)) || matches!(token, Token::Word(word) if word.is_prefixed())
}

type PropertyAxiomBuilder = fn(ObjectPropertyExpression) -> Axiom;

fn property_characteristic(keyword: &str) -> Option<PropertyAxiomBuilder> {
    Some(match keyword {
        "FunctionalObjectProperty" => Axiom::functional_object_property,
        "InverseFunctionalObjectProperty" => Axiom::inverse_functional_object_property,
        "ReflexiveObjectProperty" => Axiom::reflexive_object_property,
        "IrreflexiveObjectProperty" => Axiom::irreflexive_object_property,
        "SymmetricObjectProperty" => Axiom::symmetric_object_property,
        "AsymmetricObjectProperty" => Axiom::asymmetric_object_property,
        "TransitiveObjectProperty" => Axiom::transitive_object_property,
        _ => return None,
    })
}
