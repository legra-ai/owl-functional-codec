use std::{
    io,
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, WriteError, WriteLimits,
};
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, ClassExpression, Entity, EntityKind,
    OntologyId,
};
use tokio::io::{AsyncReadExt, AsyncWrite, duplex};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn limits(event_bytes: usize, prefixes: usize) -> WriteLimits {
    WriteLimits {
        event_bytes: NonZeroUsize::new(event_bytes).unwrap(),
        prefixes,
    }
}

fn prefix(name: &str, namespace: &str) -> Event {
    Event::Prefix {
        name: name.to_owned(),
        namespace: iri(namespace),
    }
}

#[tokio::test]
async fn writes_the_reader_subset_as_round_trippable_events() {
    let mut events = vec![
        prefix("", "urn:vocab:"),
        Event::Ontology(OntologyId::versioned(iri("urn:ontology"), iri("urn:v2"))),
        Event::Import(iri("urn:imports#doc")),
    ];
    for (kind, name) in [
        (EntityKind::Class, "urn:vocab:Class"),
        (EntityKind::Datatype, "urn:vocab:datatype"),
        (EntityKind::ObjectProperty, "urn:vocab:object"),
        (EntityKind::DataProperty, "urn:vocab:data"),
        (EntityKind::AnnotationProperty, "urn:vocab:annotation"),
        (EntityKind::NamedIndividual, "urn:vocab:individual"),
    ] {
        events.push(Event::Axiom(Box::new(Axiom::declaration(Entity::new(
            kind,
            iri(name),
        )))));
    }
    events.push(Event::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri("urn:vocab:Class")),
        ClassExpression::named(iri("urn:vocab:Super")),
    ))));
    events.push(Event::End);
    let mut writer = FunctionalWriter::new(Vec::new(), limits(256, 1));
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    let output = writer.into_inner();
    assert!(output.starts_with(b"Prefix(:=<urn:vocab:>)\nOntology(<urn:ontology> <urn:v2>\n"));
    assert!(output.ends_with(b"SubClassOf(<urn:vocab:Class> <urn:vocab:Super>)\n)\n"));
    let mut reader = FunctionalReader::new(
        output.as_slice(),
        Limits {
            token_bytes: NonZeroUsize::new(128).unwrap(),
            prefixes: 1,
        },
    );
    for event in events {
        assert_eq!(reader.next_event().await.unwrap(), Some(event));
    }
    assert_eq!(reader.next_event().await.unwrap(), None);
}

#[tokio::test]
async fn invalid_sequences_and_prefixes_emit_no_bytes_or_state() {
    let mut writer = FunctionalWriter::new(Vec::new(), limits(48, 1));
    assert!(matches!(
        writer.write_event(&Event::End).await,
        Err(WriteError::Order)
    ));
    let long = format!("urn:{}", "x".repeat(64));
    assert!(matches!(
        writer.write_event(&prefix("demo", &long)).await,
        Err(WriteError::EventLimit { limit: 48 })
    ));
    for name in ["owl", "bad.", "bad:"] {
        assert!(matches!(
            writer.write_event(&prefix(name, "urn:x")).await,
            Err(WriteError::PrefixDeclaration)
        ));
    }
    writer.write_event(&prefix("demo", "urn:x")).await.unwrap();
    assert!(matches!(
        writer.write_event(&prefix("demo", "urn:y")).await,
        Err(WriteError::PrefixDeclaration)
    ));
    assert!(matches!(
        writer.write_event(&prefix("more", "urn:y")).await,
        Err(WriteError::PrefixLimit { limit: 1 })
    ));
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    let axiom = Axiom::declaration(Entity::class(iri("urn:C")));
    writer
        .write_event(&Event::Axiom(Box::new(axiom)))
        .await
        .unwrap();
    assert!(matches!(
        writer.write_event(&Event::Import(iri("urn:late"))).await,
        Err(WriteError::Order)
    ));
    writer.write_event(&Event::End).await.unwrap();
    assert!(matches!(
        writer.write_event(&Event::End).await,
        Err(WriteError::Order)
    ));
    assert_eq!(
        writer.into_inner(),
        b"Prefix(demo:=<urn:x>)\nOntology(\nDeclaration(Class(<urn:C>))\n)\n"
    );
}

