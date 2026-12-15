use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
use owl_structural_model::{Axiom, ClassExpression, OntologyId};

fn size(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn class(raw: &str) -> ClassExpression {
    ClassExpression::named(iri(raw))
}

fn limits() -> Limits {
    Limits {
        token_bytes: size(128),
        prefixes: 1,
    }
}

#[tokio::test]
async fn reads_all_named_class_axiom_lists() {
    let input = b"Prefix(:=<urn:class:>) Ontology(
        EquivalentClasses(:b :a :b)
        DisjointClasses(:a :b :c)
        DisjointUnion(:head :b :a)
    )";
    let mut reader = FunctionalReader::new(input.as_slice(), limits());
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Prefix { .. })
    ));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    let Some(Event::Axiom(equivalent)) = reader.next_event().await.unwrap() else {
        panic!("expected EquivalentClasses");
    };
    let Axiom::EquivalentClasses { classes, .. } = equivalent.as_ref() else {
        panic!("expected EquivalentClasses");
    };
    assert_eq!(
        classes.as_slice(),
        &[
            class("urn:class:b"),
            class("urn:class:a"),
            class("urn:class:b")
        ]
    );
    assert_eq!(
        reader.next_event().await.unwrap(),
        Some(Event::Axiom(Box::new(
            Axiom::disjoint_classes(vec![
                class("urn:class:a"),
                class("urn:class:b"),
                class("urn:class:c")
            ])
            .unwrap()
        )))
    );
    assert_eq!(
        reader.next_event().await.unwrap(),
        Some(Event::Axiom(Box::new(
            Axiom::disjoint_union(
                iri("urn:class:head"),
                vec![class("urn:class:b"), class("urn:class:a")]
            )
            .unwrap()
        )))
    );
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
    assert_eq!(reader.next_event().await.unwrap(), None);
}

#[tokio::test]
async fn rejects_short_or_unclosed_class_axiom_lists() {
    for axiom in [
        "EquivalentClasses(<urn:a>)",
        "DisjointClasses()",
        "DisjointUnion(<urn:head> <urn:a>)",
        "DisjointUnion(<urn:head> <urn:a> <urn:b>",
    ] {
        let document = format!("Ontology({axiom}");
        let mut reader = FunctionalReader::new(document.as_bytes(), limits());
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        assert!(
            matches!(reader.next_event().await, Err(ReadError::Syntax(_))),
            "{axiom}"
        );
        assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn writes_named_class_lists_without_deduplicating_occurrences() {
    let events = [
        Event::Ontology(OntologyId::anonymous()),
        Event::Axiom(Box::new(
            Axiom::equivalent_classes(vec![class("urn:b"), class("urn:a"), class("urn:b")])
                .unwrap(),
        )),
        Event::Axiom(Box::new(
            Axiom::disjoint_classes(vec![class("urn:x"), class("urn:y")]).unwrap(),
        )),
        Event::Axiom(Box::new(
            Axiom::disjoint_union(iri("urn:head"), vec![class("urn:y"), class("urn:x")]).unwrap(),
        )),
        Event::End,
    ];
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(128),
            prefixes: 0,
        },
    );
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    let output = writer.into_inner();
    assert_eq!(output, b"Ontology(\nEquivalentClasses(<urn:b> <urn:a> <urn:b>)\nDisjointClasses(<urn:x> <urn:y>)\nDisjointUnion(<urn:head> <urn:y> <urn:x>)\n)\n");
    let mut reader = FunctionalReader::new(output.as_slice(), limits());
    for event in events {
        assert_eq!(reader.next_event().await.unwrap(), Some(event));
    }
}

#[tokio::test]
async fn class_operand_limit_stops_an_unclosed_source() {
    use std::task::Poll;
    use tokio::io::{AsyncWriteExt, duplex};

    let (mut input, source) = duplex(128);
    input
        .write_all(b"Ontology(DisjointUnion(<urn:head> <urn:a> <urn:b> <urn:c>")
        .await
        .unwrap();
    let mut reader = FunctionalReader::new(source, limits()).with_class_operand_limit(size(2));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    {
        let mut event = std::pin::pin!(reader.next_event());
        std::future::poll_fn(|cx| {
            assert!(matches!(
                event.as_mut().poll(cx),
                Poll::Ready(Err(ReadError::ClassOperandLimit { limit: 2 }))
            ));
            Poll::Ready(())
        })
        .await;
    }
    assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));

    let document = b"Ontology(DisjointUnion(<urn:head> <urn:a> <urn:b>))";
    let mut reader =
        FunctionalReader::new(document.as_slice(), limits()).with_class_operand_limit(size(2));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Axiom(_))
    ));
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}
