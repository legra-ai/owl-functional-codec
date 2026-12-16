use iri_rfc3987::Iri;
use owl_functional_codec::{Event, FunctionalReader, FunctionalWriter, Limits, WriteLimits};
use owl_structural_model::{Axiom, Individual, OntologyId};
use std::num::NonZeroUsize;
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn axioms() -> [Axiom; 1] {
    [Axiom::NegativeDataPropertyAssertion {
        property: iri("urn:p"),
        source: Individual::Named(iri("urn:source")),
        value: owl_structural_model::OwlLiteral::string("héllo \"world\" \\ &\r"),
        annotations: owl_structural_model::AxiomAnnotations::empty(),
    }]
}

#[tokio::test]
async fn negative_data_assertion_round_trips_escaped_literal() {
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
async fn negative_assertion_literal_suffixes_survive_round_trip() {
    let input = br#"Ontology(NegativeDataPropertyAssertion(<urn:p> <urn:i> "0042"^^xsd:integer) NegativeDataPropertyAssertion(<urn:p> <urn:i> "bonjour"@fr-CA))"#;
    let mut reader = FunctionalReader::new(
        input.as_slice(),
        Limits {
            token_bytes: n(128),
            prefixes: 0,
        },
    );
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: n(256),
            prefixes: 0,
        },
    );
    while let Some(event) = reader.next_event().await.unwrap() {
        writer.write_event(&event).await.unwrap();
    }
    let output = String::from_utf8(writer.into_inner()).unwrap();
    assert!(output.contains(r#""0042"^^<http://www.w3.org/2001/XMLSchema#integer>"#));
    assert!(output.contains(r#""bonjour"@fr-CA"#));
}
