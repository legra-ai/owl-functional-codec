//! Literals with the datatype `rdf:PlainLiteral`: read as the literal that they
//! stand for, and never written.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{Event, FunctionalReader, FunctionalWriter, Limits, WriteLimits};
use owl_structural_model::{Axiom, DataRange, Individual, OwlLiteral, UnaryDataRange};
use rdf_structural_model::{LanguageTag, LiteralFacets, RDF_PLAIN_LITERAL};

fn iri(value: &str) -> Iri<String> {
    Iri::parse_owned(value.to_owned()).unwrap()
}

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn string(text: &str) -> OwlLiteral {
    OwlLiteral::string(text)
}

fn tagged(text: &str, language: &str) -> OwlLiteral {
    let language = LanguageTag::try_new(language.to_owned()).unwrap();
    OwlLiteral::language_tagged(text, language)
}

/// Each text with the literal that it stands for, as it is written.
fn forms() -> [(&'static str, OwlLiteral, &'static str); 9] {
    [
        ("tea@en", tagged("tea", "en"), "\"tea\"@en"),
        ("a@b@en", tagged("a@b", "en"), "\"a@b\"@en"),
        ("pl@fr", tagged("pl", "fr"), "\"pl\"@fr"),
        ("jane@home", tagged("jane", "home"), "\"jane\"@home"),
        ("@en", tagged("", "en"), "\"\"@en"),
        ("tea@", string("tea"), "\"tea\""),
        ("tea", string("tea"), "\"tea\""),
        ("", string(""), "\"\""),
        (
            "jane.doe@example.com",
            string("jane.doe@example.com"),
            "\"jane.doe@example.com\"",
        ),
    ]
}

async fn read(text: &str) -> Vec<Event> {
    let limits = Limits {
        token_bytes: size(256),
        prefixes: 4,
    };
    let mut reader = FunctionalReader::new(text.as_bytes(), limits);
    let mut events = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        events.push(event);
    }
    events
}

async fn write(events: &[Event]) -> String {
    let limits = WriteLimits {
        event_bytes: size(1024),
        prefixes: 4,
    };
    let mut writer = FunctionalWriter::new(Vec::new(), limits);
    for event in events {
        writer.write_event(event).await.unwrap();
    }
    String::from_utf8(writer.into_inner()).unwrap()
}

fn document(axiom: &str) -> String {
    format!("Ontology(<urn:o>\n{axiom}\n)\n")
}

fn value(events: &[Event]) -> &OwlLiteral {
    let literal = events.iter().find_map(|event| match event {
        Event::Axiom(axiom) => match &**axiom {
            Axiom::DataPropertyAssertion { value, .. } => Some(value),
            _ => None,
        },
        _ => None,
    });
    literal.expect("a data property assertion")
}

#[tokio::test]
async fn each_form_is_the_literal_that_it_stands_for() {
    for (lexical, expected, written) in forms() {
        for datatype in [&format!("<{RDF_PLAIN_LITERAL}>"), "rdf:PlainLiteral"] {
            let source = document(&format!(
                "DataPropertyAssertion(<urn:p> <urn:i> \"{lexical}\"^^{datatype})"
            ));
            let events = read(&source).await;
            assert_eq!(value(&events), &expected, "{source}");
            let output = write(&events).await;
            assert!(output.contains(&format!(" {written})")), "{output}");
            assert!(!output.contains("PlainLiteral"), "{output}");
            assert_eq!(read(&output).await, events, "{output}");
        }
    }
}

#[tokio::test]
async fn the_language_tag_keeps_its_spelling() {
    let source = document("DataPropertyAssertion(<urn:p> <urn:i> \"tea@EN-us\"^^rdf:PlainLiteral)");
    let events = read(&source).await;
    let LiteralFacets::Language(language) = value(&events).metadata().facets() else {
        panic!("a language");
    };
    assert_eq!(language.as_str(), "EN-us");
}

/// A program can still make a literal with the datatype.
#[tokio::test]
async fn a_literal_with_the_datatype_is_written_as_what_it_stands_for() {
    for (lexical, expected, _) in forms() {
        let assertion = |value| {
            let axiom = Axiom::data_property_assertion(
                iri("urn:p"),
                Individual::named(iri("urn:i")),
                value,
            );
            Event::Axiom(Box::new(axiom))
        };
        let typed = OwlLiteral::typed(lexical, iri(RDF_PLAIN_LITERAL)).unwrap();
        let mut events = read(&document("")).await;
        events.insert(1, assertion(typed));
        let output = write(&events).await;
        assert!(!output.contains("PlainLiteral"), "{output}");
        events[1] = assertion(expected);
        assert_eq!(read(&output).await, events, "{output}");
    }
}

#[tokio::test]
async fn values_in_other_places_follow_the_same_rule() {
    let source = document(
        "AnnotationAssertion(<urn:a> <urn:s> \"tea@en\"^^rdf:PlainLiteral)\n\
         DatatypeDefinition(<urn:d> DataOneOf(\"tea@en\"^^rdf:PlainLiteral \"tea\"^^rdf:PlainLiteral))",
    );
    let short = document(
        "AnnotationAssertion(<urn:a> <urn:s> \"tea\"@en)\n\
         DatatypeDefinition(<urn:d> DataOneOf(\"tea\"@en \"tea\"))",
    );
    assert_eq!(read(&source).await, read(&short).await);
}

#[tokio::test]
async fn the_datatype_itself_stays() {
    let source = document("DataPropertyRange(<urn:p> rdf:PlainLiteral)");
    let events = read(&source).await;
    let range = UnaryDataRange::try_new(DataRange::datatype(iri(RDF_PLAIN_LITERAL))).unwrap();
    let axiom = Axiom::data_property_range(iri("urn:p"), range);
    assert!(events.contains(&Event::Axiom(Box::new(axiom))));
    assert!(write(&events).await.contains("rdf:PlainLiteral"));
}
