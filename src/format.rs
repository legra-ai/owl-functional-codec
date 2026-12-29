//! Functional-Style Syntax for a program that takes any ontology format.

use std::num::NonZeroUsize;

use owl_structural_model::{
    DeclarationContext, DocumentBytes, DocumentEvent, DocumentItem, DocumentSyntax, EventItems,
    EventReader, FormatError, FormatInput, ImportIri, OntologyFormat, OpenedDocument, Pulled,
};
use tokio::io::{AsyncRead, BufReader};

use crate::{Event, FunctionalReader, Limits, ReadError};

/// Reads OWL 2 Functional-Style Syntax for a loader or a tool that takes any
/// [`OntologyFormat`].
///
/// A blank node is scoped to its document. The limits are those of the reader,
/// with a token of at most 1 MiB and at most 4096 prefixes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FunctionalFormat;

impl FunctionalFormat {
    const LIMITS: Limits = Limits {
        token_bytes: NonZeroUsize::new(1 << 20).expect("1 MiB is not zero"),
        prefixes: 4096,
    };
}

impl OntologyFormat for FunctionalFormat {
    type Items<S, D>
        = EventItems<Pulled<'static, DocumentEvent>>
    where
        S: DocumentBytes + 'static,
        D: DeclarationContext + 'static;

    fn reads(&self, syntax: DocumentSyntax) -> bool {
        syntax == DocumentSyntax::Functional
    }

    async fn open<S, D>(
        &self,
        mut input: FormatInput<'_, S>,
        _: D,
    ) -> Result<OpenedDocument<Self::Items<S, D>>, FormatError>
    where
        S: DocumentBytes + 'static,
        D: DeclarationContext + 'static,
    {
        let scope = input.location().iri().clone();
        let bytes = BufReader::new(input.read().await?);
        let reader = FunctionalReader::new(bytes, Self::LIMITS).with_blank_node_scope(scope);
        OpenedDocument::from_reader(Events(reader)).await
    }
}

/// The events of one document, without its prefixes.
struct Events<R>(FunctionalReader<BufReader<R>>);

impl<R: AsyncRead + Send + Unpin> EventReader for Events<R> {
    async fn next_event(&mut self) -> Result<Option<DocumentEvent>, FormatError> {
        loop {
            let event = match self.0.next_event().await {
                Ok(event) => event,
                Err(error) => return Err(error.into_format_error().at(self.0.error_position())),
            };
            return Ok(Some(match event {
                Some(Event::Ontology(id)) => DocumentEvent::Ontology(id),
                Some(Event::Import(iri)) => DocumentEvent::Import(ImportIri::new(iri)),
                Some(Event::OntologyAnnotation(annotation)) => {
                    DocumentEvent::Item(DocumentItem::OntologyAnnotation(annotation))
                }
                Some(Event::Axiom(axiom)) => DocumentEvent::Item(DocumentItem::Axiom(*axiom)),
                Some(Event::Prefix { .. }) => continue,
                Some(Event::End) | None => return Ok(None),
            }));
        }
    }
}

impl ReadError {
    /// No arm for the rest: a new variant has to be decided here.
    fn into_format_error(self) -> FormatError {
        match self {
            Self::TokenLimit { .. }
            | Self::PrefixLimit { .. }
            | Self::ClassOperandLimit { .. }
            | Self::ClassExpressionLimit { .. }
            | Self::IndividualOperandLimit { .. }
            | Self::DataPropertyOperandLimit { .. }
            | Self::DataRangeLimit { .. }
            | Self::ObjectPropertyOperandLimit { .. }
            | Self::PropertyChainLimit { .. }
            | Self::KeyOperandLimit { .. }
            | Self::AnnotationLimit { .. }
            | Self::EventLimit { .. }
            | Self::CommentLimit { .. } => FormatError::limit(self),
            Self::Io(error) => FormatError::read_failed(error),
            Self::Syntax(_)
            | Self::Unsupported(_)
            | Self::PrefixDeclaration
            | Self::StandardPrefixNamespace { .. }
            | Self::UnknownPrefix(_)
            | Self::Stopped => FormatError::decode(self),
        }
    }
}
