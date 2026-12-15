use iri_rfc3987::Iri;
use owl_structural_model::{
    Axiom, AxiomAnnotations, ClassExpression, ObjectPropertyExpression, OntologyId,
};
use std::num::NonZeroUsize;
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn axioms() -> [Axiom; 2] {
    [
        Axiom::ObjectPropertyDomain {
            property: ObjectPropertyExpression::inverse_of(iri("urn:p")),
            domain: ClassExpression::named(iri("urn:d")),
            annotations: AxiomAnnotations::empty(),
        },
        Axiom::ObjectPropertyRange {
            property: ObjectPropertyExpression::named(iri("urn:q")),
            range: ClassExpression::named(iri("urn:r")),
            annotations: AxiomAnnotations::empty(),
        },
    ]
}

use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
#[tokio::test]
async fn domain_and_range_round_trip() {
    let events = axioms().map(|axiom| Event::Axiom(Box::new(axiom)));
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: n(128),
            prefixes: 0,
        },
    );
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    writer.write_event(&Event::End).await.unwrap();
    let output = writer.into_inner();
    assert_eq!(output,b"Ontology(\nObjectPropertyDomain(ObjectInverseOf(<urn:p>) <urn:d>)\nObjectPropertyRange(<urn:q> <urn:r>)\n)\n");
    let mut reader = FunctionalReader::new(
        output.as_slice(),
        Limits {
            token_bytes: n(128),
            prefixes: 0,
        },
    );
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    for event in events {
        assert_eq!(reader.next_event().await.unwrap(), Some(event));
    }
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}
#[tokio::test]
async fn domain_and_range_require_one_property_and_one_class() {
    for text in [
        "ObjectPropertyDomain(<urn:p>)",
        "ObjectPropertyRange(<urn:p> <urn:c> <urn:d>)",
    ] {
        let input = format!("Ontology({text})");
        let mut reader = FunctionalReader::new(
            input.as_bytes(),
            Limits {
                token_bytes: n(128),
                prefixes: 0,
            },
        );
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        assert!(matches!(
            reader.next_event().await,
            Err(ReadError::Syntax(_))
        ));
    }
}
