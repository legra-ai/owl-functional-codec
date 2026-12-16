use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, BlankNodeId, ClassExpression, Entity,
    Individual, OntologyId, OwlLiteral,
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
async fn nested_axiom_annotations_preserve_metadata_across_list_and_fixed_axioms() {
    let input = br#"Ontology(
        Declaration(Annotation(Annotation(<urn:source> <urn:source-value>) <urn:label> "a"@en) Annotation(<urn:other> _:a) Class(<urn:C>))
        EquivalentClasses(Annotation(<urn:label> "a") <urn:C> <urn:D>)
        SameIndividual(Annotation(<urn:label> "a") _:a <urn:i>)
        EquivalentDataProperties(Annotation(<urn:label> "a") <urn:p> <urn:q>)
        EquivalentObjectProperties(Annotation(<urn:label> "a") <urn:p> <urn:q>)
        NegativeDataPropertyAssertion(Annotation(<urn:label> "a") <urn:p> _:a "01"^^xsd:integer)
        SubClassOf(<urn:C> <urn:D>))"#;
    let scope = iri("urn:document");
    let blank = BlankNodeId::try_new(scope.clone(), "a".to_owned()).unwrap();
    let label = Annotation::new(
        iri("urn:label"),
        AnnotationValue::Literal(OwlLiteral::string("a")),
    );
    let single = AxiomAnnotations::new(vec![label]);
    let nested = Annotation::new(
        iri("urn:label"),
        AnnotationValue::Literal(OwlLiteral::language_tagged(
            "a",
            rdf_structural_model::LanguageTag::try_new("en".to_owned()).unwrap(),
        )),
    )
    .with_annotations(AxiomAnnotations::new(vec![Annotation::new(
        iri("urn:source"),
        AnnotationValue::Iri(iri("urn:source-value")),
    )]));
    let class = ClassExpression::named(iri("urn:C"));
    let other_class = ClassExpression::named(iri("urn:D"));
    let expected = [
        Axiom::declaration(Entity::class(iri("urn:C"))).with_annotations(AxiomAnnotations::new(
            vec![
                nested,
                Annotation::new(
                    iri("urn:other"),
                    AnnotationValue::AnonymousIndividual(blank.clone()),
                ),
            ],
        )),
        Axiom::equivalent_classes(vec![class.clone(), other_class.clone()])
            .unwrap()
            .with_annotations(single.clone()),
        Axiom::same_individual(vec![
            Individual::Anonymous(blank.clone()),
            Individual::named(iri("urn:i")),
        ])
        .unwrap()
        .with_annotations(single.clone()),
        Axiom::equivalent_data_properties(vec![iri("urn:p"), iri("urn:q")])
            .unwrap()
            .with_annotations(single.clone()),
        Axiom::equivalent_object_properties(vec![
            owl_structural_model::ObjectPropertyExpression::named(iri("urn:p")),
            owl_structural_model::ObjectPropertyExpression::named(iri("urn:q")),
        ])
        .unwrap()
        .with_annotations(single.clone()),
        Axiom::negative_data_property_assertion(
            iri("urn:p"),
            Individual::Anonymous(blank),
            OwlLiteral::typed("01", iri("http://www.w3.org/2001/XMLSchema#integer")).unwrap(),
        )
        .with_annotations(single),
        Axiom::sub_class_of(class, other_class),
    ]
    .map(|axiom| Event::Axiom(Box::new(axiom)));
    let mut reader =
        FunctionalReader::new(input.as_slice(), limits()).with_blank_node_scope(scope.clone());
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    for axiom in &expected {
        assert_eq!(reader.next_event().await.unwrap().as_ref(), Some(axiom));
    }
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
    for axiom in &expected {
        writer.write_event(axiom).await.unwrap();
    }
    writer.write_event(&Event::End).await.unwrap();
    let output = writer.into_inner();
    assert!(str::from_utf8(&output).unwrap().contains(
        r#"Declaration(Annotation(Annotation(<urn:source> <urn:source-value>) <urn:label> "a"@en) Annotation(<urn:other> _:a) Class(<urn:C>))"#));
    let mut reader =
        FunctionalReader::new(output.as_slice(), limits()).with_blank_node_scope(scope);
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    for axiom in expected {
        assert_eq!(reader.next_event().await.unwrap(), Some(axiom));
    }
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}

#[tokio::test]
async fn rejects_annotations_outside_the_leading_grammar() {
    for axiom in [
        r#"Declaration(Annotation(<urn:label>) Class(<urn:C>))"#,
        r#"Declaration(Class(<urn:C>) Annotation(<urn:label> "late"))"#,
        r#"Import(Annotation(<urn:label> "invalid") <urn:target>)"#,
    ] {
        let input = format!("Ontology({axiom})");
        let mut reader = FunctionalReader::new(input.as_bytes(), limits());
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
async fn annotation_limits_fail_before_open_input_reaches_eof() {
    use tokio::io::AsyncWriteExt;
    let cases = [
        ("Annotation(".repeat(65), 64, "nesting levels"),
        (
            format!("{}Annotation(", "Annotation(<urn:p> <urn:v>) ".repeat(4096)),
            4096,
            "nodes",
        ),
    ];
    for (annotations, expected_limit, expected_dimension) in cases {
        let (mut feeder, source) = tokio::io::duplex(131_072);
        feeder
            .write_all(format!("Ontology(Declaration({annotations}").as_bytes())
            .await
            .unwrap();
        let mut reader = FunctionalReader::new(source, limits());
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        assert!(matches!(reader.next_event().await,
            Err(ReadError::AnnotationLimit { limit, dimension }) if limit == expected_limit && dimension == expected_dimension));
    }
}

#[tokio::test]
async fn writer_shares_event_bytes_between_axiom_and_annotations() {
    let expression = Axiom::declaration(Entity::class(iri("urn:C"))).with_annotations(
        AxiomAnnotations::new(vec![Annotation::new(
            iri("urn:p"),
            AnnotationValue::Iri(iri("urn:v")),
        )]),
    );
    let event = Event::Axiom(Box::new(expression));
    let encoded = b"Declaration(Annotation(<urn:p> <urn:v>) Class(<urn:C>))\n";
    for cap in [encoded.len() - 1, encoded.len()] {
        let mut writer = FunctionalWriter::new(
            Vec::new(),
            WriteLimits {
                event_bytes: size(cap),
                prefixes: 0,
            },
        );
        writer
            .write_event(&Event::Ontology(OntologyId::anonymous()))
            .await
            .unwrap();
        if cap < encoded.len() {
            assert!(matches!(writer.write_event(&event).await,
                Err(owl_functional_codec::WriteError::EventLimit{limit}) if limit == cap));
            writer.write_event(&Event::End).await.unwrap();
            assert_eq!(writer.into_inner(), b"Ontology(\n)\n");
        } else {
            writer.write_event(&event).await.unwrap();
            writer.write_event(&Event::End).await.unwrap();
            assert_eq!(
                writer.into_inner(),
                [b"Ontology(\n".as_slice(), encoded, b")\n"].concat()
            );
        }
    }
}

#[tokio::test]
async fn nested_annotation_scope_conflict_cannot_latch_the_writer() {
    let scoped = |scope: &str| BlankNodeId::try_new(iri(scope), "a".to_owned()).unwrap();
    let individual = Individual::Anonymous(scoped("urn:body"));
    let plain = Axiom::class_assertion(ClassExpression::named(iri("urn:C")), individual);
    let mixed = plain.clone().with_annotations(AxiomAnnotations::new(vec![
        Annotation::new(iri("urn:p"), AnnotationValue::Iri(iri("urn:v"))).with_annotations(
            AxiomAnnotations::new(vec![Annotation::new(
                iri("urn:p"),
                AnnotationValue::AnonymousIndividual(scoped("urn:annotation")),
            )]),
        ),
    ]));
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
        writer.write_event(&Event::Axiom(Box::new(mixed))).await,
        Err(owl_functional_codec::WriteError::Unsupported(
            "multiple anonymous individual scopes in one document"
        ))
    ));
    let other_scope = Axiom::class_assertion(
        ClassExpression::named(iri("urn:C")),
        Individual::Anonymous(scoped("urn:third")),
    );
    writer
        .write_event(&Event::Axiom(Box::new(other_scope)))
        .await
        .unwrap();
    writer.write_event(&Event::End).await.unwrap();
    assert_eq!(
        writer.into_inner(),
        b"Ontology(\nClassAssertion(<urn:C> _:a)\n)\n"
    );
}

#[tokio::test]
async fn writer_bounds_nested_annotation_depth_before_emission() {
    let property = iri("urn:p");
    let mut annotation = Annotation::new(property.clone(), AnnotationValue::Iri(iri("urn:v")));
    for _ in 0..64 {
        annotation = Annotation::new(property.clone(), AnnotationValue::Iri(iri("urn:v")))
            .with_annotations(AxiomAnnotations::new(vec![annotation]));
    }
    let event = Event::Axiom(Box::new(
        Axiom::declaration(Entity::class(iri("urn:C")))
            .with_annotations(AxiomAnnotations::new(vec![annotation])),
    ));
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(16384),
            prefixes: 0,
        },
    );
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    assert!(matches!(
        writer.write_event(&event).await,
        Err(owl_functional_codec::WriteError::Unsupported(
            "axiom annotation structure limit"
        ))
    ));
    writer.write_event(&Event::End).await.unwrap();
    assert_eq!(writer.into_inner(), b"Ontology(\n)\n");
}
