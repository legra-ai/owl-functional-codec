use iri_rfc3987::Iri;
use owl_structural_model::{Axiom, ClassExpression, DataRange, OntologyId};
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
            DataRange::Datatype(iri("http://www.w3.org/2001/XMLSchema#string")),
        ),
        Axiom::functional_data_property(iri("urn:p")),
        Axiom::sub_data_property_of(iri("urn:p"), iri("urn:q")),
        Axiom::equivalent_data_properties(vec![iri("urn:q"), iri("urn:p"), iri("urn:q")]).unwrap(),
        Axiom::disjoint_data_properties(vec![iri("urn:p"), iri("urn:q")]).unwrap(),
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
    );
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
        Axiom::data_property_range(iri("urn:p"), range.clone()),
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
        );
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
