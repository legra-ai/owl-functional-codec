use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, StructureLimits, WriteLimits,
};
use owl_structural_model::{
    Axiom, ClassExpression, KeyProperties, ObjectPropertyExpression, OntologyId,
};

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn limits() -> Limits {
    Limits {
        token_bytes: size(128),
        prefixes: 0,
    }
}

#[tokio::test]
async fn has_key_round_trips_distinct_property_lists() {
    let property = ObjectPropertyExpression::inverse_of(iri("urn:p"));
    let class = ClassExpression::named(iri("urn:C"));
    let expected = [
        Axiom::has_key(
            class.clone(),
            KeyProperties::try_new(vec![property.clone()], vec![iri("urn:d")]).unwrap(),
        ),
        Axiom::has_key(
            class.clone(),
            KeyProperties::try_new(Vec::new(), vec![iri("urn:d")]).unwrap(),
        ),
        Axiom::has_key(
            class,
            KeyProperties::try_new(vec![property], Vec::new()).unwrap(),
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
    assert_eq!(output, b"Ontology(\nHasKey(<urn:C> (ObjectInverseOf(<urn:p>)) (<urn:d>))\nHasKey(<urn:C> () (<urn:d>))\nHasKey(<urn:C> (ObjectInverseOf(<urn:p>)) ())\n)\n");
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
async fn has_key_rejects_missing_or_invalid_property_groups() {
    for axiom in [
        "HasKey(<urn:C> () ())",
        "HasKey(<urn:C> (<urn:p>))",
        "HasKey(<urn:C> <urn:p> ())",
        "HasKey(<urn:C> () (ObjectInverseOf(<urn:p>)))",
        "HasKey(<urn:C> (<urn:p>) () ())",
    ] {
        let xml = format!("Ontology({axiom})");
        let mut reader = FunctionalReader::new(xml.as_bytes(), limits());
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        assert!(
            matches!(reader.next_event().await, Err(ReadError::Syntax(_))),
            "{axiom}"
        );
    }
}

#[tokio::test]
async fn key_operand_budget_is_shared_across_groups_before_eof() {
    use tokio::io::AsyncWriteExt;
    let partial = format!(
        "Ontology(HasKey(<urn:C> ({}) (<urn:d> ",
        "<urn:p> ".repeat(1024)
    );
    let (mut sender, input) = tokio::io::duplex(16384);
    sender.write_all(partial.as_bytes()).await.unwrap();
    let mut reader = FunctionalReader::new(input, limits())
        .with_structure_limits(StructureLimits::new().with_list_operands(size(1024)));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::KeyOperandLimit { limit: 1024 })
    ));
}

#[tokio::test]
async fn writer_rejects_over_budget_key_before_emission() {
    let axiom = Axiom::has_key(
        ClassExpression::named(iri("urn:C")),
        KeyProperties::try_new(
            vec![ObjectPropertyExpression::named(iri("urn:p")); 1024],
            vec![iri("urn:d")],
        )
        .unwrap(),
    );
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(16384),
            prefixes: 0,
        },
    )
    .with_structure_limits(StructureLimits::new().with_list_operands(size(1024)));
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    assert!(matches!(
        writer.write_event(&Event::Axiom(Box::new(axiom))).await,
        Err(owl_functional_codec::WriteError::Unsupported(
            "key property limit"
        ))
    ));
    writer.write_event(&Event::End).await.unwrap();
    assert_eq!(writer.into_inner(), b"Ontology(\n)\n");
}
