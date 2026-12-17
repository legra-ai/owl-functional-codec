use std::num::NonZeroUsize;

use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteError, WriteLimits,
};

fn limits() -> Limits {
    Limits {
        token_bytes: NonZeroUsize::new(512).unwrap(),
        prefixes: 8,
    }
}

#[tokio::test]
async fn owl2_structural_spec_example_round_trips() {
    // OWL 2 Structural Specification (Second Edition), §3.7.
    let source = br#"Prefix(:=<http://www.example.com/ontology1#>)
Ontology( <http://www.example.com/ontology1>
    Import( <http://www.example.com/ontology2> )
    Annotation( rdfs:label "An example" )
    SubClassOf( :Child owl:Thing )
)"#;
    let mut reader = FunctionalReader::new(source.as_slice(), limits());
    let mut output = Vec::new();
    let mut writer = FunctionalWriter::new(
        &mut output,
        WriteLimits {
            event_bytes: NonZeroUsize::new(1024).unwrap(),
            prefixes: 8,
        },
    );
    let mut events = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        writer.write_event(&event).await.unwrap();
        events.push(event);
    }
    assert_eq!(events.len(), 6);
    assert!(matches!(events[2], Event::Import(_)));
    assert!(matches!(events[3], Event::OntologyAnnotation(ref value)
    if value.property().as_str() == "http://www.w3.org/2000/01/rdf-schema#label"
    && value.value() == &owl_structural_model::AnnotationValue::Literal(
        owl_structural_model::OwlLiteral::string("An example"),
    )));
    assert!(matches!(events[4], Event::Axiom(_)));
    assert_eq!(events[5], Event::End);
    let mut replay = FunctionalReader::new(output.as_slice(), limits());
    for event in events {
        assert_eq!(replay.next_event().await.unwrap(), Some(event));
    }
    assert_eq!(replay.next_event().await.unwrap(), None);
}

#[tokio::test]
async fn import_after_annotation_and_annotation_after_axiom_are_refused() {
    let annotation = "Annotation(rdfs:label \"one\")";
    let axiom = "Declaration(Class(owl:Thing))";
    for (first, late) in [(annotation, "Import(<urn:late>)"), (axiom, annotation)] {
        let source = format!("Ontology({first} {late})");
        let mut reader = FunctionalReader::new(source.as_bytes(), limits());
        let header = reader.next_event().await.unwrap().unwrap();
        let first = reader.next_event().await.unwrap().unwrap();
        assert!(matches!(
            reader.next_event().await,
            Err(ReadError::Syntax(_))
        ));
        let isolated = format!("Ontology({late})");
        let mut reader = FunctionalReader::new(isolated.as_bytes(), limits());
        reader.next_event().await.unwrap();
        let late = reader.next_event().await.unwrap().unwrap();
        let mut output = Vec::new();
        let mut writer = FunctionalWriter::new(
            &mut output,
            WriteLimits {
                event_bytes: NonZeroUsize::new(1024).unwrap(),
                prefixes: 8,
            },
        );
        writer.write_event(&header).await.unwrap();
        writer.write_event(&first).await.unwrap();
        assert!(matches!(
            writer.write_event(&late).await,
            Err(WriteError::Order)
        ));
        writer.write_event(&Event::End).await.unwrap();
    }
}

#[tokio::test]
async fn pinned_primer_header_accepts_redeclaring_standard_prefix() {
    // OWL 2 Primer (Second Edition), §13, with the standard IRI.
    let source = br#"Prefix(:=<http://example.com/owl/families/>)
Prefix(otherOnt:=<http://example.org/otherOntologies/families/>)
Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)"#;
    let mut reader = FunctionalReader::new(source.as_slice(), limits());
    for _ in 0..3 {
        assert!(matches!(
            reader.next_event().await,
            Ok(Some(Event::Prefix { .. }))
        ));
    }
}

#[tokio::test]
async fn redeclaring_a_standard_prefix_with_another_iri_is_refused() {
    let source = br#"Prefix(owl:=<http://example.com/not-owl#>)"#;
    let mut reader = FunctionalReader::new(source.as_slice(), limits());
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::StandardPrefixNamespace { .. })
    ));
}
