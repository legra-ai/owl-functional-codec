use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
use owl_structural_model::{Axiom, ClassExpression, OntologyId};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn prefix(name: &str, namespace: &str) -> Event {
    Event::Prefix {
        name: name.to_owned(),
        namespace: iri(namespace),
    }
}

fn sub_class(sub: &str, sup: &str) -> Event {
    Event::Axiom(Box::new(Axiom::sub_class_of(
        ClassExpression::named(iri(sub)),
        ClassExpression::named(iri(sup)),
    )))
}

async fn write(events: &[Event]) -> String {
    let limits = WriteLimits {
        event_bytes: NonZeroUsize::new(512).unwrap(),
        prefixes: 4,
    };
    let mut writer = FunctionalWriter::new(Vec::new(), limits);
    for event in events {
        writer.write_event(event).await.unwrap();
    }
    String::from_utf8(writer.into_inner()).unwrap()
}

async fn read(source: &str) -> Result<Vec<Event>, ReadError> {
    let limits = Limits {
        token_bytes: NonZeroUsize::new(256).unwrap(),
        prefixes: 4,
    };
    let mut reader = FunctionalReader::new(source.as_bytes(), limits);
    let mut events = Vec::new();
    while let Some(event) = reader.next_event().await? {
        events.push(event);
    }
    Ok(events)
}

#[tokio::test]
async fn writer_abbreviates_with_the_longest_declared_namespace_and_round_trips() {
    let events = vec![
        prefix("ex", "http://example.org/"),
        prefix("voc", "http://example.org/vocab#"),
        Event::Ontology(OntologyId::named(iri("http://example.org/onto"))),
        sub_class("http://example.org/vocab#Cat", "http://example.org/Animal"),
        Event::End,
    ];
    let text = write(&events).await;
    assert_eq!(
        text,
        "Prefix(ex:=<http://example.org/>)\nPrefix(voc:=<http://example.org/vocab#>)\n\
         Ontology(<http://example.org/onto>\nSubClassOf(voc:Cat ex:Animal)\n)\n"
    );
    assert_eq!(read(&text).await.unwrap(), events);
}

/// The addresses of the ontology and its imports are names of documents, not
/// of what the ontology is about.
#[tokio::test]
async fn writer_keeps_addresses_whole() {
    let id = OntologyId::versioned(iri("urn:e:o"), iri("urn:e:v"));
    let events = vec![
        prefix("e", "urn:e:"),
        Event::Ontology(id),
        Event::Import(iri("urn:e:i")),
        sub_class("urn:e:A", "urn:e:B"),
        Event::End,
    ];
    let text = write(&events).await;
    assert_eq!(
        text,
        "Prefix(e:=<urn:e:>)\nOntology(<urn:e:o> <urn:e:v>\nImport(<urn:e:i>)\n\
         SubClassOf(e:A e:B)\n)\n"
    );
    assert_eq!(read(&text).await.unwrap(), events);
}

/// A prefix that fits only the addresses gives no name to anything. The writer
/// does not judge that: it declares what it is given, and nothing more.
#[tokio::test]
async fn a_prefix_for_addresses_alone_is_used_nowhere() {
    let id = OntologyId::versioned(iri("urn:address:o"), iri("urn:address:v"));
    let rest = [
        Event::Ontology(id),
        Event::Import(iri("urn:address:i")),
        sub_class("urn:e:A", "urn:e:B"),
        Event::End,
    ];
    let without = write(&rest).await;
    let mut events = vec![prefix("address", "urn:address:")];
    events.extend(rest);
    let with = write(&events).await;
    let declaration = "Prefix(address:=<urn:address:>)\n";
    assert_eq!(with, format!("{declaration}{without}"));
}

#[tokio::test]
async fn writer_falls_back_to_full_iris_when_no_prefixed_name_is_valid() {
    let events = vec![
        prefix("ex", "http://example.org/"),
        Event::Ontology(OntologyId::anonymous()),
        // Not a SPARQL 1.0 PN_LOCAL: '/', trailing '.', '%' escapes, empty local.
        sub_class("http://example.org/a/b", "http://example.org/end."),
        sub_class("http://example.org/%41", "http://example.org/"),
        // No declared namespace for the first; the second is predefined.
        sub_class("urn:x:C", "http://www.w3.org/2002/07/owl#Thing"),
        Event::End,
    ];
    let text = write(&events).await;
    assert_eq!(
        text,
        "Prefix(ex:=<http://example.org/>)\nOntology(\n\
         SubClassOf(<http://example.org/a/b> <http://example.org/end.>)\n\
         SubClassOf(<http://example.org/%41> <http://example.org/>)\n\
         SubClassOf(<urn:x:C> owl:Thing)\n)\n"
    );
    assert_eq!(read(&text).await.unwrap(), events);
}

