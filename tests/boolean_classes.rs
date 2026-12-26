use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, StructureLimits, WriteLimits,
};
use owl_structural_model::{
    Axiom, ClassExpression, Individual, KeyProperties, ObjectPropertyExpression, OntologyId,
};

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn named(value: &str) -> ClassExpression {
    ClassExpression::named(iri(value))
}
fn limits() -> Limits {
    Limits {
        token_bytes: size(128),
        prefixes: 0,
    }
}

#[tokio::test]
async fn boolean_classes_are_shared_across_axioms() {
    let class = ClassExpression::object_intersection_of(vec![
        named("urn:A"),
        ClassExpression::object_union_of(vec![
            named("urn:B"),
            ClassExpression::object_complement_of(named("urn:C")),
            named("urn:B"),
        ])
        .unwrap(),
    ])
    .unwrap();
    let expected = [
        Axiom::sub_class_of(named("urn:Head"), class.clone()),
        Axiom::has_key(
            class.clone(),
            KeyProperties::try_new(Vec::new(), vec![iri("urn:key")]).unwrap(),
        ),
        Axiom::class_assertion(class.clone(), Individual::named(iri("urn:i"))),
        Axiom::object_property_domain(ObjectPropertyExpression::named(iri("urn:p")), class.clone()),
        Axiom::data_property_domain(iri("urn:d"), class.clone()),
        Axiom::equivalent_classes(vec![class, named("urn:Head")]).unwrap(),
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
    assert!(str::from_utf8(&output).unwrap().contains("HasKey(ObjectIntersectionOf(<urn:A> ObjectUnionOf(<urn:B> ObjectComplementOf(<urn:C>) <urn:B>)) () (<urn:key>))"));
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
async fn boolean_class_constructors_enforce_arity() {
    for expression in [
        "ObjectUnionOf()",
        "ObjectIntersectionOf(<urn:A>)",
        "ObjectComplementOf()",
        "ObjectComplementOf(<urn:A> <urn:B>)",
    ] {
        let source = format!("Ontology(HasKey({expression} () (<urn:p>)))");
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
async fn class_expression_bounds_stop_before_eof() {
    use tokio::io::AsyncWriteExt;
    for (expression, bound, kind) in [
        ("ObjectComplementOf(".repeat(65), 64, "nesting levels"),
        (
            format!("ObjectUnionOf({}ObjectUnionOf(", "<urn:A> ".repeat(4095)),
            4096,
            "nodes",
        ),
    ] {
        let (mut sender, input) = tokio::io::duplex(65_536);
        sender
            .write_all(format!("Ontology(HasKey({expression}").as_bytes())
            .await
            .unwrap();
        let mut reader = FunctionalReader::new(input, limits())
            .with_structure_limits(StructureLimits::new().with_expression_nodes(size(4096)));
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        assert!(matches!(reader.next_event().await,
            Err(ReadError::ClassExpressionLimit { limit, dimension }) if limit == bound && dimension == kind));
    }
}

#[tokio::test]
async fn writer_rejects_overdeep_class_expression_before_output() {
    let mut expression = named("urn:A");
    for _ in 0..64 {
        expression = ClassExpression::object_complement_of(expression);
    }
    let axiom = Axiom::class_assertion(expression, Individual::named(iri("urn:i")));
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
    assert!(matches!(
        writer.write_event(&Event::Axiom(Box::new(axiom))).await,
        Err(owl_functional_codec::WriteError::Unsupported(
            "class expression structure limit"
        ))
    ));
    writer.write_event(&Event::End).await.unwrap();
    assert_eq!(writer.into_inner(), b"Ontology(\n)\n");
}
