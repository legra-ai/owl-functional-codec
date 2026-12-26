use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, StructureLimits, WriteLimits,
};
use owl_structural_model::{
    Axiom, Cardinality, ClassExpression, DataRange, OntologyId, OwlLiteral, UnaryDataRange,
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
async fn all_data_restrictions_round_trip_with_explicit_and_default_ranges() {
    let source = br#"Ontology(SubClassOf(<urn:C> ObjectUnionOf(
        DataSomeValuesFrom(<urn:p> DataOneOf("01"^^xsd:integer))
        DataAllValuesFrom(<urn:p> <urn:d>)
        DataHasValue(<urn:q> "hello"@en)
        DataMinCardinality(000184467440737095516160 <urn:p>)
        DataMaxCardinality(2 <urn:q> DataComplementOf(<urn:d>))
        DataExactCardinality(0 <urn:p> xsd:integer))))"#;
    let p = iri("urn:p");
    let q = iri("urn:q");
    let datatype = iri("http://www.w3.org/2001/XMLSchema#integer");
    let d = DataRange::datatype(iri("urn:d"));
    let expected = Event::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri("urn:C")),
        ClassExpression::object_union_of(vec![
            ClassExpression::data_some_values_from(
                vec![p.clone()],
                DataRange::data_one_of(vec![OwlLiteral::typed("01", datatype.clone()).unwrap()])
                    .unwrap(),
            )
            .unwrap(),
            ClassExpression::data_all_values_from(vec![p.clone()], d.clone()).unwrap(),
            ClassExpression::data_has_value(
                q.clone(),
                OwlLiteral::language_tagged(
                    "hello",
                    rdf_structural_model::LanguageTag::try_new("en".to_owned()).unwrap(),
                ),
            ),
            ClassExpression::data_min_cardinality(
                Cardinality::try_new("184467440737095516160").unwrap(),
                p.clone(),
                None,
            ),
            ClassExpression::data_max_cardinality(
                Cardinality::from(2),
                q,
                Some(UnaryDataRange::try_new(DataRange::data_complement_of(d)).unwrap()),
            ),
            ClassExpression::data_exact_cardinality(
                Cardinality::from(0),
                p,
                Some(UnaryDataRange::datatype(datatype)),
            ),
        ])
        .unwrap(),
    )));
    let mut reader = FunctionalReader::new(source.as_slice(), limits());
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
    let form = str::from_utf8(&output).unwrap();
    assert!(form.contains("DataSomeValuesFrom(<urn:p> DataOneOf("));
    assert!(form.contains("DataMinCardinality(184467440737095516160 <urn:p>)"));
    let mut reader = FunctionalReader::new(output.as_slice(), limits());
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert_eq!(reader.next_event().await.unwrap(), Some(expected));
    assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
}

#[tokio::test]
async fn rejects_malformed_data_restriction_arguments() {
    for restriction in [
        "DataSomeValuesFrom(<urn:d>)",
        "DataSomeValuesFrom(DataOneOf(\"x\"))",
        "DataAllValuesFrom(<urn:p> DataOneOf(\"a\") DataOneOf(\"b\"))",
        "DataHasValue(<urn:p> <urn:d>)",
        "DataHasValue(<urn:p> \"a\" \"b\")",
        "DataMinCardinality(-0 <urn:p>)",
        "DataMaxCardinality(3 ObjectInverseOf(<urn:p>))",
        "DataExactCardinality(1 <urn:p> <urn:d> <urn:e>)",
        "DataSomeValuesFrom(<urn:p> <urn:q> DataOneOf(\"a\"))",
    ] {
        let source = format!("Ontology(SubClassOf(<urn:C> {restriction}))");
        let mut reader = FunctionalReader::new(source.as_bytes(), limits());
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
async fn nested_data_restriction_uses_enclosing_node_budget() {
    use tokio::io::AsyncWriteExt;
    // Class complement, data restriction, 2047 property operands, data
    // enumeration, and 2046 literals use all 4096 nodes.
    let partial = format!(
        "Ontology(SubClassOf(<urn:C> ObjectComplementOf(DataSomeValuesFrom({}DataOneOf({}\"extra\" ",
        "<urn:p> ".repeat(2047),
        "\"x\" ".repeat(2046),
    );
    let (mut sender, source) = tokio::io::duplex(65_536);
    sender.write_all(partial.as_bytes()).await.unwrap();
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
async fn nested_data_range_shares_enclosing_depth_limit() {
    for links in [62, 63] {
        let source = format!(
            "Ontology(SubClassOf(<urn:C> {}DataAllValuesFrom(<urn:p> <urn:d>){}))",
            "ObjectComplementOf(".repeat(links),
            ")".repeat(links),
        );
        let mut reader = FunctionalReader::new(source.as_bytes(), limits());
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));

        let mut expression = ClassExpression::data_all_values_from(
            vec![iri("urn:p")],
            DataRange::datatype(iri("urn:d")),
        )
        .unwrap();
        for _ in 0..links {
            expression = ClassExpression::object_complement_of(expression);
        }
        let expected = Event::Axiom(Box::new(Axiom::sub_class_of(
            ClassExpression::named(iri("urn:C")),
            expression,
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

        if links == 62 {
            assert_eq!(reader.next_event().await.unwrap().as_ref(), Some(&expected));
            writer.write_event(&expected).await.unwrap();
        } else {
            assert!(matches!(
                reader.next_event().await,
                Err(ReadError::ClassExpressionLimit {
                    limit: 64,
                    dimension: "nesting levels"
                })
            ));
            assert!(matches!(
                writer.write_event(&expected).await,
                Err(owl_functional_codec::WriteError::Unsupported(
                    "data range structure limit"
                ))
            ));
            writer.write_event(&Event::End).await.unwrap();
            assert_eq!(writer.into_inner(), b"Ontology(\n)\n");
        }
    }
}
