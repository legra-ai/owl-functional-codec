use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, DataRange, OntologyId};
use std::num::NonZeroUsize;
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn axioms() -> [Axiom; 4] {
    [
        Axiom::data_property_domain(iri("urn:p"), ClassExpression::named(iri("urn:C"))),
        Axiom::data_property_range(
            iri("urn:p"),
            DataRange::Datatype(iri("http://www.w3.org/2001/XMLSchema#string")),
        ),
        Axiom::functional_data_property(iri("urn:p")),
        Axiom::sub_data_property_of(iri("urn:p"), iri("urn:q")),
    ]
}

use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
#[tokio::test]
async fn data_property_axioms_round_trip() {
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
    assert_eq!(output, b"Ontology(\nDataPropertyDomain(<urn:p> <urn:C>)\nDataPropertyRange(<urn:p> <http://www.w3.org/2001/XMLSchema#string>)\nFunctionalDataProperty(<urn:p>)\nSubDataPropertyOf(<urn:p> <urn:q>)\n)\n");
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
async fn data_property_axioms_enforce_arity() {
    for text in [
        "DataPropertyDomain(<urn:p>)",
        "FunctionalDataProperty(<urn:p> <urn:q>)",
        "SubDataPropertyOf(<urn:p>)",
        "DataPropertyRange(<urn:p> <urn:s> <urn:t>)",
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

#[tokio::test]
async fn distinguishes_unsupported_productions_from_arity_errors() {
    for (text, unsupported) in [
        ("DataPropertyRange(<urn:p> DataOneOf(\"x\"))", "DataOneOf"),
        (
            "DataPropertyDomain(<urn:p> ObjectHasSelf(<urn:p>))",
            "ObjectHasSelf",
        ),
        (
            "FunctionalDataProperty(Annotation(<urn:a> \"x\") <urn:p>)",
            "Annotation",
        ),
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
        assert!(
            matches!(reader.next_event().await, Err(ReadError::Unsupported(name)) if name == unsupported)
        );
    }
}