#[tokio::test]
async fn unsupported_axioms_are_refused_before_emitting_a_prefix() {
    let mut writer = FunctionalWriter::new(Vec::new(), limits(256, 0));
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    let annotated = Axiom::annotation_assertion(
        iri("urn:label"),
        owl_structural_model::AnnotationSubject::Iri(iri("urn:C")),
        AnnotationValue::Iri(iri("urn:value")),
    )
    .with_annotations(AxiomAnnotations::new(vec![Annotation::new(
        iri("urn:annotation"),
        AnnotationValue::Iri(iri("urn:value")),
    )]));
    let complex = Axiom::sub_class_of(
        ClassExpression::named(iri("urn:C")),
        ClassExpression::object_one_of(vec![owl_structural_model::Individual::Anonymous(
            owl_structural_model::BlankNodeId::try_new(
                iri("urn:scope"),
                "invalid:label".to_owned(),
            )
            .unwrap(),
        )])
        .unwrap(),
    );
    for axiom in [annotated, complex] {
        assert!(matches!(
            writer.write_event(&Event::Axiom(Box::new(axiom))).await,
            Err(WriteError::Unsupported(_))
        ));
    }
    writer
        .write_event(&Event::Import(iri("urn:allowed")))
        .await
        .unwrap();
    writer.write_event(&Event::End).await.unwrap();
    assert_eq!(
        writer.into_inner(),
        b"Ontology(\nImport(<urn:allowed>)\n)\n"
    );
}

#[tokio::test]
async fn delivery_backpressures_and_cancelled_write_is_terminal() {
    let (sink, mut reader) = duplex(4);
    let mut writer = FunctionalWriter::new(sink, limits(64, 0));
    let event = Event::Ontology(OntologyId::named(iri("urn:ontology")));
    {
        let mut write = std::pin::pin!(writer.write_event(&event));
        std::future::poll_fn(|cx| {
            assert!(write.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
        let mut prefix = [0; 4];
        reader.read_exact(&mut prefix).await.unwrap();
        assert_eq!(&prefix, b"Onto");
    }
    assert!(matches!(
        writer.write_event(&event).await,
        Err(WriteError::Stopped)
    ));
    assert!(matches!(
        writer.write_event(&Event::End).await,
        Err(WriteError::Stopped)
    ));
}

#[tokio::test]
async fn sink_errors_stop_the_writer() {
    let (sink, reader) = duplex(8);
    drop(reader);
    let mut writer = FunctionalWriter::new(sink, limits(64, 0));
    let event = Event::Ontology(OntologyId::anonymous());
    assert!(matches!(
        writer.write_event(&event).await,
        Err(WriteError::Io(_))
    ));
    assert!(matches!(
        writer.write_event(&event).await,
        Err(WriteError::Stopped)
    ));
}

#[tokio::test]
async fn end_requires_a_successful_flush() {
    #[derive(Default)]
    struct FlushFails(Vec<u8>);

    impl AsyncWrite for FlushFails {
        fn poll_write(
            mut self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            bytes: &[u8],
        ) -> Poll<io::Result<usize>> {
            self.0.extend_from_slice(bytes);
            Poll::Ready(Ok(bytes.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Err(io::Error::other("flush failed")))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    let mut writer = FunctionalWriter::new(FlushFails::default(), limits(64, 0));
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    assert!(matches!(
        writer.write_event(&Event::End).await,
        Err(WriteError::Io(_))
    ));
    assert!(matches!(
        writer.write_event(&Event::End).await,
        Err(WriteError::Stopped)
    ));
    assert_eq!(writer.into_inner().0, b"Ontology(\n)\n");
}
