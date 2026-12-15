use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteError, WriteLimits,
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

fn binary_axioms() -> [Axiom; 2] {
    [
        Axiom::sub_object_property_of(
            SubObjectPropertyExpression::Property(inverse("urn:prop:sub")),
            named("urn:prop:super"),
        ),
        Axiom::InverseObjectProperties {
            properties: UnorderedPair::new(named("urn:prop:forward"), inverse("urn:prop:backward")),
            annotations: AxiomAnnotations::empty(),
        },
    ]
}

#[tokio::test]
async fn reads_subproperty_and_inverse_axioms_in_source_order() {
    let source = b"Prefix(p:=<urn:prop:>) Ontology(
        SubObjectPropertyOf(ObjectInverseOf(p:sub) p:super)
        InverseObjectProperties(p:forward ObjectInverseOf(p:backward))
    )";
    let mut reader = FunctionalReader::new(source.as_slice(), limits());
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
async fn writes_binary_property_axioms_and_keeps_chains_atomic() {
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
    let chain = Axiom::sub_object_property_of(
        SubObjectPropertyExpression::Chain(
            ObjectPropertyChain::try_new(vec![named("urn:part:a"), named("urn:part:b")]).unwrap(),
        ),
        named("urn:super"),
    );
    assert!(matches!(
        writer.write_event(&Event::Axiom(Box::new(chain))).await,
        Err(WriteError::Unsupported("object property chain"))
    ));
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
        b"Ontology(\nSubObjectPropertyOf(ObjectInverseOf(<urn:prop:sub>) <urn:prop:super>)\nInverseObjectProperties(<urn:prop:forward> ObjectInverseOf(<urn:prop:backward>))\n)\n"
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
async fn refuses_invalid_arity_and_unimplemented_chain_before_delivery() {
    for (axiom, chain) in [
        ("SubObjectPropertyOf(<urn:x>)", false),
        ("InverseObjectProperties(<urn:x> <urn:y> <urn:z>)", false),
        ("InverseObjectProperties(ObjectInverseOf() <urn:y>)", false),
        (
            "SubObjectPropertyOf(ObjectPropertyChain(<urn:a> <urn:b>) <urn:c>)",
            true,
        ),
    ] {
        let text = format!("Ontology({axiom})");
        let mut reader = FunctionalReader::new(text.as_bytes(), limits());
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        let result = reader.next_event().await;
        assert!(
            if chain {
                matches!(result, Err(ReadError::Unsupported(_)))
            } else {
                matches!(result, Err(ReadError::Syntax(_)))
            },
            "{axiom}: {result:?}"
        );
        assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
    }
}
