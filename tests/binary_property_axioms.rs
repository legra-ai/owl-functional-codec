use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
use owl_structural_model::{
    Axiom, AxiomAnnotations, ObjectPropertyChain, ObjectPropertyExpression, OntologyId,
    SubObjectPropertyExpression, UnorderedPair,
};

fn size(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn named(raw: &str) -> ObjectPropertyExpression {
    ObjectPropertyExpression::named(iri(raw))
}

fn inverse(raw: &str) -> ObjectPropertyExpression {
    ObjectPropertyExpression::inverse_of(iri(raw))
}

fn limits() -> Limits {
    Limits {
        token_bytes: size(128),
        prefixes: 1,
    }
}

fn binary_axioms() -> [Axiom; 3] {
    [
        Axiom::sub_object_property_of(
            SubObjectPropertyExpression::Property(inverse("urn:prop:sub")),
            named("urn:prop:super"),
        ),
        Axiom::InverseObjectProperties {
            properties: UnorderedPair::new(named("urn:prop:forward"), inverse("urn:prop:backward")),
            annotations: AxiomAnnotations::empty(),
        },
        Axiom::sub_object_property_of(
            SubObjectPropertyExpression::Chain(
                ObjectPropertyChain::try_new(vec![
                    named("urn:prop:z"),
                    inverse("urn:prop:a"),
                    named("urn:prop:z"),
                ])
                .unwrap(),
            ),
            named("urn:prop:end"),
        ),
    ]
}

#[tokio::test]
async fn reads_subproperty_and_inverse_axioms_in_source_order() {
    let source = b"Prefix(p:=<urn:prop:>) Ontology(
        SubObjectPropertyOf(ObjectInverseOf(p:sub) p:super)
        InverseObjectProperties(p:forward ObjectInverseOf(p:backward))
        SubObjectPropertyOf(ObjectPropertyChain(p:z ObjectInverseOf(p:a) p:z) p:end)
    )";
    let mut reader =
        FunctionalReader::new(source.as_slice(), limits()).with_property_chain_limit(size(3));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Prefix { .. })
    ));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    for axiom in binary_axioms() {
        assert_eq!(
            reader.next_event().await.unwrap(),
            Some(Event::Axiom(Box::new(axiom)))
        );
    }
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}

#[tokio::test]
async fn writes_binary_property_axioms_and_ordered_chains() {
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(256),
            prefixes: 0,
        },
    );
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for axiom in binary_axioms() {
        writer
            .write_event(&Event::Axiom(Box::new(axiom)))
            .await
            .unwrap();
    }
    writer.write_event(&Event::End).await.unwrap();
    let output = writer.into_inner();
    assert_eq!(
        output,
        b"Ontology(\nSubObjectPropertyOf(ObjectInverseOf(<urn:prop:sub>) <urn:prop:super>)\nInverseObjectProperties(<urn:prop:forward> ObjectInverseOf(<urn:prop:backward>))\nSubObjectPropertyOf(ObjectPropertyChain(<urn:prop:z> ObjectInverseOf(<urn:prop:a>) <urn:prop:z>) <urn:prop:end>)\n)\n"
    );
    let mut reader = FunctionalReader::new(output.as_slice(), limits());
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    for axiom in binary_axioms() {
        assert_eq!(
            reader.next_event().await.unwrap(),
            Some(Event::Axiom(Box::new(axiom)))
        );
    }
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}

#[tokio::test]
async fn refuses_invalid_arity_before_delivery() {
    for axiom in [
        "SubObjectPropertyOf(<urn:x>)",
        "InverseObjectProperties(<urn:x> <urn:y> <urn:z>)",
        "InverseObjectProperties(ObjectInverseOf() <urn:y>)",
        "SubObjectPropertyOf(ObjectPropertyChain(<urn:a>) <urn:c>)",
        "SubObjectPropertyOf(<urn:a> ObjectPropertyChain(<urn:b> <urn:c>))",
    ] {
        let text = format!("Ontology({axiom})");
        let mut reader = FunctionalReader::new(text.as_bytes(), limits());
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        let result = reader.next_event().await;
        assert!(
            matches!(result, Err(ReadError::Syntax(_))),
            "{axiom}: {result:?}"
        );
        assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn chain_limit_refuses_excess_while_source_stays_open() {
    use std::task::Poll;
    use tokio::io::{AsyncWriteExt, duplex};

    let (mut input, source) = duplex(128);
    input
        .write_all(
            b"Ontology(SubObjectPropertyOf(ObjectPropertyChain(<urn:a> <urn:b> ObjectInverseOf(",
        )
        .await
        .unwrap();
    let mut reader = FunctionalReader::new(source, limits()).with_property_chain_limit(size(2));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    let mut event = std::pin::pin!(reader.next_event());
    std::future::poll_fn(|cx| {
        assert!(matches!(
            event.as_mut().poll(cx),
            Poll::Ready(Err(ReadError::PropertyChainLimit { limit: 2 }))
        ));
        Poll::Ready(())
    })
    .await;
}