/// OWL 2 Structural Specification §3.7: a document can use the four standard
/// prefixes, and must not declare them.
#[tokio::test]
async fn writer_uses_the_standard_prefixes_without_declaring_them() {
    let events = vec![
        Event::Ontology(OntologyId::anonymous()),
        sub_class("urn:x:C", "http://www.w3.org/2002/07/owl#Thing"),
        sub_class(
            "http://www.w3.org/2000/01/rdf-schema#Resource",
            "http://www.w3.org/1999/02/22-rdf-syntax-ns#List",
        ),
        sub_class("urn:x:D", "http://www.w3.org/2001/XMLSchema#string"),
        Event::End,
    ];
    let text = write(&events).await;
    assert_eq!(
        text,
        "Ontology(\nSubClassOf(<urn:x:C> owl:Thing)\n\
         SubClassOf(rdfs:Resource rdf:List)\nSubClassOf(<urn:x:D> xsd:string)\n)\n"
    );
    assert_eq!(read(&text).await.unwrap(), events);
}

#[tokio::test]
async fn standard_prefixes_do_not_count_against_the_prefix_limit() {
    let mut events: Vec<_> = (0..4)
        .map(|index| prefix(&format!("p{index}"), &format!("urn:p{index}:")))
        .collect();
    events.push(Event::Ontology(OntologyId::anonymous()));
    events.push(sub_class("urn:p3:C", "http://www.w3.org/2002/07/owl#Thing"));
    events.push(Event::End);
    let text = write(&events).await;
    assert!(text.contains("SubClassOf(p3:C owl:Thing)"), "{text}");
    assert_eq!(read(&text).await.unwrap(), events);
}

#[tokio::test]
async fn a_longer_declared_namespace_wins_over_a_standard_prefix() {
    let events = vec![
        prefix("thing", "http://www.w3.org/2002/07/owl#Th"),
        Event::Ontology(OntologyId::anonymous()),
        sub_class(
            "http://www.w3.org/2002/07/owl#Nothing",
            "http://www.w3.org/2002/07/owl#Thing",
        ),
        Event::End,
    ];
    let text = write(&events).await;
    assert!(text.contains("SubClassOf(owl:Nothing thing:ing)"), "{text}");
    assert_eq!(read(&text).await.unwrap(), events);
}

#[tokio::test]
async fn prefix_declarations_are_written_in_full() {
    let events = vec![
        prefix("ex", "http://example.org/"),
        prefix("sub", "http://example.org/sub/"),
        Event::Ontology(OntologyId::anonymous()),
        Event::End,
    ];
    let text = write(&events).await;
    assert!(text.contains("Prefix(sub:=<http://example.org/sub/>)"));
}

#[tokio::test]
async fn reader_expands_declared_default_and_standard_prefixes() {
    let source = "Prefix(:=<urn:v:>)\nPrefix(ex:=<http://example.org/>)\n\
                  Ontology(\nSubClassOf(:A1.b ex:9lives)\nSubClassOf(ex:_x owl:Thing)\n)";
    let events = read(source).await.unwrap();
    assert_eq!(
        events[3],
        sub_class("urn:v:A1.b", "http://example.org/9lives")
    );
    assert_eq!(
        events[4],
        sub_class(
            "http://example.org/_x",
            "http://www.w3.org/2002/07/owl#Thing"
        )
    );
}

#[tokio::test]
async fn reader_rejects_sparql_1_1_local_names_and_unknown_prefixes() {
    for local in [r"ex:a\.b", "ex:a%41", "ex:a:b", "ex:-a", "ex:a."] {
        let source = format!("Prefix(ex:=<urn:x:>)\nOntology(\nSubClassOf({local} ex:B)\n)");
        assert!(
            matches!(
                read(&source).await,
                Err(ReadError::Syntax("SPARQL 1.0 abbreviated IRI"))
            ),
            "{local}"
        );
    }
    assert!(matches!(
        read("Ontology(\nSubClassOf(nope:A nope:B)\n)").await,
        Err(ReadError::UnknownPrefix(prefix)) if prefix == "nope"
    ));
}
