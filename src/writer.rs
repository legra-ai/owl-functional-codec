use std::{fmt, io, num::NonZeroUsize};

use iri_namespace::IriPlace;
use iri_rfc3987::Iri;
use owl_structural_model::{
    Annotation, AnnotationSubject, AnnotationValue, Axiom, BlankNodeId, BuiltInEntity,
    ClassExpression, DataRange, EntityKind, EventComments, Individual, ObjectPropertyExpression,
    OwlLiteral, SubObjectPropertyExpression,
};
use rdf_structural_model::RDF_PLAIN_LITERAL;
use rdf_winnow::is_blank_node_label;
use tokio::io::{AsyncWrite, AsyncWriteExt};

use crate::{
    Event, Stage, StructureLimits, prefixes::PrefixRejection, write_prefixes::WritePrefixes,
};

mod comments;
mod layout;

use comments::Space;
use layout::{Layout, Room};

/// Limits on one UTF-8 event and the prefix names retained before the header.
#[derive(Clone, Copy, Debug)]
pub struct WriteLimits {
    /// Maximum encoded bytes per event, including punctuation and newline.
    pub event_bytes: NonZeroUsize,
    /// Maximum number of distinct prefix declarations.
    pub prefixes: usize,
}

/// An event-order, capability, resource, or sink error.
#[derive(Debug)]
pub enum WriteError {
    Io(io::Error),
    Order,
    Unsupported(&'static str),
    EventLimit {
        limit: usize,
    },
    AxiomOperandLimit {
        production: &'static str,
        limit: usize,
    },
    PrefixLimit {
        limit: usize,
    },
    PrefixDeclaration,
    Stopped,
}

impl fmt::Display for WriteError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "Functional-Style output failed: {error}"),
            Self::Order => f.write_str("event is out of Functional-Style document order"),
            Self::Unsupported(production) => {
                write!(
                    f,
                    "unsupported Functional-Style output construct {production}"
                )
            }
            Self::EventLimit { limit } => write!(f, "encoded event exceeds {limit} bytes"),
            Self::AxiomOperandLimit { production, limit } => {
                write!(f, "{production} exceeds {limit} operands")
            }
            Self::PrefixLimit { limit } => {
                write!(f, "document exceeds {limit} prefix declarations")
            }
            Self::PrefixDeclaration => {
                f.write_str("invalid, duplicate, or reserved prefix declaration")
            }
            Self::Stopped => {
                f.write_str("writer stopped after an unsuccessful or interrupted write")
            }
        }
    }
}

impl std::error::Error for WriteError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

/// Write one UTF-8 ontology document to an asynchronous sink.
///
/// The writer validates and bounds an event before awaiting its write. An
/// output error or an interrupted write stops the writer, since bytes of the
/// event may already have reached the sink.
pub struct FunctionalWriter<W> {
    sink: W,
    limits: WriteLimits,
    structure: StructureLimits,
    stage: Stage,
    prefixes: WritePrefixes,
    /// One event's encoding, reused so each event does not regrow a buffer.
    buffer: Vec<u8>,
    blank_scope: Option<Iri<String>>,
    /// What was written last.
    space: Space,
    /// Opens axioms that are too long, if asked for.
    layout: Option<Layout>,
    stopped: bool,
}

impl<W: AsyncWrite + Unpin> FunctionalWriter<W> {
    pub fn new(sink: W, limits: WriteLimits) -> Self {
        Self {
            sink,
            limits,
            structure: StructureLimits::new(),
            stage: Stage::Prefixes,
            prefixes: WritePrefixes::new(limits.prefixes),
            buffer: Vec::new(),
            blank_scope: None,
            space: Space::Empty,
            layout: None,
            stopped: false,
        }
    }

    /// Set how much structure one event may have. Use the same limits when
    /// reading. This replaces what [`Self::with_class_operand_limit`] and
    /// [`Self::with_property_chain_limit`] set before.
    #[must_use]
    pub fn with_structure_limits(mut self, limits: StructureLimits) -> Self {
        self.structure = limits;
        self
    }

