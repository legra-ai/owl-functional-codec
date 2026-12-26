//! Documents made to exhaust or confuse the reader end in a typed error.

mod support;

use owl_functional_codec::{Event, Limits, StructureLimits};
use support::{EVERYTHING, Outcome, same_outcome, size};

const HEAD: &str = "Prefix(:=<urn:e:>) Ontology(\n";

fn limits() -> Limits {
    Limits {
        token_bytes: size(256),
        prefixes: 40,
    }
}

async fn read(document: impl AsRef<[u8]>) -> Outcome {
    same_outcome(document.as_ref(), limits(), |reader| reader).await
}

async fn error(document: impl AsRef<[u8]>) -> String {
    read(document).await.failure.expect("an error").0
}

#[tokio::test]
async fn nesting_is_limited() {
    for (open, limit) in [
        ("SubClassOf(:A ObjectComplementOf(", "ClassExpressionLimit"),
        ("SubClassOf(:A ObjectUnionOf(:B ", "ClassExpressionLimit"),
        (
            "SubClassOf(:A DataSomeValuesFrom(:d DataComplementOf(",
            "ClassExpressionLimit",
        ),
        ("DataPropertyRange(:d DataComplementOf(", "DataRangeLimit"),
        ("SubClassOf(Annotation(", "AnnotationLimit"),
        ("Annotation(", "AnnotationLimit"),
    ] {
        // The last constructor is repeated.
        let inner = open.trim_end_matches(":B ").trim_end_matches('(');
        let start = inner.rfind(['(', ' ']).map_or(0, |at| at + 1);
        let document = format!("{HEAD}{open}{}", open[start..].repeat(100_000));
        let seen = error(document).await;
        assert!(seen.starts_with(limit), "{seen} for {open}");
        assert!(seen.contains("nesting levels"), "{seen}");
    }
}

#[tokio::test]
async fn lists_are_limited() {
    let most = size(4096);
    let structure = StructureLimits::new()
        .with_class_operands(most)
        .with_chain_members(most)
        .with_list_operands(most)
        .with_expression_nodes(most)
        .with_annotation_nodes(most);
    let many = ":a ".repeat(5000);
    let literals = "\"\" ".repeat(5000);
    for (open, limit) in [
        (format!("EquivalentClasses({many}"), "ClassOperandLimit"),
        (format!("DisjointUnion({many}"), "ClassOperandLimit"),
        (
            format!("SubClassOf(:a ObjectOneOf({many}"),
            "ClassExpressionLimit",
        ),
        (
            format!("SubClassOf(:a ObjectUnionOf({many}"),
            "ClassExpressionLimit",
        ),
        (
            format!("SubClassOf(:a DataSomeValuesFrom({many}"),
            "ClassExpressionLimit",
        ),
        (
            format!("DatatypeDefinition(:a DataOneOf({literals}"),
            "DataRangeLimit",
        ),
        (
            format!("SubObjectPropertyOf(ObjectPropertyChain({many}"),
            "PropertyChainLimit",
        ),
        (
            format!("DisjointObjectProperties({many}"),
            "ObjectPropertyOperandLimit",
        ),
        (
            format!("DisjointDataProperties({many}"),
            "DataPropertyOperandLimit",
        ),
        (format!("SameIndividual({many}"), "IndividualOperandLimit"),
        (format!("HasKey(:a (:p) ({many}"), "KeyOperandLimit"),
        (
            format!("SubClassOf({}", "Annotation(:a :a) ".repeat(5000)),
            "AnnotationLimit",
        ),
    ] {
        let document = format!("{HEAD}{open}");
        let seen = same_outcome(document.as_bytes(), limits(), |reader| {
            reader.with_structure_limits(structure)
        })
        .await;
        let (seen, _) = seen.failure.expect("an error");
        assert!(seen.starts_with(limit), "{seen}");
    }
}

#[tokio::test]
async fn long_tokens_are_limited() {
    let long = "x".repeat(100_000);
    for token in [
        format!("<{long}"),
        format!("\"{long}"),
        format!("\"{}", "\\\"".repeat(50_000)),
        format!("#{long}"),
        long.clone(),
        format!(":{long}"),
        format!("_:{long}"),
        format!("_:a{}", ".".repeat(100_000)),
        format!("{long}:"),
    ] {
        let seen = error(format!("{HEAD}ClassAssertion(:A {token}")).await;
        assert_eq!(seen, "TokenLimit { limit: 256 }", "{}", &token[..9]);
    }
    // A long number is a token like any other.
    let digits = "9".repeat(100_000);
    let seen = error(format!("{HEAD}SubClassOf(:A ObjectMinCardinality({digits}")).await;
    assert_eq!(seen, "TokenLimit { limit: 256 }");
}

