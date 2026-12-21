//! A reader in reused buffers reads exactly as a fresh one does.

use std::num::NonZeroUsize;

use iri_rfc3987::Iri;
use owl_functional_codec::{Event, FunctionalReader, Limits, MemoryBudget, ReaderBuffers};

fn limits() -> Limits {
    Limits {
        token_bytes: NonZeroUsize::new(4096).unwrap(),
        prefixes: 40,
    }
}

fn reader(document: &[u8], buffers: ReaderBuffers) -> FunctionalReader<&[u8]> {
    FunctionalReader::with_buffers(document, limits(), buffers)
}

/// Every event, and how reading ended.
#[derive(Debug, PartialEq)]
struct Seen {
    events: Vec<Event>,
    end: String,
}

async fn drain(mut reader: FunctionalReader<&[u8]>) -> (Seen, ReaderBuffers) {
    let mut events = Vec::new();
    loop {
        match reader.next_event().await {
            Ok(Some(event)) => events.push(event),
            end => {
                let end = format!("{end:?}");
                return (Seen { events, end }, reader.into_buffers());
            }
        }
    }
}

async fn fresh(document: &str) -> Seen {
    drain(reader(document.as_bytes(), ReaderBuffers::new()))
        .await
        .0
}

/// Reads `first` and then `second` in the same buffers; `second` must read
/// as it does in a fresh reader. Returns what both made of it.
async fn second_reads_as_fresh(first: &str, second: &str) -> Seen {
    let (_, buffers) = drain(reader(first.as_bytes(), ReaderBuffers::new())).await;
    let (seen, _) = drain(reader(second.as_bytes(), buffers)).await;
    assert_eq!(seen, fresh(second).await);
    seen
}

const BODY: &str = "Ontology(<urn:o> SubClassOf(:A :B))";

#[tokio::test]
async fn prefixes_do_not_leak() {
    let first = format!("Prefix(:=<urn:one:>) Prefix(x:=<urn:x:>) {BODY}");
    let second = format!("Prefix(:=<urn:two:>) {BODY}");
    let seen = second_reads_as_fresh(&first, &second).await;
    assert_eq!(seen.end, "Ok(None)");
    assert!(!format!("{seen:?}").contains("urn:one:"));
    // A prefix only the first document declared is unknown in the second.
    let seen = second_reads_as_fresh(&first, BODY).await;
    assert!(seen.end.contains("UnknownPrefix"), "{seen:?}");
    // The same declarations again are no duplicates.
    let seen = second_reads_as_fresh(&first, &first).await;
    assert_eq!(seen.end, "Ok(None)");
    // The standard prefixes stay bound, declared again or not.
    let standard = "Prefix(owl:=<http://www.w3.org/2002/07/owl#>) \
                    Ontology(SubClassOf(owl:Thing rdfs:Resource) SubClassOf(xsd:a rdf:b))";
    let seen = second_reads_as_fresh(standard, standard).await;
    assert_eq!(seen.end, "Ok(None)");
}

#[tokio::test]
async fn the_prefix_limit_counts_one_document() {
    let declare = |count: usize| -> String {
        (0..count)
            .map(|index| format!("Prefix(p{index}:=<urn:{index}:>) "))
            .collect()
    };
    for count in [1, 16, 17, 40, 41] {
        let document = format!("{}Ontology()", declare(count));
        let seen = second_reads_as_fresh(&document, &document).await;
        assert_eq!(seen.end == "Ok(None)", count <= 40, "{count}");
    }
}

