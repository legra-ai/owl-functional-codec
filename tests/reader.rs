use std::{num::NonZeroUsize, task::Poll};

use iri_rfc3987::Iri;
use owl_functional_codec::{Event, FunctionalReader, Limits, ReadError};
use owl_structural_model::{Axiom, ClassExpression, Entity, OntologyId};
use tokio::io::{AsyncWriteExt, duplex};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn limits(bytes: usize, prefixes: usize) -> Limits {
    Limits {
        token_bytes: NonZeroUsize::new(bytes).unwrap(),
        prefixes,
    }
}

#[tokio::test]
async fn emits_shared_header_import_and_axioms_in_order() {
    let doc = b"# leading comment\r\nPrefix(:=<urn:test:>) Ontology(:onto :v
        Import(<urn:external#ontology>)
        Declaration(Class(:Person)) SubClassOf(:Person owl:Thing)) # last";
    let mut reader = FunctionalReader::new(doc.as_slice(), limits(128, 1));
    assert_eq!(
        reader.next_event().await.unwrap(),
        Some(Event::Prefix {
            name: String::new(),
            namespace: iri("urn:test:")
        })
    );
    assert_eq!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(OntologyId::versioned(
            iri("urn:test:onto"),
            iri("urn:test:v")
        )))
    );
    assert_eq!(
        reader.next_event().await.unwrap(),
        Some(Event::Import(iri("urn:external#ontology")))
    );
    assert_eq!(
        reader.next_event().await.unwrap(),
        Some(Event::Axiom(Box::new(Axiom::declaration(Entity::class(
            iri("urn:test:Person")
        )))))
    );
    assert_eq!(
        reader.next_event().await.unwrap(),
        Some(Event::Axiom(Box::new(Axiom::sub_class_of(
            ClassExpression::named(iri("urn:test:Person")),
            ClassExpression::named(iri("http://www.w3.org/2002/07/owl#Thing"))
        ))))
    );
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
    assert_eq!(reader.next_event().await.unwrap(), None);
}

#[tokio::test]
async fn bounds_tokens_while_the_input_is_still_open() {
    let (mut sender, source) = duplex(64);
    sender
        .write_all(b"Ontology(<urn:abcdefghijklmnop")
        .await
        .unwrap();
    let mut reader = FunctionalReader::new(source, limits(12, 1));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::TokenLimit { limit: 12 })
    ));
    assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
}

#[tokio::test]
async fn checks_prefix_definitions_and_bounds_retained_prefix_state() {
    for input in [
        "Prefix(owl:=<urn:x>) Ontology()",
        "Prefix(:=<urn:a:>) Prefix(:=<urn:b:>) Ontology()",
    ] {
        let mut reader = FunctionalReader::new(input.as_bytes(), limits(128, 4));
        loop {
            match reader.next_event().await {
                Ok(Some(Event::Prefix { .. })) => {}
                Err(ReadError::PrefixDeclaration) => break,
                result => panic!("unexpected event: {result:?}"),
            }
        }
    }
    let mut reader = FunctionalReader::new(
        b"Prefix(:=<urn:a:>) Prefix(p:=<urn:b:>) Ontology()".as_slice(),
        limits(128, 1),
    );
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(Event::Prefix { .. }))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::PrefixLimit { limit: 1 })
    ));
}

#[tokio::test]
async fn refuses_unimplemented_axioms_late_imports_and_trailing_content() {
    let mut reader = FunctionalReader::new(
        b"Ontology(AnnotationAssertion(rdfs:label <urn:p> \"name\"))".as_slice(),
        limits(128, 1),
    );
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(Event::Ontology(_)))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::Unsupported(_))
    ));
    let mut reader = FunctionalReader::new(
        b"Ontology(Declaration(Class(owl:Thing)) Import(<urn:x>))".as_slice(),
        limits(128, 1),
    );
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(Event::Ontology(_)))
    ));
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(Event::Axiom(_)))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::Syntax(_))
    ));
    let mut reader = FunctionalReader::new(b"Ontology() trailing".as_slice(), limits(128, 1));
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(Event::Ontology(_)))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::Syntax(_))
    ));
}

#[tokio::test]
async fn cancelling_pending_event_stops_the_reader() {
    let (mut sender, source) = duplex(64);
    sender.write_all(b"Ontology( <urn:").await.unwrap();
    let mut reader = FunctionalReader::new(source, limits(128, 1));
    {
        let mut event = std::pin::pin!(reader.next_event());
        std::future::poll_fn(|cx| {
            assert!(event.as_mut().poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
    }
    assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
}

#[tokio::test]
async fn paused_event_consumer_stops_at_fixed_read_ahead() {
    let capacity = 16_384;
    let (mut sender, source) = duplex(capacity);
    let input = format!("Ontology({}", "Declaration(Class(<urn:C>)) ".repeat(700));
    sender
        .write_all(&input.as_bytes()[..capacity])
        .await
        .unwrap();
    let mut reader = FunctionalReader::new(source, limits(128, 0));
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(Event::Ontology(_)))
    ));
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(Event::Axiom(_)))
    ));

    let count = {
        let mut write = std::pin::pin!(sender.write(input.as_bytes()));
        std::future::poll_fn(|cx| {
            let Poll::Ready(result) = write.as_mut().poll(cx) else {
                panic!("the first pull should have consumed bytes");
            };
            Poll::Ready(result.unwrap())
        })
        .await
    };
    assert_eq!(count, FunctionalReader::<&[u8]>::READ_AHEAD_BYTES);

    let mut blocked = std::pin::pin!(sender.write(b" "));
    std::future::poll_fn(|cx| {
        assert!(blocked.as_mut().poll(cx).is_pending());
        Poll::Ready(())
    })
    .await;
}

#[tokio::test]
async fn functional_names_use_the_older_sparql_local_grammar() {
    for local in [
        "two:parts",
        "percent%20escape",
        "trailing.",
        "empty\\.escape",
        "",
    ] {
        let input = format!("Prefix(:=<urn:x:>) Ontology(Declaration(Class(:{local})))");
        let mut reader = FunctionalReader::new(input.as_bytes(), limits(128, 1));
        assert!(matches!(
            reader.next_event().await,
            Ok(Some(Event::Prefix { .. }))
        ));
        assert!(matches!(
            reader.next_event().await,
            Ok(Some(Event::Ontology(_)))
        ));
        assert!(matches!(
            reader.next_event().await,
            Err(ReadError::Syntax(_))
        ));
    }
}
