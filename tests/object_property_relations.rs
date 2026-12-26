use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, StructureLimits, WriteLimits,
};
use owl_structural_model::{Axiom, Individual, ObjectPropertyExpression, OntologyId};

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}
fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn limits() -> Limits {
    Limits {
        token_bytes: size(128),
        prefixes: 0,
    }
}

#[tokio::test]
async fn round_trips_object_relations_and_negative_assertions() {
    let property = ObjectPropertyExpression::named(iri("urn:p"));
    let inverse = ObjectPropertyExpression::inverse_of(iri("urn:q"));
    let expected = [
        Axiom::equivalent_object_properties(vec![
            inverse.clone(),
            property.clone(),
            inverse.clone(),
        ])
        .unwrap(),
        Axiom::disjoint_object_properties(vec![property, inverse.clone()]).unwrap(),
        Axiom::negative_object_property_assertion(
            inverse,
            Individual::named(iri("urn:s")),
            Individual::named(iri("urn:o")),
        ),
    ]
    .map(|axiom| Event::Axiom(Box::new(axiom)));
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(4096),
            prefixes: 0,
        },
    );
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for event in &expected {
        writer.write_event(event).await.unwrap();
    }
    writer.write_event(&Event::End).await.unwrap();
    let output = writer.into_inner();
    assert_eq!(output, b"Ontology(\nEquivalentObjectProperties(ObjectInverseOf(<urn:q>) <urn:p> ObjectInverseOf(<urn:q>))\nDisjointObjectProperties(<urn:p> ObjectInverseOf(<urn:q>))\nNegativeObjectPropertyAssertion(ObjectInverseOf(<urn:q>) <urn:s> <urn:o>)\n)\n");
    let mut reader = FunctionalReader::new(output.as_slice(), limits());
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    for event in expected {
        assert_eq!(reader.next_event().await.unwrap(), Some(event));
    }
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}

#[tokio::test]
async fn rejects_incomplete_or_malformed_object_relations() {
    for body in [
        "EquivalentObjectProperties(<urn:p>)",
        "DisjointObjectProperties(<urn:p> ObjectInverseOf(<urn:q> <urn:r>))",
        "NegativeObjectPropertyAssertion(<urn:p> <urn:s>)",
        "NegativeObjectPropertyAssertion(<urn:p> <urn:s> <urn:o> <urn:extra>)",
    ] {
        let source = format!("Ontology({body})");
        let mut reader = FunctionalReader::new(source.as_bytes(), limits());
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
async fn object_list_refuses_excess_before_reading_its_operand_or_eof() {
    use tokio::io::AsyncWriteExt;
    let (mut input, source) = tokio::io::duplex(16_384);
    let partial = format!(
        "Ontology(EquivalentObjectProperties({}ObjectInverseOf(",
        "<urn:p> ".repeat(1024)
    );
    input.write_all(partial.as_bytes()).await.unwrap();
    let mut reader = FunctionalReader::new(source, limits())
        .with_structure_limits(StructureLimits::new().with_list_operands(size(1024)));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::ObjectPropertyOperandLimit { limit: 1024 })
    ));
}
