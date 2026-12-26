use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, StructureLimits, WriteLimits,
};
use owl_structural_model::{Axiom, Individual, OntologyId};
use std::num::NonZeroUsize;

#[tokio::test]
async fn preserves_order_and_repeated_named_individuals() {
    let individuals = ["urn:b", "urn:a", "urn:b"]
        .map(|name| Individual::Named(Iri::parse_owned(name.to_owned()).unwrap()));
    let axioms: [Axiom; 2] = [
        Axiom::same_individual(individuals.to_vec()).unwrap(),
        Axiom::different_individuals(individuals.to_vec()).unwrap(),
    ];
    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: NonZeroUsize::new(512).unwrap(),
            prefixes: 0,
        },
    );
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for axiom in axioms {
        writer
            .write_event(&Event::Axiom(Box::new(axiom)))
            .await
            .unwrap();
    }
    writer.write_event(&Event::End).await.unwrap();
    let output = writer.into_inner();
    let text = str::from_utf8(&output).unwrap();
    assert!(text.contains("SameIndividual(<urn:b> <urn:a> <urn:b>)"));
    let mut reader = FunctionalReader::new(
        output.as_slice(),
        Limits {
            token_bytes: NonZeroUsize::new(128).unwrap(),
            prefixes: 0,
        },
    );
    let mut decoded = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        if let Event::Axiom(axiom) = event {
            decoded.push(axiom);
        }
    }
    assert_eq!(decoded.len(), 2);
    for axiom in decoded {
        match *axiom {
            Axiom::SameIndividual {
                individuals: found, ..
            }
            | Axiom::DifferentIndividuals {
                individuals: found, ..
            } => assert_eq!(found.as_slice(), &individuals),
            _ => panic!("wrong axiom"),
        }
    }
}

#[tokio::test]
async fn rejects_under_arity_and_excess_operands() {
    for (count, limited) in [(1, false), (1025, true)] {
        let input = format!(
            "Ontology(DifferentIndividuals({}))",
            "<urn:i> ".repeat(count)
        );
        let mut reader = FunctionalReader::new(
            input.as_bytes(),
            Limits {
                token_bytes: NonZeroUsize::new(128).unwrap(),
                prefixes: 0,
            },
        )
        .with_structure_limits(
            StructureLimits::new().with_list_operands(NonZeroUsize::new(1024).unwrap()),
        );
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        let result = reader.next_event().await;
        if limited {
            assert!(matches!(
                result,
                Err(owl_functional_codec::ReadError::IndividualOperandLimit { limit: 1024 })
            ));
        } else {
            assert!(matches!(
                result,
                Err(owl_functional_codec::ReadError::Syntax(_))
            ));
        }
    }
}