    /// Set the operand limit for n-ary class axioms. Use the same limit when reading.
    #[must_use]
    pub fn with_class_operand_limit(mut self, limit: NonZeroUsize) -> Self {
        self.structure = self.structure.with_class_operands(limit);
        self
    }

    /// Set the object property chain limit. Use the same limit when reading.
    #[must_use]
    pub fn with_property_chain_limit(mut self, limit: NonZeroUsize) -> Self {
        self.structure = self.structure.with_chain_members(limit);
        self
    }

    /// Open an axiom or annotation that is longer than `characters` over
    /// several lines, indented by four spaces. Without this, each is one line.
    ///
    /// The indentation counts, and a comment beside the axiom does not. Some
    /// things are never divided, such as a literal, so a line can still be
    /// longer. The README has the rules. The spaces count for
    /// [`WriteLimits::event_bytes`], and the opened text is held beside the
    /// one that it is made of, so an event can take that twice.
    #[must_use]
    pub fn with_line_width(mut self, characters: NonZeroUsize) -> Self {
        self.layout = Some(Layout::new(characters.get()));
        self
    }

    /// Write one event. A successful `End` closes the document and flushes the
    /// sink. Validation errors leave the writer and sink ready for another
    /// event at the current position.
    pub async fn write_event(&mut self, event: &Event) -> Result<(), WriteError> {
        self.write_commented(event, EventComments::default()).await
    }

    /// Write one event with the comments above and beside it. The event
    /// limit is for all of them together, and if the event is refused, no
    /// comment is written.
    ///
    /// A comment ends with its line in this syntax. So one of several lines
    /// becomes as many comments, and of those beside the event only the
    /// first stays there, if it is a single line. The others go above it. An
    /// empty line follows a comment that is
    /// [detached](owl_structural_model::Comment::is_detached).
    pub async fn write_commented(
        &mut self,
        event: &Event,
        comments: EventComments<'_>,
    ) -> Result<(), WriteError> {
        if self.stopped {
            return Err(WriteError::Stopped);
        }
        let mut bytes = std::mem::take(&mut self.buffer);
        bytes.clear();
        let mut output = Encoder {
            bytes,
            limit: self.limits.event_bytes.get(),
            structure: self.structure,
            reserved: 0,
            blank_scope: self.blank_scope.clone(),
            prefixes: &mut self.prefixes,
        };
        let needs_space = self.space == Space::Missing && matches!(event, Event::Ontology(_));
        if needs_space || !comments.is_empty() {
            output.comments_above(comments, needs_space)?;
        }
        let start = output.bytes.len();
        let mut declared = None;
        let next = match (&self.stage, event) {
            (Stage::Prefixes, Event::Prefix { name, namespace }) => {
                output.append("Prefix(")?;
                output.append(name)?;
                output.append(":=")?;
                output.full_iri(namespace)?;
                output.append(")\n")?;
                let label = output
                    .prefixes
                    .admit(name)
                    .map_err(|rejection| match rejection {
                        PrefixRejection::Declaration => WriteError::PrefixDeclaration,
                        PrefixRejection::Limit => WriteError::PrefixLimit {
                            limit: self.limits.prefixes,
                        },
                    })?;
                declared = Some((label, namespace.clone()));
                Stage::Prefixes
            }
            (Stage::Prefixes, Event::Ontology(id)) => {
                output.append("Ontology(")?;
                // An address stays whole, as in the files of other tools.
                if let Some(iri) = id.ontology_iri() {
                    output.full_iri(iri)?;
                }
                if let Some(version) = id.version_iri() {
                    output.append(" ")?;
                    output.full_iri(version)?;
                }
                output.append("\n")?;
                Stage::Imports
            }
            (Stage::Imports, Event::Import(iri)) => {
                output.append("Import(")?;
                output.full_iri(iri)?;
                output.append(")\n")?;
                Stage::Imports
            }
            (Stage::Imports | Stage::Annotations, Event::OntologyAnnotation(annotation)) => {
                output.annotation(annotation, 1, &mut 0)?;
                output.append("\n")?;
                Stage::Annotations
            }
            (Stage::Imports | Stage::Annotations | Stage::Axioms, Event::Axiom(axiom)) => {
                self.structure.check(axiom)?;
                output.axiom(axiom)?;
                Stage::Axioms
            }
            (Stage::Imports | Stage::Annotations | Stage::Axioms, Event::End) => {
                output.append(")\n")?;
                Stage::Done
            }
            _ => return Err(WriteError::Order),
        };
        if let Some(layout) = &mut self.layout
            && matches!(event, Event::OntologyAnnotation(_) | Event::Axiom(_))
        {
            let limit = output.limit;
            let bytes = limit - start;
            layout.apply(&mut output.bytes, start, &Room { bytes, limit })?;
        }
        output.comment_beside(comments)?;
        self.stopped = true;
        self.sink
            .write_all(&output.bytes)
            .await
            .map_err(WriteError::Io)?;
        if next == Stage::Done {
            self.sink.flush().await.map_err(WriteError::Io)?;
        }
        let space = Space::after(&output.bytes);
        self.blank_scope = output.blank_scope;
        self.buffer = output.bytes;
        if let Some((label, namespace)) = declared {
            self.prefixes.bind(label, namespace);
        }
        self.stage = next;
        self.space = space;
        self.stopped = false;
        Ok(())
    }

