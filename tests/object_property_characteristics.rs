use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
use owl_structural_model::{Axiom, ObjectPropertyExpression, OntologyId};

type Builder = fn(ObjectPropertyExpression) -> Axiom;

const CHARACTERISTICS: [(&str, Builder); 7] = [
    (
        "FunctionalObjectProperty",
        Axiom::functional_object_property,
    ),
    (
        "InverseFunctionalObjectProperty",
        Axiom::inverse_functional_object_property,
    ),
    ("ReflexiveObjectProperty", Axiom::reflexive_object_property),
    (
        "IrreflexiveObjectProperty",
        Axiom::irreflexive_object_property,
    ),
    ("SymmetricObjectProperty", Axiom::symmetric_object_property),
    (
        "AsymmetricObjectProperty",
        Axiom::asymmetric_object_property,
    ),
    (
        "TransitiveObjectProperty",
        Axiom::transitive_object_property,
    ),
];

fn size(n: usize) -> NonZeroUsize {
    NonZeroUsize::new(n).unwrap()
}

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn limits() -> Limits {
    Limits {
        token_bytes: size(128),
        prefixes: 1,
    }
}

#[tokio::test]
async fn reads_named_and_inverse_properties_for_all_characteristics() {
    for (keyword, build) in CHARACTERISTICS {
        let input = format!(
            "Prefix(p:=<urn:prop:>) Ontology({keyword}(p:first) {keyword}(ObjectInverseOf(p:second)))"
        );
        let mut reader = FunctionalReader::new(input.as_bytes(), limits());
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Prefix { .. })
        ));
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        for property in [
            ObjectPropertyExpression::named(iri("urn:prop:first")),
            ObjectPropertyExpression::inverse_of(iri("urn:prop:second")),
        ] {
            assert_eq!(
                reader.next_event().await.unwrap(),
                Some(Event::Axiom(Box::new(build(property)))),
                "{keyword}"
            );
        }
        assert_eq!(reader.next_event().await.unwrap(), Some(Event::End));
    }
}

#[tokio::test]
async fn writes_named_and_inverse_properties_for_all_characteristics() {
    let mut events = vec![Event::Ontology(OntologyId::anonymous())];
    for (_, build) in CHARACTERISTICS {
        for property in [
            ObjectPropertyExpression::named(iri("urn:first")),
            ObjectPropertyExpression::inverse_of(iri("urn:second")),
        ] {
            events.push(Event::Axiom(Box::new(build(property))));
        }
    }
    events.push(Event::End);

    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(256),
            prefixes: 0,
        },
    );
    for event in &events {
        writer.write_event(event).await.unwrap();
    }
    let output = writer.into_inner();
    let text = std::str::from_utf8(&output).unwrap();
    for (keyword, _) in CHARACTERISTICS {
        assert!(text.contains(&format!("{keyword}(<urn:first>)\n")));
        assert!(text.contains(&format!("{keyword}(ObjectInverseOf(<urn:second>))\n")));
    }
    let mut reader = FunctionalReader::new(output.as_slice(), limits());
    for event in events {
        assert_eq!(reader.next_event().await.unwrap(), Some(event));
    }
}

#[tokio::test]
async fn characteristic_and_inverse_arity_fail_before_the_axiom_event() {
    for operand in [
        "",
        "<urn:first> <urn:second>",
        "ObjectInverseOf()",
        "ObjectInverseOf(<urn:first> <urn:second>)",
        "ObjectInverseOf(ObjectInverseOf(<urn:first>))",
    ] {
        let input = format!("Ontology(FunctionalObjectProperty({operand}))");
        let mut reader = FunctionalReader::new(input.as_bytes(), limits());
        assert!(matches!(
            reader.next_event().await.unwrap(),
            Some(Event::Ontology(_))
        ));
        assert!(
            matches!(reader.next_event().await, Err(ReadError::Syntax(_))),
            "{operand}"
        );
        assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
    }
}
