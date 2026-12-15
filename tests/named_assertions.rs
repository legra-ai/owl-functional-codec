use iri_rfc3987::Iri;
use owl_structural_model::{
    Axiom, ClassExpression, Individual, ObjectPropertyExpression, OntologyId,
};
use std::num::NonZeroUsize;
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn axioms() -> [Axiom; 3] {
    [
        Axiom::class_assertion(
            ClassExpression::named(iri("urn:class")),
            Individual::Named(iri("urn:source")),
        ),
        Axiom::object_property_assertion(
            ObjectPropertyExpression::named(iri("urn:p")),
            Individual::Named(iri("urn:source")),
            Individual::Named(iri("urn:target")),
        ),
        Axiom::object_property_assertion(
            ObjectPropertyExpression::inverse_of(iri("urn:p")),
            Individual::Named(iri("urn:source")),
            Individual::Named(iri("urn:target")),
        ),
    ]
}

use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
#[tokio::test]
async fn named_assertions_round_trip_with_ordered_individuals() {
    let events = axioms().map(|a| Event::Axiom(Box::new(a)));
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: n(256),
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
    assert_eq!(output, b"Ontology(\nClassAssertion(<urn:class> <urn:source>)\nObjectPropertyAssertion(<urn:p> <urn:source> <urn:target>)\nObjectPropertyAssertion(ObjectInverseOf(<urn:p>) <urn:source> <urn:target>)\n)\n");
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
async fn assertion_rejects_missing_extra_or_anonymous_operands_before_delivery() {
    for (axiom, anonymous) in [
        ("ClassAssertion(<urn:class>)", false),
        (
            "ObjectPropertyAssertion(<urn:p> <urn:source> <urn:target> <urn:extra>)",
            false,
        ),
        (
            "ObjectPropertyAssertion(<urn:p> <urn:source> _:target)",
            true,
        ),
    ] {
        let input = format!("Ontology({axiom})");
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
        let result = reader.next_event().await;
        assert!(
            if anonymous {
                matches!(result, Err(ReadError::Unsupported(_)))
            } else {
                matches!(result, Err(ReadError::Syntax(_)))
            },
            "{axiom}: {result:?}"
        );
    }
}