    /// Recover the sink. This does not complete or flush the document.
    pub fn into_inner(self) -> W {
        self.sink
    }
}

impl StructureLimits {
    /// Check the lists of an axiom before it is encoded.
    fn check(&self, axiom: &Axiom) -> Result<(), WriteError> {
        let (actual, limit) = match axiom {
            Axiom::EquivalentClasses { classes, .. }
            | Axiom::DisjointClasses { classes, .. }
            | Axiom::DisjointUnion { classes, .. } => {
                (classes.as_slice().len(), self.class_operands)
            }
            Axiom::SubObjectPropertyOf {
                sub_property: SubObjectPropertyExpression::Chain(chain),
                ..
            } => (chain.as_slice().len(), self.chain_members),
            Axiom::EquivalentObjectProperties { properties, .. }
            | Axiom::DisjointObjectProperties { properties, .. } => {
                (properties.as_slice().len(), self.list_operands)
            }
            Axiom::EquivalentDataProperties { properties, .. }
            | Axiom::DisjointDataProperties { properties, .. } => {
                (properties.as_slice().len(), self.list_operands)
            }
            Axiom::SameIndividual { individuals, .. }
            | Axiom::DifferentIndividuals { individuals, .. } => {
                (individuals.as_slice().len(), self.list_operands)
            }
            _ => return Ok(()),
        };
        if actual > limit {
            return Err(WriteError::AxiomOperandLimit {
                production: axiom.kind().functional_syntax_production(),
                limit,
            });
        }
        Ok(())
    }
}

struct Encoder<'a> {
    bytes: Vec<u8>,
    limit: usize,
    structure: StructureLimits,
    reserved: usize,
    blank_scope: Option<Iri<String>>,
    prefixes: &'a mut WritePrefixes,
}

