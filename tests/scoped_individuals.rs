use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteError, WriteLimits,
};
use owl_structural_model::{
    Axiom, BlankNodeId, ClassExpression, Individual, ObjectPropertyExpression, OntologyId,
    OwlLiteral,
};

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}
fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}
fn blank(scope: &str, label: &str) -> Individual {
    Individual::Anonymous(BlankNodeId::try_new(iri(scope), label.to_owned()).unwrap())
}
fn limits() -> WriteLimits {
    WriteLimits {
        event_bytes: size(4096),
        prefixes: 0,
    }
}

fn axioms(scope: &str) -> [Event; 8] {
    let a = blank(scope, "7a.b");
    let b = blank(scope, "é");
    let property = ObjectPropertyExpression::named(iri("urn:p"));
    [
        Axiom::class_assertion(
            ClassExpression::object_has_value(property.clone(), b.clone()),
            a.clone(),
        ),
        Axiom::object_property_assertion(property.clone(), a.clone(), b.clone()),
        Axiom::negative_object_property_assertion(property, b.clone(), a.clone()),
        Axiom::data_property_assertion(iri("urn:d"), a.clone(), OwlLiteral::string("x")),
        Axiom::negative_data_property_assertion(iri("urn:d"), b.clone(), OwlLiteral::string("y")),
        Axiom::same_individual(vec![a.clone(), b.clone(), a.clone()]).unwrap(),
        Axiom::different_individuals(vec![a.clone(), b.clone()]).unwrap(),
        Axiom::sub_class_of(
            ClassExpression::object_one_of(vec![a, b]).unwrap(),
            ClassExpression::named(iri("urn:C")),
        ),
    ]
    .map(|axiom| Event::Axiom(Box::new(axiom)))
}

#[tokio::test]
async fn writer_preserves_document_local_individual_labels() {
    let mut writer = FunctionalWriter::new(Vec::new(), limits());
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    for event in axioms("urn:scope") {
        writer.write_event(&event).await.unwrap();
    }
    writer.write_event(&Event::End).await.unwrap();
    let output = writer.into_inner();
    let text = str::from_utf8(&output).unwrap();
    assert!(text.contains("ClassAssertion(ObjectHasValue(<urn:p> _:é) _:7a.b)"));
    assert!(text.contains("SameIndividual(_:7a.b _:é _:7a.b)"));
    assert!(text.contains("NegativeDataPropertyAssertion(<urn:d> _:é \"y\")"));
    assert!(text.contains("SubClassOf(ObjectOneOf(_:7a.b _:é) <urn:C>)"));
    for scope in ["urn:scope", "urn:independent"] {
        let mut reader = FunctionalReader::new(
            output.as_slice(),
            Limits {
                token_bytes: size(128),
                prefixes: 0,
            },
        )
        .with_blank_node_scope(iri(scope));
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        for event in axioms(scope) {
            assert_eq!(reader.next_event().await.unwrap(), Some(event));
        }
        assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
    }
}

#[tokio::test]
async fn rejects_invalid_or_unscoped_node_ids_before_emitting_axioms() {
    let options = Limits {
        token_bytes: size(128),
        prefixes: 0,
    };
    let mut reader = FunctionalReader::new(
        b"Ontology(<urn:ontology> ClassAssertion(<urn:C> _:a))".as_slice(),
        options,
    );
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert!(matches!(reader.next_event().await,
        Err(ReadError::Unsupported(name)) if name == "anonymous individual requires a document scope"));

    for label in ["_:a.", "_:a:b", "_:%20", "_:"] {
        let source = format!("Ontology(ClassAssertion(<urn:C> {label}))");
        let mut reader = FunctionalReader::new(source.as_bytes(), options)
            .with_blank_node_scope(iri("urn:scope"));
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        assert!(matches!(
            reader.next_event().await,
            Err(ReadError::Syntax("SPARQL 1.0 blank node label"))
        ));
    }
}

#[tokio::test]
async fn writer_refuses_scope_collisions_without_mutating_output_state() {
    let mut writer = FunctionalWriter::new(Vec::new(), limits());
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    let mixed =
        Axiom::same_individual(vec![blank("urn:first", "a"), blank("urn:second", "a")]).unwrap();
    assert!(matches!(
        writer.write_event(&Event::Axiom(Box::new(mixed))).await,
        Err(WriteError::Unsupported(
            "multiple anonymous individual scopes in one document"
        ))
    ));

    let class = ClassExpression::named(iri("urn:C"));
    let event = Event::Axiom(Box::new(Axiom::class_assertion(
        class.clone(),
        blank("urn:second", "a"),
    )));
    writer.write_event(&event).await.unwrap();

    let different_scope = Event::Axiom(Box::new(Axiom::class_assertion(
        class,
        blank("urn:first", "a"),
    )));
    assert!(matches!(
        writer.write_event(&different_scope).await,
        Err(WriteError::Unsupported(
            "multiple anonymous individual scopes in one document"
        ))
    ));

    writer.write_event(&Event::End).await.unwrap();
    assert_eq!(
        writer.into_inner(),
        b"Ontology(\nClassAssertion(<urn:C> _:a)\n)\n"
    );
}

#[tokio::test]
async fn scope_storage_is_subject_to_existing_byte_limits() {
    let scope = format!("urn:{}", "a".repeat(140));
    let options = Limits {
        token_bytes: size(128),
        prefixes: 0,
    };
    let mut reader =
        FunctionalReader::new(b"Ontology(ClassAssertion(<urn:C> _:a))".as_slice(), options)
            .with_blank_node_scope(iri(&scope));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Ontology(_))
    ));
    assert!(matches!(
        reader.next_event().await,
        Err(ReadError::TokenLimit { limit: 128 })
    ));

    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(128),
            prefixes: 0,
        },
    );
    writer
        .write_event(&Event::Ontology(OntologyId::anonymous()))
        .await
        .unwrap();
    let axiom = Axiom::class_assertion(ClassExpression::named(iri("urn:C")), blank(&scope, "a"));
    assert!(matches!(
        writer.write_event(&Event::Axiom(Box::new(axiom))).await,
        Err(WriteError::EventLimit { limit: 128 })
    ));
    writer.write_event(&Event::End).await.unwrap();
    assert_eq!(writer.into_inner(), b"Ontology(\n)\n");
}