#[tokio::test]
async fn blank_node_scope_and_limits_do_not_leak() {
    let document = "Ontology(ClassAssertion(<urn:c> _:b))";
    let scoped = |scope: &str, buffers| {
        let scope = Iri::parse_owned(scope.to_owned()).unwrap();
        drain(reader(document.as_bytes(), buffers).with_blank_node_scope(scope))
    };
    let (first, buffers) = scoped("urn:one", ReaderBuffers::new()).await;
    let (second, buffers) = scoped("urn:two", buffers).await;
    assert_eq!(second, scoped("urn:two", ReaderBuffers::new()).await.0);
    assert_ne!(first, second);
    let (seen, _) = drain(reader(document.as_bytes(), buffers)).await;
    assert_eq!(seen, fresh(document).await);
    assert!(seen.end.contains("Err"), "{seen:?}");

    let three = "Ontology(EquivalentClasses(<urn:a> <urn:b> <urn:c>))";
    let two = NonZeroUsize::new(2).unwrap();
    let first = reader(three.as_bytes(), ReaderBuffers::new()).with_class_operand_limit(two);
    let (seen, buffers) = drain(first).await;
    assert!(seen.end.contains("ClassOperandLimit"), "{seen:?}");
    let (seen, _) = drain(reader(three.as_bytes(), buffers)).await;
    assert_eq!(seen.end, "Ok(None)");
}

#[tokio::test]
async fn a_document_that_stopped_anywhere_leaves_nothing_behind() {
    let first = "Prefix(:=<urn:one:>) Prefix(x:=<urn:x:>)\n\
        Ontology(<urn:first> <urn:first:1> Import(<urn:i>) Annotation(rdfs:label \"a\\\"b\"@nl)\n\
        # a comment\n\
        Declaration(Class(:A))\n\
        SubClassOf(Annotation(x:n \"v\"^^x:d) :A ObjectIntersectionOf(:B ObjectUnionOf(:C \
        ObjectMinCardinality(2 ObjectInverseOf(:p) ObjectComplementOf(:D)))))\n\
        HasKey(:A (:p) (:q))\n\
        DataPropertyRange(:q DatatypeRestriction(xsd:integer xsd:minInclusive \"1\"^^xsd:integer)))";
    let second = "Prefix(:=<urn:two:>) Ontology(<urn:second> \
        SubClassOf(:A ObjectUnionOf(:B ObjectMaxCardinality(1 :p))) SubClassOf(:B :C))";
    let expected = fresh(second).await;
    assert_eq!(expected.end, "Ok(None)");
    assert_eq!(fresh(first).await.end, "Ok(None)");
    let budget = MemoryBudget::new(512);
    for length in 0..=first.len() {
        let cut = &first.as_bytes()[..length];
        // Cut off inside every construct, and abandoned after some events.
        let (_, mut buffers) = drain(reader(cut, ReaderBuffers::new())).await;
        for pulls in 0..4 {
            let (seen, used) = drain(reader(second.as_bytes(), buffers)).await;
            assert_eq!(seen, expected, "after {length} bytes, {pulls} pulls");
            let mut abandoned = reader(cut, used).with_memory_budget(budget).unwrap();
            for _ in 0..pulls {
                let _ = abandoned.next_event().await;
            }
            buffers = abandoned.into_buffers();
        }
    }
}

#[tokio::test]
async fn buffers_move_between_budgets() {
    let body: String = (0..2000)
        .map(|index| format!("SubClassOf(:A{index} :B)\n"))
        .collect();
    let document = format!("Prefix(:=<urn:e:>) Ontology(<urn:o>\n{body})");
    let expected = fresh(&document).await;
    let mut buffers = ReaderBuffers::new();
    for bytes in [1 << 20, 512, 4096, 1 << 16, 8192] {
        let reader = reader(document.as_bytes(), buffers)
            .with_memory_budget(MemoryBudget::new(bytes))
            .unwrap();
        let (seen, used) = drain(reader).await;
        assert_eq!(seen, expected, "{bytes}");
        buffers = used;
    }
}

#[tokio::test]
async fn one_set_of_buffers_reads_the_primer_as_fresh_readers_do() {
    let primer = include_str!("w3c/primer-section-13.ofn");
    let expected = fresh(primer).await;
    let mut buffers = ReaderBuffers::new();
    // Every line end is a place where a document may break off.
    for (end, _) in primer.match_indices('\n') {
        let cut = &primer[..=end];
        let (seen, used) = drain(reader(cut.as_bytes(), buffers)).await;
        assert_eq!(seen, fresh(cut).await, "after {end} bytes");
        let (seen, used) = drain(reader(primer.as_bytes(), used)).await;
        assert_eq!(seen, expected, "after {end} bytes");
        buffers = used;
    }
}
