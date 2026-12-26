use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, DataRange, OntologyId, UnaryDataRange};
use std::num::NonZeroUsize;
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn n(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn axioms() -> [Axiom; 6] {
    [
        Axiom::data_property_domain(iri("urn:p"), ClassExpression::named(iri("urn:C"))),
        Axiom::data_property_range(
            iri("urn:p"),
            UnaryDataRange::datatype(iri("http://www.w3.org/2001/XMLSchema#string")),
        ),
        Axiom::functional_data_property(iri("urn:p")),
        Axiom::sub_data_property_of(iri("urn:p"), iri("urn:q")),
        Axiom::equivalent_data_properties(vec![iri("urn:q"), iri("urn:p"), iri("urn:q")]).unwrap(),
        Axiom::disjoint_data_properties(vec![iri("urn:p"), iri("urn:q")]).unwrap(),
    ]
}

use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, StructureLimits, WriteLimits,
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
    assert_eq!(output, b"Ontology(\nDataPropertyDomain(<urn:p> <urn:C>)\nDataPropertyRange(<urn:p> <http://www.w3.org/2001/XMLSchema#string>)\nFunctionalDataProperty(<urn:p>)\nSubDataPropertyOf(<urn:p> <urn:q>)\nEquivalentDataProperties(<urn:q> <urn:p> <urn:q>)\nDisjointDataProperties(<urn:p> <urn:q>)\n)\n");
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
        "EquivalentDataProperties(<urn:p>)",
        "DisjointDataProperties()",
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
async fn refuses_anonymous_class_members_without_a_scope() {
    for (text, unsupported) in [(
        "DataPropertyDomain(<urn:p> ObjectOneOf(_:x))",
        "anonymous individual requires a document scope",
    )] {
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

#[tokio::test]
async fn data_property_operand_limit_applies_before_input_closes() {
    use tokio::io::AsyncWriteExt;
    let (mut input, source) = tokio::io::duplex(16384);
    let prefix = format!(
        "Ontology(DisjointDataProperties({}",
        "<urn:p> ".repeat(1025)
    );
    input.write_all(prefix.as_bytes()).await.unwrap();
    let mut reader = FunctionalReader::new(
        source,
        Limits {
            token_bytes: n(128),
            prefixes: 0,
        },
    )
    .with_structure_limits(StructureLimits::new().with_list_operands(n(1024)));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::DataPropertyOperandLimit { limit: 1024 })
    ));
}

#[tokio::test]
async fn nested_data_ranges_round_trip_in_range_and_definition_axioms() {
    let range = DataRange::data_union_of(vec![
        DataRange::datatype(iri("urn:x")),
        DataRange::data_intersection_of(vec![
            DataRange::datatype(iri("urn:y")),
            DataRange::data_complement_of(DataRange::datatype(iri("urn:z"))),
        ])
        .unwrap(),
    ])
    .unwrap();
    let expected = [
        Axiom::data_property_range(
            iri("urn:p"),
            UnaryDataRange::try_new(range.clone()).unwrap(),
        ),
        Axiom::datatype_definition(iri("urn:d"), range),
    ]
    .map(|axiom| Event::Axiom(Box::new(axiom)));
    let source = b"Ontology(DataPropertyRange(<urn:p> DataUnionOf(<urn:x> DataIntersectionOf(<urn:y> DataComplementOf(<urn:z>)))) DatatypeDefinition(<urn:d> DataUnionOf(<urn:x> DataIntersectionOf(<urn:y> DataComplementOf(<urn:z>)))))";
    let limits = Limits {
        token_bytes: n(128),
        prefixes: 0,
    };
    let mut reader = FunctionalReader::new(source.as_slice(), limits);
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    for event in &expected {
        assert_eq!(reader.next_event().await.unwrap().as_ref(), Some(event));
    }
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: n(4096),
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
    let mut reader = FunctionalReader::new(output.as_slice(), limits);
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
async fn data_range_operators_enforce_operand_arity() {
    for range in [
        "DataUnionOf()",
        "DataIntersectionOf(<urn:x>)",
        "DataComplementOf()",
        "DataComplementOf(<urn:x> <urn:y>)",
    ] {
        let source = format!("Ontology(DataPropertyRange(<urn:p> {range}))");
        let mut reader = FunctionalReader::new(
            source.as_bytes(),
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
async fn data_range_size_limits_fail_before_unfinished_input() {
    use tokio::io::AsyncWriteExt;
    let ranges = [
        ("DataComplementOf(".repeat(65), 64, "nesting levels"),
        (
            format!("DataUnionOf({}DataUnionOf(", "<urn:d> ".repeat(4095)),
            4096,
            "nodes",
        ),
    ];
    for (range, expected_limit, expected_dimension) in ranges {
        let (mut sender, source) = tokio::io::duplex(65_536);
        sender
            .write_all(format!("Ontology(DatatypeDefinition(<urn:d> {range}").as_bytes())
            .await
            .unwrap();
        let mut reader = FunctionalReader::new(
            source,
            Limits {
                token_bytes: n(128),
                prefixes: 0,
            },
        )
        .with_structure_limits(StructureLimits::new().with_expression_nodes(n(4096)));
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        assert!(matches!(reader.next_event().await,
            Err(ReadError::DataRangeLimit { limit, dimension }) if limit == expected_limit && dimension == expected_dimension));
    }
}

#[tokio::test]
async fn writer_rejects_overdeep_range_before_output() {
    let mut range = DataRange::datatype(iri("urn:d"));
    for _ in 0..64 {
        range = DataRange::data_complement_of(range);
    }
    let event = Event::Axiom(Box::new(Axiom::datatype_definition(iri("urn:x"), range)));
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: n(4096),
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
            "data range structure limit"
        ))
    ));
    writer.write_event(&Event::End).await.unwrap();
    assert_eq!(writer.into_inner(), b"Ontology(\n)\n");
}