impl Encoder<'_> {
    fn append(&mut self, text: &str) -> Result<(), WriteError> {
        if text.len() > self.limit - self.reserved - self.bytes.len() {
            return Err(WriteError::EventLimit { limit: self.limit });
        }
        self.bytes.extend_from_slice(text.as_bytes());
        Ok(())
    }

    fn iri(&mut self, iri: &Iri<String>) -> Result<(), WriteError> {
        self.placed_iri(iri, IriPlace::Object)
    }

    fn placed_iri(&mut self, iri: &Iri<String>, place: IriPlace) -> Result<(), WriteError> {
        let Some(name) = self.prefixes.name(iri.as_str(), place) else {
            return self.full_iri(iri);
        };
        if name.len() > self.limit - self.reserved - self.bytes.len() {
            return Err(WriteError::EventLimit { limit: self.limit });
        }
        name.append_to(&mut self.bytes);
        Ok(())
    }

    fn full_iri(&mut self, iri: &Iri<String>) -> Result<(), WriteError> {
        self.append("<")?;
        self.append(iri.as_str())?;
        self.append(">")
    }

    fn individual(&mut self, individual: &Individual) -> Result<(), WriteError> {
        match individual {
            Individual::Named(iri) => self.iri(iri),
            Individual::Anonymous(blank) => self.blank(blank),
        }
    }

    fn blank(&mut self, blank: &BlankNodeId) -> Result<(), WriteError> {
        if !is_blank_node_label(blank.label()) {
            return Err(WriteError::Unsupported("SPARQL 1.0 blank node label"));
        }
        if blank.scope().as_str().len() > self.limit {
            return Err(WriteError::EventLimit { limit: self.limit });
        }
        match &self.blank_scope {
            Some(scope) if scope != blank.scope() => {
                return Err(WriteError::Unsupported(
                    "multiple anonymous individual scopes in one document",
                ));
            }
            Some(_) => {}
            None => self.blank_scope = Some(blank.scope().clone()),
        }
        self.append("_:")?;
        self.append(blank.label())
    }

    fn axiom(&mut self, axiom: &Axiom) -> Result<(), WriteError> {
        let start = self.bytes.len();
        self.axiom_body(axiom)?;
        if axiom.annotations().is_empty() {
            return Ok(());
        }
        let insertion = start
            + self.bytes[start..]
                .iter()
                .position(|byte| *byte == b'(')
                .expect("encoded axiom has an opening parenthesis")
            + 1;
        let mut annotations = Encoder {
            bytes: Vec::new(),
            limit: self.limit,
            structure: self.structure,
            reserved: self.bytes.len(),
            blank_scope: self.blank_scope.take(),
            prefixes: &mut *self.prefixes,
        };
        let mut nodes = 0;
        for annotation in axiom.annotations().as_slice() {
            annotations.annotation(annotation, 1, &mut nodes)?;
            annotations.append(" ")?;
        }
        self.blank_scope = annotations.blank_scope;
        self.bytes.splice(insertion..insertion, annotations.bytes);
        Ok(())
    }

    fn annotation(
        &mut self,
        annotation: &Annotation,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<(), WriteError> {
        if depth > self.structure.annotation_depth || *nodes == self.structure.annotation_nodes {
            return Err(WriteError::Unsupported("annotation structure limit"));
        }
        *nodes += 1;
        self.append("Annotation(")?;
        for nested in annotation.annotations().as_slice() {
            self.annotation(nested, depth + 1, nodes)?;
            self.append(" ")?;
        }
        self.placed_iri(annotation.property(), IriPlace::Predicate)?;
        self.append(" ")?;
        self.annotation_value(annotation.value())?;
        self.append(")")
    }

    fn annotation_value(&mut self, value: &AnnotationValue) -> Result<(), WriteError> {
        match value {
            AnnotationValue::Iri(iri) => self.iri(iri),
            AnnotationValue::Literal(value) => self.literal(value),
            AnnotationValue::AnonymousIndividual(blank) => self.blank(blank),
        }
    }

    fn axiom_body(&mut self, axiom: &Axiom) -> Result<(), WriteError> {
        match axiom {
            Axiom::Declaration { entity, .. } => {
                self.append("Declaration(")?;
                self.append(match entity.kind() {
                    EntityKind::Class => "Class",
                    EntityKind::Datatype => "Datatype",
                    EntityKind::ObjectProperty => "ObjectProperty",
                    EntityKind::DataProperty => "DataProperty",
                    EntityKind::AnnotationProperty => "AnnotationProperty",
                    EntityKind::NamedIndividual => "NamedIndividual",
                })?;
                self.append("(")?;
                self.iri(entity.iri())?;
                self.append("))\n")
            }
            Axiom::SubClassOf {
                sub_class: sub,
                super_class: sup,
                ..
            } => {
                self.append("SubClassOf(")?;
                self.class_expression(sub)?;
                self.append(" ")?;
                self.class_expression(sup)?;
                self.append(")\n")
            }
            Axiom::EquivalentClasses { classes, .. } => {
                self.class_list("EquivalentClasses", None, classes.as_slice())
            }
            Axiom::DisjointClasses { classes, .. } => {
                self.class_list("DisjointClasses", None, classes.as_slice())
            }
            Axiom::DisjointUnion { class, classes, .. } => {
                self.class_list("DisjointUnion", Some(class), classes.as_slice())
            }
            Axiom::SubObjectPropertyOf {
                sub_property: SubObjectPropertyExpression::Property(sub),
                super_property: sup,
                ..
            } => self.property_axiom("SubObjectPropertyOf", [sub, sup]),
            Axiom::SubObjectPropertyOf {
                sub_property: SubObjectPropertyExpression::Chain(chain),
                super_property,
                ..
            } => {
                self.append("SubObjectPropertyOf(ObjectPropertyChain(")?;
                self.property_operands(chain.as_slice())?;
                self.append(") ")?;
                self.object_property(super_property)?;
                self.append(")\n")
            }
            Axiom::EquivalentObjectProperties { properties, .. }
            | Axiom::DisjointObjectProperties { properties, .. } => self.property_axiom(
                axiom.kind().functional_syntax_production(),
                properties.as_slice(),
            ),
            Axiom::InverseObjectProperties { properties, .. } => {
                self.property_axiom("InverseObjectProperties", properties.as_slice())
            }
            Axiom::ObjectPropertyDomain {
                property,
                domain: class,
                ..
            }
            | Axiom::ObjectPropertyRange {
                property,
                range: class,
                ..
            } => {
                let keyword = axiom.kind().functional_syntax_production();
                self.append(keyword)?;
                self.append("(")?;
                self.object_property(property)?;
                self.append(" ")?;
                self.class_expression(class)?;
                self.append(")\n")
            }
            Axiom::DataPropertyDomain {
                property, domain, ..
            } => {
                self.append("DataPropertyDomain(")?;
                self.placed_iri(property, IriPlace::Predicate)?;
                self.append(" ")?;
                self.class_expression(domain)?;
                self.append(")\n")
            }
            Axiom::DataPropertyRange {
                property, range, ..
            } => self.property_data_range_axiom(axiom, property, range.as_data_range()),
            Axiom::DatatypeDefinition {
                datatype, range, ..
            } => self.property_data_range_axiom(axiom, datatype, range),
            Axiom::FunctionalDataProperty { property, .. } => {
                self.iri_axiom("FunctionalDataProperty", [property])
            }
            Axiom::SubDataPropertyOf {
                sub_property,
                super_property,
                ..
            } => self.iri_axiom("SubDataPropertyOf", [sub_property, super_property]),
            Axiom::EquivalentDataProperties { properties, .. }
            | Axiom::DisjointDataProperties { properties, .. } => self.iri_axiom(
                axiom.kind().functional_syntax_production(),
                properties.as_slice(),
            ),
            Axiom::SameIndividual { individuals, .. }
            | Axiom::DifferentIndividuals { individuals, .. } => {
                let keyword = axiom.kind().functional_syntax_production();
                self.append(keyword)?;
                self.append("(")?;
                for (index, individual) in individuals.as_slice().iter().enumerate() {
                    if index != 0 {
                        self.append(" ")?;
                    }
                    self.individual(individual)?;
                }
                self.append(")\n")
            }
            Axiom::DataPropertyAssertion {
                property,
                source,
                value,
                ..
            }
            | Axiom::NegativeDataPropertyAssertion {
                property,
                source,
                value,
                ..
            } => {
                self.append(axiom.kind().functional_syntax_production())?;
                self.append("(")?;
                self.placed_iri(property, IriPlace::Predicate)?;
                self.append(" ")?;
                self.individual(source)?;
                self.append(" ")?;
                self.literal(value)?;
                self.append(")\n")
            }
            Axiom::HasKey {
                class, properties, ..
            } => {
                if properties
                    .object_properties()
                    .len()
                    .saturating_add(properties.data_properties().len())
                    > self.structure.list_operands
                {
                    return Err(WriteError::Unsupported("key property limit"));
                }
                self.append("HasKey(")?;
                self.class_expression(class)?;
                self.append(" (")?;
                self.property_operands(properties.object_properties())?;
                self.append(") (")?;
                self.iri_operands(properties.data_properties())?;
                self.append("))\n")
            }
            Axiom::AnnotationAssertion {
                property,
                subject,
                value,
                ..
            } => {
                self.append("AnnotationAssertion(")?;
                self.placed_iri(property, IriPlace::Predicate)?;
                self.append(" ")?;
                match subject {
                    AnnotationSubject::Iri(iri) => self.iri(iri)?,
                    AnnotationSubject::AnonymousIndividual(blank) => self.blank(blank)?,
                }
                self.append(" ")?;
                self.annotation_value(value)?;
                self.append(")\n")
            }
            Axiom::SubAnnotationPropertyOf {
                sub_property,
                super_property,
                ..
            } => self.iri_axiom("SubAnnotationPropertyOf", [sub_property, super_property]),
            Axiom::AnnotationPropertyDomain {
                property, domain, ..
            } => self.iri_axiom("AnnotationPropertyDomain", [property, domain]),
            Axiom::AnnotationPropertyRange {
                property, range, ..
            } => self.iri_axiom("AnnotationPropertyRange", [property, range]),
            Axiom::ClassAssertion {
                class, individual, ..
            } => {
                self.append("ClassAssertion(")?;
                self.class_expression(class)?;
                self.append(" ")?;
                self.individual(individual)?;
                self.append(")\n")
            }
            Axiom::ObjectPropertyAssertion {
                property,
                source,
                target,
                ..
            }
            | Axiom::NegativeObjectPropertyAssertion {
                property,
                source,
                target,
                ..
            } => {
                self.append(axiom.kind().functional_syntax_production())?;
                self.append("(")?;
                self.object_property(property)?;
                self.append(" ")?;
                self.individual(source)?;
                self.append(" ")?;
                self.individual(target)?;
                self.append(")\n")
            }
            Axiom::FunctionalObjectProperty { property, .. }
            | Axiom::InverseFunctionalObjectProperty { property, .. }
            | Axiom::ReflexiveObjectProperty { property, .. }
            | Axiom::IrreflexiveObjectProperty { property, .. }
            | Axiom::SymmetricObjectProperty { property, .. }
            | Axiom::AsymmetricObjectProperty { property, .. }
            | Axiom::TransitiveObjectProperty { property, .. } => {
                self.property_axiom(axiom.kind().functional_syntax_production(), [property])
            }
        }
    }
    fn property_axiom<'a>(
        &mut self,
        keyword: &str,
        properties: impl IntoIterator<Item = &'a ObjectPropertyExpression>,
    ) -> Result<(), WriteError> {
        self.append(keyword)?;
        self.append("(")?;
        self.property_operands(properties)?;
        self.append(")\n")
    }

    fn property_operands<'a>(
        &mut self,
        properties: impl IntoIterator<Item = &'a ObjectPropertyExpression>,
    ) -> Result<(), WriteError> {
        for (index, property) in properties.into_iter().enumerate() {
            if index != 0 {
                self.append(" ")?;
            }
            self.object_property(property)?;
        }
        Ok(())
    }

    fn object_property(&mut self, property: &ObjectPropertyExpression) -> Result<(), WriteError> {
        match property {
            ObjectPropertyExpression::Named(iri) => self.placed_iri(iri, IriPlace::Predicate),
            ObjectPropertyExpression::InverseOf(iri) => {
                self.append("ObjectInverseOf(")?;
                self.iri(iri)?;
                self.append(")")
            }
        }
    }

    fn literal(&mut self, value: &OwlLiteral) -> Result<(), WriteError> {
        // OWL 2 §5.7: such a literal should be written in its short form.
        let plain;
        let value = if value.metadata().datatype().as_str() == RDF_PLAIN_LITERAL {
            plain = OwlLiteral::from_plain_literal(value.lexical());
            &plain
        } else {
            value
        };
        self.append("\"")?;
        for ch in value.lexical().chars() {
            if matches!(ch, '\\' | '"') {
                self.append("\\")?;
            }
            self.append(ch.encode_utf8(&mut [0; 4]))?;
        }
        self.append("\"")?;
        match value.metadata().facets() {
            rdf_structural_model::LiteralFacets::None
                if value.metadata().datatype().as_str()
                    != "http://www.w3.org/2001/XMLSchema#string" =>
            {
                self.append("^^")?;
                self.placed_iri(value.metadata().datatype(), IriPlace::Datatype)?;
            }
            rdf_structural_model::LiteralFacets::None => {}
            rdf_structural_model::LiteralFacets::Language(tag) => {
                self.append("@")?;
                self.append(tag.as_str())?;
            }
            rdf_structural_model::LiteralFacets::Directional { .. } => {
                return Err(WriteError::Unsupported("directional literal"));
            }
        }
        Ok(())
    }

    fn property_data_range_axiom(
        &mut self,
        axiom: &Axiom,
        subject: &Iri<String>,
        range: &DataRange,
    ) -> Result<(), WriteError> {
        self.append(axiom.kind().functional_syntax_production())?;
        self.append("(")?;
        self.iri(subject)?;
        self.append(" ")?;
        let mut nodes = 0;
        self.data_range(range, 1, &mut nodes)?;
        self.append(")\n")
    }

    fn data_range(
        &mut self,
        range: &DataRange,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<(), WriteError> {
        if depth > self.structure.expression_depth {
            return Err(WriteError::Unsupported("data range structure limit"));
        }
        self.reserve_node(nodes, "data range structure limit")?;
        let operands = match range {
            DataRange::Datatype(iri) | DataRange::NaryDatatype { datatype: iri, .. } => {
                return self.iri(iri);
            }
            DataRange::DataIntersectionOf(operands) | DataRange::DataUnionOf(operands) => {
                operands.as_slice()
            }
            DataRange::DataComplementOf(operand) => std::slice::from_ref(operand.as_ref()),
            DataRange::DataOneOf(literals) => {
                self.append("DataOneOf(")?;
                for (index, literal) in literals.as_slice().iter().enumerate() {
                    self.reserve_node(nodes, "data range structure limit")?;
                    if index != 0 {
                        self.append(" ")?;
                    }
                    self.literal(literal)?;
                }
                return self.append(")");
            }
            DataRange::DatatypeRestriction {
                datatype,
                restrictions,
            } => {
                self.append("DatatypeRestriction(")?;
                self.placed_iri(datatype, IriPlace::Datatype)?;
                for restriction in restrictions.as_slice() {
                    self.reserve_node(nodes, "data range structure limit")?;
                    self.append(" ")?;
                    self.iri(restriction.facet())?;
                    self.append(" ")?;
                    self.literal(restriction.value())?;
                }
                return self.append(")");
            }
        };
        self.append(range.kind().functional_syntax_production())?;
        self.append("(")?;
        for (index, operand) in operands.iter().enumerate() {
            if index != 0 {
                self.append(" ")?;
            }
            self.data_range(operand, depth + 1, nodes)?;
        }
        self.append(")")
    }

    fn iri_axiom<'a>(
        &mut self,
        keyword: &str,
        operands: impl IntoIterator<Item = &'a Iri<String>>,
    ) -> Result<(), WriteError> {
        self.append(keyword)?;
        self.append("(")?;
        self.iri_operands(operands)?;
        self.append(")\n")
    }

    fn iri_operands<'a>(
        &mut self,
        operands: impl IntoIterator<Item = &'a Iri<String>>,
    ) -> Result<(), WriteError> {
        for (index, iri) in operands.into_iter().enumerate() {
            if index != 0 {
                self.append(" ")?;
            }
            self.iri(iri)?;
        }
        Ok(())
    }

    fn class_expression(&mut self, expression: &ClassExpression) -> Result<(), WriteError> {
        let mut nodes = 0;
        self.class_expression_at(expression, 1, &mut nodes)
    }

    fn class_expression_at(
        &mut self,
        expression: &ClassExpression,
        depth: usize,
        nodes: &mut usize,
    ) -> Result<(), WriteError> {
        if depth > self.structure.expression_depth {
            return Err(WriteError::Unsupported("class expression structure limit"));
        }
        self.reserve_node(nodes, "class expression structure limit")?;
        if let ClassExpression::Named(iri) = expression {
            return self.iri(iri);
        }
        self.append(expression.kind().functional_syntax_production())?;
        self.append("(")?;
        match expression {
            ClassExpression::ObjectUnionOf(operands)
            | ClassExpression::ObjectIntersectionOf(operands) => {
                for (index, operand) in operands.as_slice().iter().enumerate() {
                    if index != 0 {
                        self.append(" ")?;
                    }
                    self.class_expression_at(operand, depth + 1, nodes)?;
                }
            }
            ClassExpression::ObjectComplementOf(operand) => {
                self.class_expression_at(operand, depth + 1, nodes)?;
            }
            ClassExpression::ObjectOneOf(individuals) => {
                for (index, individual) in individuals.as_slice().iter().enumerate() {
                    self.reserve_node(nodes, "class expression structure limit")?;
                    if index != 0 {
                        self.append(" ")?;
                    }
                    self.individual(individual)?;
                }
            }
            ClassExpression::ObjectSomeValuesFrom { property, filler }
            | ClassExpression::ObjectAllValuesFrom { property, filler } => {
                self.object_property(property)?;
                self.append(" ")?;
                self.class_expression_at(filler, depth + 1, nodes)?;
            }
            ClassExpression::ObjectHasValue {
                property,
                individual,
            } => {
                self.object_property(property)?;
                self.append(" ")?;
                self.individual(individual)?;
            }
            ClassExpression::ObjectHasSelf { property } => self.object_property(property)?,
            ClassExpression::ObjectMinCardinality {
                cardinality,
                property,
                filler,
            }
            | ClassExpression::ObjectMaxCardinality {
                cardinality,
                property,
                filler,
            }
            | ClassExpression::ObjectExactCardinality {
                cardinality,
                property,
                filler,
            } => {
                self.append(cardinality.as_str())?;
                self.append(" ")?;
                self.object_property(property)?;
                if !matches!(filler.as_ref(), ClassExpression::Named(iri) if iri.as_str() == BuiltInEntity::Thing.as_str())
                {
                    self.append(" ")?;
                    self.class_expression_at(filler, depth + 1, nodes)?;
                }
            }
            ClassExpression::DataSomeValuesFrom { properties, range }
            | ClassExpression::DataAllValuesFrom { properties, range } => {
                for property in properties.as_slice() {
                    self.reserve_node(nodes, "class expression structure limit")?;
                    self.placed_iri(property, IriPlace::Predicate)?;
                    self.append(" ")?;
                }
                self.data_range(range, depth + 1, nodes)?;
            }
            ClassExpression::DataHasValue { property, value } => {
                self.placed_iri(property, IriPlace::Predicate)?;
                self.append(" ")?;
                self.literal(value)?;
            }
            ClassExpression::DataMinCardinality {
                cardinality,
                property,
                range,
            }
            | ClassExpression::DataMaxCardinality {
                cardinality,
                property,
                range,
            }
            | ClassExpression::DataExactCardinality {
                cardinality,
                property,
                range,
            } => {
                self.append(cardinality.as_str())?;
                self.append(" ")?;
                self.placed_iri(property, IriPlace::Predicate)?;
                if !matches!(range.as_data_range(), DataRange::Datatype(iri) if iri.as_str() == BuiltInEntity::Literal.as_str())
                {
                    self.append(" ")?;
                    self.data_range(range, depth + 1, nodes)?;
                }
            }
            _ => return Err(WriteError::Unsupported("complex class expression")),
        }
        self.append(")")
    }

    fn reserve_node(&self, nodes: &mut usize, limit: &'static str) -> Result<(), WriteError> {
        if *nodes == self.structure.expression_nodes {
            return Err(WriteError::Unsupported(limit));
        }
        *nodes += 1;
        Ok(())
    }

    fn class_list(
        &mut self,
        keyword: &str,
        head: Option<&Iri<String>>,
        classes: &[ClassExpression],
    ) -> Result<(), WriteError> {
        self.append(keyword)?;
        self.append("(")?;
        if let Some(head) = head {
            self.iri(head)?;
            self.append(" ")?;
        }
        for (index, class) in classes.iter().enumerate() {
            if index != 0 {
                self.append(" ")?;
            }
            self.class_expression(class)?;
        }
        self.append(")\n")
    }
}
