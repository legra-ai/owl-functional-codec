//! Limits on lists, nesting and nodes: the defaults take large axioms, and
//! every limit can be set, for the reader and the writer alike.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, StructureLimits, WriteError,
    WriteLimits,
};
use owl_structural_model::{
    Annotation, AnnotationValue, Axiom, AxiomAnnotations, ClassExpression, DataRange, Individual,
    KeyProperties, ObjectPropertyExpression, OntologyId, OwlLiteral,
};

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn iri(index: usize) -> Iri<String> {
    Iri::parse_owned(format!("urn:n:{index}")).unwrap()
}

fn individuals(count: usize) -> Vec<Individual> {
    (0..count)
        .map(|index| Individual::named(iri(index)))
        .collect()
}

fn sub_class(expression: ClassExpression) -> Axiom {
    Axiom::sub_class_of(ClassExpression::named(iri(0)), expression)
}

fn complements(levels: usize) -> ClassExpression {
    (1..levels).fold(ClassExpression::named(iri(0)), |inner, _| {
        ClassExpression::object_complement_of(inner)
    })
}

fn nested_annotation(levels: usize) -> Annotation {
    let one = || Annotation::new(iri(1), AnnotationValue::Iri(iri(2)));
    (1..levels).fold(one(), |inner, _| {
        one().with_annotations(AxiomAnnotations::new(vec![inner]))
    })
}

async fn write(axiom: Axiom, limits: StructureLimits) -> Result<Vec<u8>, WriteError> {
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(1 << 24),
            prefixes: 0,
        },
    )
    .with_structure_limits(limits);
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await?;
    writer.write_event(&Event::Axiom(Box::new(axiom))).await?;
    writer.write_event(&Event::End).await?;
    Ok(writer.into_inner())
}

async fn read(document: &[u8], limits: StructureLimits) -> Result<Option<Event>, ReadError> {
    let mut reader = FunctionalReader::new(
        document,
        Limits {
            token_bytes: size(256),
            prefixes: 0,
        },
    )
    .with_structure_limits(limits);
    reader.next_event().await?;
    reader.next_event().await
}

#[tokio::test]
async fn defaults_take_the_lists_of_large_ontologies() {
    let classes = (0..5000).map(|index| ClassExpression::named(iri(index)));
    let properties = (0..5000)
        .map(|index| ObjectPropertyExpression::named(iri(index)))
        .collect::<Vec<_>>();
    let literals = (0..5000).map(|index| OwlLiteral::string(index.to_string()));
    for axiom in [
        Axiom::different_individuals(individuals(100_000)).unwrap(),
        Axiom::same_individual(individuals(5000)).unwrap(),
        Axiom::disjoint_classes(classes.clone().collect()).unwrap(),
        Axiom::equivalent_object_properties(properties.clone()).unwrap(),
        Axiom::disjoint_data_properties((0..5000).map(iri).collect()).unwrap(),
        Axiom::has_key(
            ClassExpression::named(iri(0)),
            KeyProperties::try_new(properties, (0..5000).map(iri).collect()).unwrap(),
        ),
        sub_class(ClassExpression::object_one_of(individuals(5000)).unwrap()),
        sub_class(ClassExpression::object_union_of(classes.collect()).unwrap()),
        Axiom::datatype_definition(iri(0), DataRange::data_one_of(literals.collect()).unwrap()),
        sub_class(ClassExpression::named(iri(1))).with_annotations(AxiomAnnotations::new(
            (0..5000).map(|_| nested_annotation(1)).collect(),
        )),
    ] {
        let text = write(axiom, StructureLimits::new()).await.unwrap();
        let Some(Event::Axiom(seen)) = read(&text, StructureLimits::new()).await.unwrap() else {
            panic!("an axiom");
        };
        // The text has the operands in their order. Comparing two sets of
        // operands takes time in proportion to the square of their size.
        assert!(write(*seen, StructureLimits::new()).await.unwrap() == text);
    }
}

#[tokio::test]
async fn a_long_list_still_ends_at_the_event_bytes() {
    let axiom = Axiom::different_individuals(individuals(5000)).unwrap();
    let text = write(axiom, StructureLimits::new()).await.unwrap();
    let mut reader = FunctionalReader::new(
        text.as_slice(),
        Limits {
            token_bytes: size(256),
            prefixes: 0,
        },
    )
    .with_event_bytes_limit(size(1 << 20));
    reader.next_event().await.unwrap();
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::EventLimit { limit: 1_048_576 })
    ));
}

#[tokio::test]
async fn the_reader_and_the_writer_refuse_the_same_axioms() {
    let new = StructureLimits::new;
    let cases = [
        (
            new().with_list_operands(size(3)),
            Axiom::different_individuals(individuals(3)).unwrap(),
            Axiom::different_individuals(individuals(4)).unwrap(),
        ),
        (
            new().with_expression_nodes(size(4)),
            sub_class(ClassExpression::object_one_of(individuals(3)).unwrap()),
            sub_class(ClassExpression::object_one_of(individuals(4)).unwrap()),
        ),
        (
            new().with_expression_depth(size(3)),
            sub_class(complements(3)),
            sub_class(complements(4)),
        ),
        // Deeper than the default.
        (
            new().with_expression_depth(size(100)),
            sub_class(complements(100)),
            sub_class(complements(101)),
        ),
        // `StructureLimits::MAX_DEPTH`.
        (
            new().with_expression_depth(size(100_000)),
            sub_class(complements(256)),
            sub_class(complements(257)),
        ),
        (
            new().with_annotation_depth(size(100_000)),
            sub_class(complements(1))
                .with_annotations(AxiomAnnotations::new(vec![nested_annotation(256)])),
            sub_class(complements(1))
                .with_annotations(AxiomAnnotations::new(vec![nested_annotation(257)])),
        ),
        (
            new().with_annotation_nodes(size(2)),
            sub_class(complements(1))
                .with_annotations(AxiomAnnotations::new(vec![nested_annotation(2)])),
            sub_class(complements(1))
                .with_annotations(AxiomAnnotations::new(vec![nested_annotation(3)])),
        ),
    ];
    let most = new()
        .with_expression_depth(size(StructureLimits::MAX_DEPTH))
        .with_annotation_depth(size(StructureLimits::MAX_DEPTH));
    for (limits, accepted, refused) in cases {
        let text = write(accepted.clone(), limits).await.unwrap();
        let event = read(&text, limits).await.unwrap();
        assert!(
            event == Some(Event::Axiom(Box::new(accepted))),
            "{limits:?}"
        );

        assert!(write(refused.clone(), limits).await.is_err(), "{limits:?}");
        // One level more than the maximum cannot be written at all.
        if let Ok(text) = write(refused, most).await {
            assert!(read(&text, limits).await.is_err(), "{limits:?}");
        }
    }
}