#[tokio::test]
async fn literal_enumeration_and_facets_preserve_exact_shared_values() {
    use owl_structural_model::{FacetRestriction, OwlLiteral};
    let input = br#"Ontology(DatatypeDefinition(<urn:d> DataUnionOf(DataOneOf(" x " "01"^^xsd:integer "salut"@fr " x ") DatatypeRestriction(xsd:integer xsd:minInclusive "01"^^xsd:integer xsd:maxExclusive "09"^^xsd:integer))))"#;
    let integer = iri("http://www.w3.org/2001/XMLSchema#integer");
    let expected = Event::Axiom(Box::new(Axiom::datatype_definition(
        iri("urn:d"),
        DataRange::data_union_of(vec![
            DataRange::data_one_of(vec![
                OwlLiteral::string(" x "),
                OwlLiteral::typed("01", integer.clone()).unwrap(),
                OwlLiteral::language_tagged(
                    "salut",
                    rdf_structural_model::LanguageTag::try_new("fr".to_owned()).unwrap(),
                ),
                OwlLiteral::string(" x "),
            ])
            .unwrap(),
            DataRange::datatype_restriction(
                integer.clone(),
                vec![
                    FacetRestriction::new(
                        iri("http://www.w3.org/2001/XMLSchema#minInclusive"),
                        OwlLiteral::typed("01", integer.clone()).unwrap(),
                    ),
                    FacetRestriction::new(
                        iri("http://www.w3.org/2001/XMLSchema#maxExclusive"),
                        OwlLiteral::typed("09", integer).unwrap(),
                    ),
                ],
            )
            .unwrap(),
        ])
        .unwrap(),
    )));
    let limits = Limits {
        token_bytes: n(128),
        prefixes: 0,
    };
    let mut reader = FunctionalReader::new(input.as_slice(), limits);
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert_eq!(reader.next_event().await.unwrap().as_ref(), Some(&expected));
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));

    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: n(4096),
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
    let text = str::from_utf8(&output).unwrap();
    assert!(text.contains(
        r#"DataOneOf(" x " "01"^^<http://www.w3.org/2001/XMLSchema#integer> "salut"@fr " x ")"#
    ));
    assert!(text.contains(r#"DatatypeRestriction(<http://www.w3.org/2001/XMLSchema#integer> <http://www.w3.org/2001/XMLSchema#minInclusive> "01"^^<http://www.w3.org/2001/XMLSchema#integer> <http://www.w3.org/2001/XMLSchema#maxExclusive> "09"^^<http://www.w3.org/2001/XMLSchema#integer>)"#));
    let mut reader = FunctionalReader::new(output.as_slice(), limits);
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert_eq!(reader.next_event().await.unwrap(), Some(expected));
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}

#[tokio::test]
async fn literal_ranges_require_literals_and_complete_facet_pairs() {
    for range in [
        "DataOneOf()",
        "DataOneOf(<urn:x>)",
        "DatatypeRestriction(xsd:integer)",
        "DatatypeRestriction(xsd:integer xsd:minInclusive)",
        "DatatypeRestriction(xsd:integer xsd:minInclusive <urn:x>)",
        "DatatypeRestriction(xsd:integer xsd:minInclusive \"1\" xsd:maxExclusive)",
    ] {
        let source = format!("Ontology(DataPropertyRange(<urn:p> {range}))");
        let mut reader = FunctionalReader::new(
            source.as_bytes(),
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
async fn enumeration_and_facet_lists_share_a_single_nested_node_budget() {
    use tokio::io::AsyncWriteExt;
    let partial = format!(
        r#"Ontology(DatatypeDefinition(<urn:d> DataUnionOf(DataOneOf({}) DatatypeRestriction(<urn:type> {}<urn:f> "#,
        "\"x\" ".repeat(2048),
        "<urn:f> \"y\" ".repeat(2045),
    );
    let (mut sender, source) = tokio::io::duplex(65_536);
    sender.write_all(partial.as_bytes()).await.unwrap();
    let mut reader = FunctionalReader::new(
        source,
        Limits {
            token_bytes: n(128),
            prefixes: 0,
        },
    )
    .with_structure_limits(StructureLimits::new().with_expression_nodes(n(4096)));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::DataRangeLimit {
            limit: 4096,
            dimension: "nodes"
        })
    ));
}