#[tokio::test]
async fn names_in_a_document_of_many_prefixes_expand_alike() {
    let declare: String = (0..41)
        .map(|index| format!("Prefix(p{index}:=<urn:{index}:>)\n"))
        .collect();
    let seen = error(&declare).await;
    assert_eq!(seen, "PrefixLimit { limit: 40 }");
    // The table changes to hashed lookup on the way to the limit.
    for count in [27, 28, 29, 30, 40] {
        let end = declare.match_indices('\n').nth(count - 1).unwrap().0;
        let uses: String = (0..count)
            .map(|index| format!("SubClassOf(p{index}:a owl:Thing)"))
            .collect();
        let seen = read(format!("{} Ontology({uses})", &declare[..end])).await;
        assert_eq!(seen.failure, None);
        for index in 0..count {
            let axiom = format!("{:?}", seen.events[count + 1 + index]);
            assert!(axiom.contains(&format!("path: \"{index}:a\"")), "{axiom}");
        }
        let seen = error(format!("{} Ontology(zz:a)", &declare[..end])).await;
        assert_eq!(seen, "UnknownPrefix(\"zz\")");
    }
}

#[tokio::test]
async fn an_event_is_limited_after_expansion() {
    let namespace = format!("urn:{}:", "n".repeat(200));
    let head = format!("Prefix(:=<{namespace}>) Ontology(\n");
    // Each name takes 206 bytes and the structure around it, 256.
    let fits = "SubClassOf(:a :b)";
    for (axiom, reads) in [
        (fits.to_owned(), true),
        ("SubClassOf(:a ObjectOneOf(:b :c :d :e))".to_owned(), false),
        (
            "SubClassOf(:a ObjectUnionOf(:b :c :d :e))".to_owned(),
            false,
        ),
        ("ClassAssertion(:a _:b)".to_owned(), true),
        ("SameIndividual(:a :b :c :d :e :f)".to_owned(), false),
        ("HasKey(:a (:b :c) (:d :e))".to_owned(), false),
        (
            "SubClassOf(Annotation(:a :b) Annotation(:a :b) :c :d)".to_owned(),
            false,
        ),
        (
            format!("DatatypeDefinition(:a DataOneOf({}))", "\"\" ".repeat(20)),
            false,
        ),
        (
            format!(
                "SubClassOf(:a {}:b{})",
                "ObjectComplementOf(".repeat(20),
                ")".repeat(20)
            ),
            false,
        ),
    ] {
        // Every event has the limit to itself.
        let document = format!("{head}{}\n{axiom})", fits.repeat(50));
        let seen = same_outcome(document.as_bytes(), limits(), |reader| {
            reader.with_event_bytes_limit(size(1900))
        })
        .await;
        let failure = seen.failure.map(|(error, _)| error);
        let expected = (!reads).then(|| "EventLimit { limit: 1900 }".to_owned());
        assert_eq!(failure, expected, "{axiom}");
    }
}

#[tokio::test]
async fn a_nested_data_range_of_several_properties_keeps_its_shape() {
    let nested = format!("{}:D{}", "DataComplementOf(".repeat(60), ")".repeat(60));
    let document = format!("{HEAD}SubClassOf(:A DataSomeValuesFrom(:d :e {nested})))");
    let seen = read(document).await;
    assert_eq!(seen.failure, None);
    let text = format!("{:?}", seen.events[2]);
    assert_eq!(text.matches("DataComplementOf").count(), 60);
    assert!(text.contains("NaryDatatype"));
}

#[tokio::test]
async fn a_document_cut_off_anywhere_is_an_error() {
    let whole = read(EVERYTHING).await;
    assert_eq!(whole.failure, None);
    assert_eq!(whole.events.last(), Some(&Event::End));
    let end = EVERYTHING.rfind(')').unwrap();
    for length in 0..EVERYTHING.len() {
        let seen = read(&EVERYTHING.as_bytes()[..length]).await;
        // Only a comment may be missing after the last parenthesis.
        assert_eq!(seen.failure.is_none(), length > end, "{length}");
        assert_eq!(seen.events, whole.events[..seen.events.len()], "{length}");
    }
}

/// A fixed sequence of pseudo-random numbers (xorshift64).
struct Numbers(u64);

impl Numbers {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % limit as u64).unwrap()
    }
}

#[tokio::test]
async fn mutated_documents_never_panic_and_fail_alike_in_all_reads() {
    const BYTES: &[u8] = b"()<>\"\\#:_=^@.-+ \n\r\taZ09\0\x7f\x80\xc3\xa9\xe2\xf0\xff";
    let mut numbers = Numbers(0x9e37_79b9_7f4a_7c15);
    let mut failed = 0;
    for _ in 0..1500 {
        let mut document = EVERYTHING.as_bytes().to_vec();
        for _ in 0..=numbers.below(3) {
            let at = numbers.below(document.len());
            let byte = BYTES[numbers.below(BYTES.len())];
            match numbers.below(4) {
                0 => document[at] = byte,
                1 => document.insert(at, byte),
                2 => drop(document.remove(at)),
                _ => {
                    let end = (at + numbers.below(60)).min(document.len());
                    let piece = document[at..end].to_vec();
                    let to = numbers.below(document.len());
                    document.splice(to..to, piece);
                }
            }
        }
        failed += usize::from(read(document).await.failure.is_some());
    }
    assert!(failed > 750, "{failed}");
}
