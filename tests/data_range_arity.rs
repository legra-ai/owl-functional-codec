//! OWL 2 §7 / §8.4 data-range arity (owl-structural-model 2.3.34): a bare
//! datatype in an n-property data restriction is an n-ary datatype, the
//! cardinality restrictions and `DataPropertyRange` take a unary range, and a
//! range that cannot have the property count is a syntax error.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
use owl_structural_model::{
    Axiom, ClassExpression, DataArity, DataRange, OntologyId, UnaryDataRange,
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
fn nary(value: &str, arity: usize) -> DataRange {
    DataRange::nary_datatype(iri(value), DataArity::try_new(arity).unwrap()).unwrap()
}

async fn read_axiom(source: &str) -> Result<Option<Event>, ReadError> {
    let mut reader = FunctionalReader::new(source.as_bytes(), limits());
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    reader.next_event().await
}

async fn write_axiom(event: &Event) -> String {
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
    writer.write_event(event).await.unwrap();
    writer.write_event(&Event::End).await.unwrap();
    String::from_utf8(writer.into_inner()).unwrap()
}

#[tokio::test]
async fn multi_property_restrictions_read_their_datatypes_as_nary_and_round_trip() {
    let source = "Ontology(SubClassOf(<urn:C> ObjectIntersectionOf(\
        DataSomeValuesFrom(<urn:p> <urn:q> <urn:d>) \
        DataAllValuesFrom(<urn:p> <urn:q> <urn:r> \
        DataUnionOf(<urn:d> DataComplementOf(<urn:e>))))))";
    let p = iri("urn:p");
    let q = iri("urn:q");
    let expected = Event::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri("urn:C")),
        ClassExpression::object_intersection_of(vec![
            ClassExpression::data_some_values_from(vec![p.clone(), q.clone()], nary("urn:d", 2))
                .unwrap(),
            ClassExpression::data_all_values_from(
                vec![p, q, iri("urn:r")],
                DataRange::data_union_of(vec![
                    nary("urn:d", 3),
                    DataRange::data_complement_of(nary("urn:e", 3)),
                ])
                .unwrap(),
            )
            .unwrap(),
        ])
        .unwrap(),
    )));
    let read = read_axiom(source).await.unwrap().unwrap();
    assert_eq!(read, expected);
    let written = write_axiom(&expected).await;
    assert!(
        written.contains("DataSomeValuesFrom(<urn:p> <urn:q> <urn:d>)"),
        "{written}"
    );
    assert_eq!(read_axiom(&written).await.unwrap().unwrap(), expected);
}

#[tokio::test]
async fn unary_only_ranges_in_multi_property_restrictions_are_syntax_errors() {
    for restriction in [
        "DataSomeValuesFrom(<urn:p> <urn:q> DataOneOf(\"a\"))",
        "DataAllValuesFrom(<urn:p> <urn:q> DatatypeRestriction(<urn:d> <urn:f> \"1\"))",
        "DataSomeValuesFrom(<urn:p> <urn:q> DataIntersectionOf(<urn:d> DataOneOf(\"a\")))",
    ] {
        let source = format!("Ontology(SubClassOf(<urn:C> {restriction}))");
        assert!(
            matches!(read_axiom(&source).await, Err(ReadError::Syntax(_))),
            "{restriction}"
        );
    }
}

#[tokio::test]
async fn cardinality_and_property_range_carry_unary_ranges() {
    let expected = Event::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri("urn:C")),
        ClassExpression::data_max_cardinality(
            owl_structural_model::Cardinality::from(2),
            iri("urn:p"),
            Some(UnaryDataRange::datatype(iri("urn:d"))),
        ),
    )));
    let source = "Ontology(SubClassOf(<urn:C> DataMaxCardinality(2 <urn:p> <urn:d>)))";
    assert_eq!(read_axiom(source).await.unwrap().unwrap(), expected);
    assert_eq!(
        read_axiom(&write_axiom(&expected).await)
            .await
            .unwrap()
            .unwrap(),
        expected
    );

    let range = Event::Axiom(Box::new(Axiom::data_property_range(
        iri("urn:p"),
        UnaryDataRange::datatype(iri("urn:d")),
    )));
    let source = "Ontology(DataPropertyRange(<urn:p> <urn:d>))";
    assert_eq!(read_axiom(source).await.unwrap().unwrap(), range);
    assert_eq!(
        read_axiom(&write_axiom(&range).await)
            .await
            .unwrap()
            .unwrap(),
        range
    );
}

#[tokio::test]
async fn writer_renders_an_nary_datatype_by_its_iri() {
    let event = Event::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri("urn:C")),
        ClassExpression::data_some_values_from(vec![iri("urn:p"), iri("urn:q")], nary("urn:d", 2))
            .unwrap(),
    )));
    let written = write_axiom(&event).await;
    assert!(
        written.contains("SubClassOf(<urn:C> DataSomeValuesFrom(<urn:p> <urn:q> <urn:d>))"),
        "{written}"
    );
}
