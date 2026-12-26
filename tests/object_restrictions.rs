use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, StructureLimits, WriteLimits,
};
use owl_structural_model::{
    Axiom, Cardinality, ClassExpression, Individual, ObjectPropertyExpression, OntologyId,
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
async fn all_object_restrictions_round_trip_through_class_operands() {
    let input = b"Ontology(SubClassOf(<urn:C> ObjectIntersectionOf(
        ObjectSomeValuesFrom(ObjectInverseOf(<urn:p>) ObjectAllValuesFrom(<urn:q> <urn:D>))
        ObjectHasValue(<urn:p> <urn:i>)
        ObjectHasSelf(ObjectInverseOf(<urn:q>))
        ObjectOneOf(<urn:i> <urn:j> <urn:i>)
        ObjectMinCardinality(000184467440737095516160 <urn:p>)
        ObjectMaxCardinality(0 <urn:p> ObjectComplementOf(<urn:D>))
        ObjectExactCardinality(2 ObjectInverseOf(<urn:q>) <urn:D>))))";
    let p = ObjectPropertyExpression::named(iri("urn:p"));
    let p_inverse = ObjectPropertyExpression::inverse_of(iri("urn:p"));
    let q = ObjectPropertyExpression::named(iri("urn:q"));
    let q_inverse = ObjectPropertyExpression::inverse_of(iri("urn:q"));
    let d = ClassExpression::named(iri("urn:D"));
    let i = Individual::named(iri("urn:i"));
    let expected = Event::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri("urn:C")),
        ClassExpression::object_intersection_of(vec![
            ClassExpression::object_some_values_from(
                p_inverse,
                ClassExpression::object_all_values_from(q, d.clone()),
            ),
            ClassExpression::object_has_value(p.clone(), i.clone()),
            ClassExpression::object_has_self(q_inverse.clone()),
            ClassExpression::object_one_of(vec![i.clone(), Individual::named(iri("urn:j")), i])
                .unwrap(),
            ClassExpression::object_min_cardinality(
                Cardinality::try_new("184467440737095516160").unwrap(),
                p.clone(),
                None,
            ),
            ClassExpression::object_max_cardinality(
                Cardinality::from(0),
                p,
                Some(ClassExpression::object_complement_of(d.clone())),
            ),
            ClassExpression::object_exact_cardinality(Cardinality::from(2), q_inverse, Some(d)),
        ])
        .unwrap(),
    )));
    let mut reader = FunctionalReader::new(input.as_slice(), limits());
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert_eq!(reader.next_event().await.unwrap().as_ref(), Some(&expected));
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));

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
    writer.write_event(&expected).await.unwrap();
    writer.write_event(&Event::End).await.unwrap();
    let output = writer.into_inner();
    let rendered = str::from_utf8(&output).unwrap();
    assert!(rendered.contains("ObjectOneOf(<urn:i> <urn:j> <urn:i>)"));
    assert!(rendered.contains("ObjectMinCardinality(184467440737095516160 <urn:p>)"));
    let mut reader = FunctionalReader::new(output.as_slice(), limits());
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert_eq!(reader.next_event().await.unwrap(), Some(expected));
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}

#[tokio::test]
async fn object_restrictions_reject_wrong_cardinalities_and_operand_counts() {
    for restriction in [
        "ObjectSomeValuesFrom(<urn:p>)",
        "ObjectAllValuesFrom(<urn:p> <urn:C> <urn:D>)",
        "ObjectOneOf()",
        "ObjectHasSelf(<urn:p> <urn:q>)",
        "ObjectHasValue(<urn:p>)",
        "ObjectMinCardinality(-0 <urn:p>)",
        "ObjectMaxCardinality(+0 <urn:p>)",
        "ObjectExactCardinality(1.0 <urn:p>)",
        "ObjectExactCardinality(1 <urn:p> <urn:C> <urn:D>)",
    ] {
        let input = format!("Ontology(SubClassOf(<urn:C> {restriction}))");
        let mut reader = FunctionalReader::new(input.as_bytes(), limits());
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        assert!(
            matches!(reader.next_event().await, Err(ReadError::Syntax(_))),
            "{restriction}"
        );
    }
}

#[tokio::test]
async fn object_enumeration_and_enclosing_expression_share_budget() {
    use tokio::io::AsyncWriteExt;
    let input = format!(
        "Ontology(SubClassOf(<urn:C> ObjectComplementOf(ObjectOneOf({}<urn:extra> ",
        "<urn:i> ".repeat(4094)
    );
    let (mut sender, source) = tokio::io::duplex(65_536);
    sender.write_all(input.as_bytes()).await.unwrap();
    let mut reader = FunctionalReader::new(source, limits())
        .with_structure_limits(StructureLimits::new().with_expression_nodes(size(4096)));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::ClassExpressionLimit {
            limit: 4096,
            dimension: "nodes"
        })
    ));
}

#[tokio::test]
async fn depth_boundary_preserves_unqualified_cardinality() {
    let mut class = ClassExpression::object_exact_cardinality(
        Cardinality::from(0),
        ObjectPropertyExpression::named(iri("urn:p")),
        None,
    );
    for _ in 0..63 {
        class = ClassExpression::object_complement_of(class);
    }
    let expected = Event::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri("urn:C")),
        class,
    )));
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
    writer.write_event(&expected).await.unwrap();
    writer.write_event(&Event::End).await.unwrap();
    let output = writer.into_inner();
    let mut reader = FunctionalReader::new(output.as_slice(), limits());
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert_eq!(reader.next_event().await.unwrap(), Some(expected));
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}
