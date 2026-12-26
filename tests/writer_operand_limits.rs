use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, StructureLimits, WriteError, WriteLimits,
};
use owl_structural_model::{
    Axiom, ClassExpression, Individual, ObjectPropertyChain, ObjectPropertyExpression, OntologyId,
    SubObjectPropertyExpression,
};

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn iri(index: usize) -> Iri<String> {
    Iri::parse_owned(format!("urn:operand:{index}")).unwrap()
}

fn limits() -> WriteLimits {
    WriteLimits {
        event_bytes: size(65_536),
        prefixes: 0,
    }
}

fn axioms(count: usize) -> Vec<Axiom> {
    let classes = || (0..count).map(|i| ClassExpression::named(iri(i))).collect();
    let properties = || {
        (0..count)
            .map(|i| ObjectPropertyExpression::named(iri(i)))
            .collect()
    };
    let data = || (0..count).map(iri).collect();
    let individuals = || (0..count).map(|i| Individual::named(iri(i))).collect();
    vec![
        Axiom::equivalent_classes(classes()).unwrap(),
        Axiom::disjoint_classes(classes()).unwrap(),
        Axiom::disjoint_union(iri(count), classes()).unwrap(),
        Axiom::sub_object_property_of(
            SubObjectPropertyExpression::Chain(ObjectPropertyChain::try_new(properties()).unwrap()),
            ObjectPropertyExpression::named(iri(count)),
        ),
        Axiom::equivalent_object_properties(properties()).unwrap(),
        Axiom::disjoint_object_properties(properties()).unwrap(),
        Axiom::equivalent_data_properties(data()).unwrap(),
        Axiom::disjoint_data_properties(data()).unwrap(),
        Axiom::same_individual(individuals()).unwrap(),
        Axiom::different_individuals(individuals()).unwrap(),
    ]
}

#[tokio::test]
async fn writer_caps_all_nary_axioms_at_the_reader_limit() {
    let header = Event::Ontology(OntologyId::anonymous());
    let structure = StructureLimits::new()
        .with_class_operands(size(1024))
        .with_chain_members(size(1024))
        .with_list_operands(size(1024));
    let mut writer = FunctionalWriter::new(Vec::new(), limits()).with_structure_limits(structure);
    writer.write_event(&header).await.unwrap();
    for axiom in axioms(1025) {
        let production = axiom.kind().functional_syntax_production();
        assert!(matches!(
            writer.write_event(&Event::Axiom(Box::new(axiom))).await,
            Err(WriteError::AxiomOperandLimit { production: actual, limit: 1024 })
                if actual == production
        ));
    }
    let expected = axioms(1024)
        .into_iter()
        .map(|axiom| Event::Axiom(Box::new(axiom)))
        .collect::<Vec<_>>();
    for event in &expected {
        writer.write_event(event).await.unwrap();
    }
    writer.write_event(&Event::End).await.unwrap();
    let bytes = writer.into_inner();
    let mut reader = FunctionalReader::new(
        bytes.as_slice(),
        Limits {
            token_bytes: size(128),
            prefixes: 0,
        },
    )
    .with_structure_limits(structure);
    for event in [header].into_iter().chain(expected).chain([Event::End]) {
        assert_eq!(reader.next_event().await.unwrap(), Some(event));
    }
    assert_eq!(reader.next_event().await.unwrap(), None);
}

#[tokio::test]
async fn configured_class_and_chain_limits_match_reader_limits() {
    let header = Event::Ontology(OntologyId::anonymous());
    let mut writer = FunctionalWriter::new(Vec::new(), limits())
        .with_class_operand_limit(size(2))
        .with_property_chain_limit(size(1025));
    writer.write_event(&header).await.unwrap();

    let class_list = axioms(3).into_iter().next().unwrap();
    assert!(matches!(
        writer
            .write_event(&Event::Axiom(Box::new(class_list)))
            .await,
        Err(WriteError::AxiomOperandLimit {
            production: "EquivalentClasses",
            limit: 2
        })
    ));
    let class_list = axioms(2).into_iter().next().unwrap();
    let chain = axioms(1025).into_iter().nth(3).unwrap();
    let expected = [class_list, chain].map(|axiom| Event::Axiom(Box::new(axiom)));
    for event in &expected {
        writer.write_event(event).await.unwrap();
    }
    writer.write_event(&Event::End).await.unwrap();

    let bytes = writer.into_inner();
    let mut reader = FunctionalReader::new(
        bytes.as_slice(),
        Limits {
            token_bytes: size(128),
            prefixes: 0,
        },
    )
    .with_class_operand_limit(size(2))
    .with_property_chain_limit(size(1025));
    for event in [header].into_iter().chain(expected).chain([Event::End]) {
        assert_eq!(reader.next_event().await.unwrap(), Some(event));
    }
    assert_eq!(reader.next_event().await.unwrap(), None);
}
