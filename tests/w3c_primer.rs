use std::{collections::BTreeMap, io::ErrorKind, num::NonZeroUsize, time::Duration};

use iri_rfc3987::Iri;
use owl_functional_codec::{
    Event, FunctionalReader, FunctionalWriter, Limits, ReadError, WriteLimits,
};
use owl_structural_model::{Axiom, ClassExpression, KeyProperties, OntologyId};
use tokio::{io::AsyncWriteExt, time::timeout};

const PRIMER: &str = include_str!("w3c/primer-section-13.ofn");
const RESERVED_PREFIXES: &str = concat!(
    " Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n",
    " Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n",
);

fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

fn limits() -> Limits {
    Limits {
        token_bytes: size(4096),
        prefixes: 2,
    }
}

fn iri(raw: &str) -> Iri<String> {
    Iri::parse_owned(raw.to_owned()).unwrap()
}

fn normalized() -> String {
    let (before, after) = PRIMER
        .split_once(RESERVED_PREFIXES)
        .expect("pinned declarations");
    [before, after].concat()
}

async fn events(source: &str) -> Vec<Event> {
    let mut reader = FunctionalReader::new(source.as_bytes(), limits());
    let mut parsed = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        parsed.push(event);
    }
    parsed
}

#[tokio::test]
async fn original_primer_redeclares_standard_prefixes_with_their_standard_iris() {
    // OWL 2 Structural Specification §3.7: predefined prefixes may be declared
    // with exactly their standard IRIs.
    let mut reader = FunctionalReader::new(
        PRIMER.as_bytes(),
        Limits {
            prefixes: 2,
            ..limits()
        },
    );
    let mut names = Vec::new();
    let mut total = 0;
    while let Some(event) = reader.next_event().await.unwrap() {
        if let Event::Prefix { name, .. } = &event {
            names.push(name.clone());
        }
        total += 1;
    }
    assert_eq!(names, ["", "otherOnt", "xsd", "owl"]);
    assert_eq!(total, 118);
}

#[tokio::test]
async fn a_standard_prefix_with_another_iri_is_refused_with_a_typed_error() {
    let mut reader =
        FunctionalReader::new(b"Prefix(xsd:=<urn:other#>) Ontology()".as_slice(), limits());
    match reader.next_event().await {
        Err(ReadError::StandardPrefixNamespace { prefix, namespace }) => {
            assert_eq!(prefix, "xsd");
            assert_eq!(namespace, iri("urn:other#"));
        }
        other => panic!("expected StandardPrefixNamespace, got {other:?}"),
    }
    assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
}

#[tokio::test]
async fn normalized_primer_round_trips_complete_structural_event_stream() {
    let parsed = events(&normalized()).await;
    assert_eq!(parsed.len(), 116);
    assert_eq!(
        parsed[2],
        Event::Ontology(OntologyId::named(iri("http://example.com/owl/families")))
    );
    assert_eq!(
        parsed[3],
        Event::Import(iri("http://example.org/otherOntologies/families.owl"))
    );
    assert_eq!(parsed[115], Event::End);

    let mut kinds = BTreeMap::new();
    let mut key = None;
    for event in &parsed[4..115] {
        let Event::Axiom(axiom) = event else {
            panic!("expected an axiom, got {event:?}");
        };
        *kinds
            .entry(axiom.kind().functional_syntax_production())
            .or_insert(0) += 1;
        if matches!(axiom.as_ref(), Axiom::HasKey { .. }) {
            key = Some(axiom.as_ref());
        }
    }
    assert_eq!(
        kinds,
        BTreeMap::from([
            ("AnnotationAssertion", 1),
            ("AsymmetricObjectProperty", 1),
            ("ClassAssertion", 9),
            ("DataPropertyAssertion", 1),
            ("DataPropertyDomain", 1),
            ("DataPropertyRange", 1),
            ("DatatypeDefinition", 4),
            ("Declaration", 44),
            ("DifferentIndividuals", 1),
            ("DisjointClasses", 2),
            ("DisjointObjectProperties", 2),
            ("EquivalentClasses", 12),
            ("EquivalentDataProperties", 1),
            ("EquivalentObjectProperties", 1),
            ("FunctionalDataProperty", 1),
            ("FunctionalObjectProperty", 1),
            ("HasKey", 1),
            ("InverseFunctionalObjectProperty", 1),
            ("InverseObjectProperties", 1),
            ("IrreflexiveObjectProperty", 1),
            ("NegativeDataPropertyAssertion", 1),
            ("NegativeObjectPropertyAssertion", 2),
            ("ObjectPropertyAssertion", 1),
            ("ObjectPropertyDomain", 1),
            ("ObjectPropertyRange", 1),
            ("ReflexiveObjectProperty", 1),
            ("SameIndividual", 3),
            ("SubClassOf", 8),
            ("SubObjectPropertyOf", 4),
            ("SymmetricObjectProperty", 1),
            ("TransitiveObjectProperty", 1),
        ])
    );
    assert_eq!(
        key,
        Some(&Axiom::has_key(
            ClassExpression::named(iri("http://example.com/owl/families/Person")),
            KeyProperties::try_new(vec![], vec![iri("http://example.com/owl/families/hasSSN")])
                .unwrap(),
        ))
    );

    let mut writer = FunctionalWriter::new(
        Vec::new(),
        WriteLimits {
            event_bytes: size(4096),
            prefixes: 2,
        },
    );
    for event in &parsed {
        writer.write_event(event).await.unwrap();
    }
    let bytes = writer.into_inner();
    let serialized = std::str::from_utf8(&bytes).unwrap();
    assert_eq!(events(serialized).await, parsed);
}

#[tokio::test]
async fn first_axiom_is_available_before_input_tail_and_dropping_reader_closes_source() {
    let fixture = normalized();
    let cut = fixture
        .find("   Declaration( NamedIndividual( :Mary ) )")
        .unwrap();
    let (first, withheld) = fixture.split_at(cut);
    let (mut source, sink) = tokio::io::duplex(first.len());
    source.write_all(first.as_bytes()).await.unwrap();
    let mut reader = FunctionalReader::new(sink, limits());
    timeout(Duration::from_secs(3), async {
        for _ in 0..4 {
            reader.next_event().await.unwrap().unwrap();
        }
        let Some(Event::Axiom(axiom)) = reader.next_event().await.unwrap() else {
            panic!("first axiom must be available with the input tail withheld");
        };
        assert_eq!(axiom.kind().functional_syntax_production(), "Declaration");
    })
    .await
    .unwrap();
    drop(reader);
    assert_eq!(
        source
            .write_all(withheld.as_bytes())
            .await
            .unwrap_err()
            .kind(),
        ErrorKind::BrokenPipe
    );
}
