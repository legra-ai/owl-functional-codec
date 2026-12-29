//! The codec as a format for a program that takes any.
#![cfg(feature = "format")]

mod unreliable;

use std::{future::poll_fn, num::NonZeroU64, pin::Pin, sync::Arc};

use futures_core::Stream;
use iri_rfc3987::Iri;
use owl_functional_codec::{FunctionalFormat, ReadError};
use owl_structural_model::{
    AxiomKind, DocumentItem, DocumentLocation, DocumentSyntax, Entity, EntityKind, FormatError,
    FormatErrorKind, FormatInput, NoDeclarations, OntologyFormat, OntologyId, OpenedDocument,
    Passes,
};
use unreliable::Unreliable;

const SYNTAX: DocumentSyntax = DocumentSyntax::Functional;

const SHOP: &str = r#"Prefix(:=<https://example.com/>)
Ontology(<https://example.com/shop> <https://example.com/shop/1>
Import(<https://example.com/sales>)
Annotation(:note "Shop")
Declaration(Class(:Customer))
SubClassOf(:Customer ObjectSomeValuesFrom(:places :Order))
ClassAssertion(:Customer _:one)
)
"#;

fn iri(value: &str) -> Iri<String> {
    Iri::parse(value).expect("an IRI").into()
}

fn shop() -> DocumentLocation {
    DocumentLocation::new(iri("file:///shop"))
}

fn input<'a>(text: &str, location: &'a DocumentLocation) -> FormatInput<'a, Arc<[u8]>> {
    FormatInput::new(text.as_bytes().into(), location, SYNTAX)
}

async fn items<S>(document: OpenedDocument<S>) -> Vec<Result<DocumentItem, FormatError>>
where
    S: Stream<Item = Result<DocumentItem, FormatError>> + Unpin,
{
    let (_, mut stream, passed_over) = document.split();
    assert!(passed_over.is_nothing());
    let mut items = Vec::new();
    while let Some(item) = poll_fn(|context| Pin::new(&mut stream).poll_next(context)).await {
        items.push(item);
    }
    items
}

#[tokio::test]
async fn a_document_opens_with_its_header_and_its_items() {
    let location = shop();
    assert!(FunctionalFormat.reads(SYNTAX));
    assert!(!FunctionalFormat.reads(DocumentSyntax::Manchester));
    assert_eq!(FunctionalFormat.passes(SYNTAX), Passes::One);
    let opened = FunctionalFormat
        .open(input(SHOP, &location), NoDeclarations)
        .await
        .unwrap();
    let id = OntologyId::try_new(
        Some(iri("https://example.com/shop")),
        Some(iri("https://example.com/shop/1")),
    );
    assert_eq!(opened.header().id(), &id.unwrap());
    let imports: Vec<_> = opened
        .header()
        .imports()
        .map(|it| it.iri().as_str())
        .collect();
    assert_eq!(imports, ["https://example.com/sales"]);

    let items = items(opened).await;
    assert!(matches!(items[0], Ok(DocumentItem::OntologyAnnotation(_))));
    let kinds: Vec<_> = items[1..]
        .iter()
        .map(|item| match item {
            Ok(DocumentItem::Axiom(axiom)) => axiom.kind(),
            other => panic!("unexpected: {other:?}"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            AxiomKind::Declaration,
            AxiomKind::SubClassOf,
            AxiomKind::ClassAssertion
        ]
    );
}

#[tokio::test]
async fn the_summary_the_name_and_the_kinds_agree() {
    let location = shop();
    let summary = FunctionalFormat
        .summarize(input(SHOP, &location))
        .await
        .unwrap();
    let customer = Entity::new(EntityKind::Class, iri("https://example.com/Customer"));
    assert!(
        summary
            .declarations()
            .kinds_of(customer.iri())
            .contains(EntityKind::Class)
    );
    let name = FunctionalFormat.name(input(SHOP, &location)).await.unwrap();
    assert_eq!(name.as_ref(), Some(summary.header().id()));
    let kinds = FunctionalFormat
        .declared_kinds(input(SHOP, &location), customer.iri())
        .await
        .unwrap();
    assert!(kinds.contains(EntityKind::Class));
}

#[tokio::test]
async fn an_error_has_its_line_and_the_error_of_the_codec() {
    let location = shop();
    let broken = SHOP.replace("ClassAssertion", "ClassAssert");
    let opened = FunctionalFormat
        .open(input(&broken, &location), NoDeclarations)
        .await
        .unwrap();
    let items = items(opened).await;
    let error = items.last().unwrap().as_ref().unwrap_err();
    assert_eq!(error.kind(), FormatErrorKind::Decode);
    assert_eq!(error.position().map(|at| at.line()), NonZeroU64::new(7));
    assert!(error.cause().unwrap().is::<ReadError>());
}

/// A valid document that is larger than the reader takes is not a broken one.
#[tokio::test]
async fn a_name_beyond_the_limit_is_an_error_of_that_kind() {
    let location = shop();
    let long = SHOP.replace("/sales", &"/sales".repeat(200_000));
    let error = FunctionalFormat
        .open(input(&long, &location), NoDeclarations)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), FormatErrorKind::Limit);
    assert_eq!(error.position().map(|at| at.line()), NonZeroU64::new(3));
}

/// A document can be read on another task than the one that opened it.
#[tokio::test]
async fn a_document_can_be_read_on_another_task() {
    let task = tokio::spawn(async {
        let location = shop();
        let opened = FunctionalFormat
            .open(input(SHOP, &location), NoDeclarations)
            .await
            .unwrap();
        items(opened).await.len()
    });
    assert_eq!(task.await.unwrap(), 4);
}

/// A connection that breaks after the header is not the fault of the document.
#[tokio::test]
async fn a_source_that_fails_halfway_is_not_a_broken_document() {
    let location = shop();
    let end = SHOP.find("ClassAssertion").unwrap();
    let source = Unreliable {
        text: SHOP[..end].to_owned(),
        whole: 0,
    };
    let opened = FunctionalFormat
        .open(FormatInput::new(source, &location, SYNTAX), NoDeclarations)
        .await
        .unwrap();
    let items = items(opened).await;
    let error = items.last().unwrap().as_ref().unwrap_err();
    assert_eq!(error.kind(), FormatErrorKind::Source, "{error}");
}
