//! Axioms that are too long for a line are opened by fixed rules.

mod support;

use owl_functional_codec::{Event, FunctionalWriter, Limits, WriteError, WriteLimits};
use support::{EVERYTHING, outcome, reader, size};

/// The declarations and the header of the documents here.
const TOP: &str = "Prefix(ex:=<https://example.com/shop#>)
Prefix(skos:=<http://www.w3.org/2004/02/skos/core#>)
Prefix(dcterms:=<http://purl.org/dc/terms/>)
Ontology(
";

async fn events(document: &str) -> Vec<Event> {
    let limits = Limits {
        token_bytes: size(1 << 20),
        prefixes: 8,
    };
    let outcome = outcome(reader(document.as_bytes(), usize::MAX, limits)).await;
    assert_eq!(outcome.failure, None, "{document}");
    outcome.events
}

async fn try_write(
    events: &[Event],
    width: Option<usize>,
    event_bytes: usize,
) -> Result<String, WriteError> {
    let limits = WriteLimits {
        event_bytes: size(event_bytes),
        prefixes: 8,
    };
    let mut writer = FunctionalWriter::new(Vec::new(), limits);
    if let Some(width) = width {
        writer = writer.with_line_width(size(width));
    }
    for event in events {
        // The writer declares no standard prefix.
        if !matches!(event, Event::Prefix { name, .. } if name == "owl") {
            writer.write_event(event).await?;
        }
    }
    Ok(String::from_utf8(writer.into_inner()).unwrap())
}

async fn write(events: &[Event], width: Option<usize>) -> String {
    try_write(events, width, 1 << 26).await.unwrap()
}

/// The axioms of `body` in lines of at most `width` characters. They read back
/// the same, and writing them again changes nothing.
async fn opened(body: &str, width: usize) -> String {
    let source = events(&format!("{TOP}{body})\n")).await;
    let text = write(&source, Some(width)).await;
    let again = events(&text).await;
    assert_eq!(again, source, "{text}");
    assert_eq!(write(&again, Some(width)).await, text);
    // Only white space differs.
    let line = write(&source, None).await;
    let solid = |text: &str| text.split_whitespace().collect::<String>();
    let bare = |text: &str| solid(text).replace(['(', ')'], "|");
    assert_eq!(bare(&text), bare(&line));
    let body = text.strip_prefix(TOP).unwrap();
    body.strip_suffix(")\n").unwrap().to_owned()
}

#[tokio::test]
async fn a_nested_axiom_is_opened_where_it_does_not_fit() {
    let axiom = "SubClassOf(
    ex:Teapot
    ObjectIntersectionOf(
        ex:Pot
        ObjectSomeValuesFrom(ex:hasPart
            ObjectIntersectionOf(
                ex:Spout
                ObjectSomeValuesFrom(ex:madeOf ex:Clay)
                ObjectSomeValuesFrom(ex:connectedTo ex:TeapotBody)
            )
        )
        ObjectExactCardinality(1 ex:hasPart ex:Lid)
    )
)
";
    assert_eq!(opened(axiom, 120).await, axiom);
}

#[tokio::test]
async fn a_part_that_fits_stays_on_its_line() {
    let axiom = "EquivalentClasses(
    ex:TeaDrinker
    ex:PersonWhoDrinksTea
    ObjectIntersectionOf(ex:Person ObjectSomeValuesFrom(ex:drinks ObjectUnionOf(ex:BlackTea ex:GreenTea ex:WhiteTea)))
)
";
    assert_eq!(opened(axiom, 120).await, axiom);
}

#[tokio::test]
async fn annotations_come_on_lines_of_their_own() {
    let axiom = "SubClassOf(
    Annotation(rdfs:comment \"Agreed with the shop on 3 March.\")
    Annotation(dcterms:source <https://example.com/shop/rules>)
    ex:Teapot
    ObjectSomeValuesFrom(ex:hasPart ex:Lid)
)
Declaration(
    Annotation(rdfs:comment \"Agreed with the shop on 3 March, and again on 4 May.\")
    Annotation(
        Annotation(dcterms:source <https://example.com/shop/rules>)
        rdfs:comment \"Not to be mistaken for a kettle, which is for water only and has no strainer.\"
    )
    Class(ex:Teapot)
)
";
    assert_eq!(opened(axiom, 120).await, axiom);
}

#[tokio::test]
async fn a_long_text_stays_with_its_property_and_subject() {
    let axioms = "AnnotationAssertion(skos:definition ex:Teapot \"A pot with a spout, a lid and a handle, in which tea is brewed and from which it is poured into cups.\"@en)
AnnotationAssertion(
    Annotation(dcterms:source <https://example.com/shop/glossary>)
    skos:definition ex:Teapot \"A pot with a spout, a lid and a handle, in which tea is brewed and from which it is poured into cups.\"@en
)
";
    assert_eq!(opened(axioms, 120).await, axioms);
}

#[tokio::test]
async fn the_limit_is_exact_and_counts_characters() {
    // Each character of the second name takes several bytes.
    for letter in ["x", "é", "茶", "🫖"] {
        let name = |length: usize| format!("ex:{}", letter.repeat(length));
        // The local part of a name cannot have an emoji.
        let (one, other) = if letter == "🫖" {
            let text = |length: usize| format!("DataHasValue(ex:p \"{}\")", letter.repeat(length));
            (text(82), text(83))
        } else {
            (name(100), name(101))
        };
        let fits = format!("SubClassOf(ex:A {one})\n");
        assert_eq!(fits.trim_end().chars().count(), 120, "{letter}");
        assert_eq!(opened(&fits, 120).await, fits);
        let longer = format!("SubClassOf(ex:A {other})\n");
        let expected = format!("SubClassOf(\n    ex:A\n    {other}\n)\n");
        assert_eq!(opened(&longer, 120).await, expected);
    }
}

#[tokio::test]
async fn the_indentation_counts() {
    // The operand has 26 characters, and 30 with its indentation.
    let axiom = "SubClassOf(ex:A ObjectUnionOf(ex:Bb ex:Cc))\n";
    let fits = "SubClassOf(\n    ex:A\n    ObjectUnionOf(ex:Bb ex:Cc)\n)\n";
    assert_eq!(opened(axiom, 30).await, fits);
    let narrow =
        "SubClassOf(\n    ex:A\n    ObjectUnionOf(\n        ex:Bb\n        ex:Cc\n    )\n)\n";
    assert_eq!(opened(axiom, 29).await, narrow);
}

#[tokio::test]
async fn a_text_with_line_breaks_does_not_fit() {
    let axioms = "SubClassOf(ex:A DataHasValue(ex:p \"a\n)b\"))
AnnotationAssertion(rdfs:comment ex:A \"a\nb\")
";
    let expected = "SubClassOf(
    ex:A
    DataHasValue(ex:p
        \"a\n)b\"
    )
)
AnnotationAssertion(rdfs:comment ex:A \"a\nb\")
";
    assert_eq!(opened(axioms, 120).await, expected);
}

#[tokio::test]
async fn what_belongs_together_is_not_divided() {
    let axioms = "SubClassOf(ex:A ObjectMinCardinality(2 ObjectInverseOf(ex:p) ex:B))
SubClassOf(ex:A ObjectMinCardinality(2 ex:p))
SubClassOf(ex:A DataAllValuesFrom(ex:p ex:q ex:D))
DataPropertyRange(ex:p DatatypeRestriction(xsd:integer xsd:minInclusive \"1\"^^xsd:integer xsd:maxInclusive \"9\"^^xsd:integer))
HasKey(ex:A (ex:p ObjectInverseOf(ex:q)) ())
Declaration(Class(ex:A))
";
    let expected = "SubClassOf(
    ex:A
    ObjectMinCardinality(2 ObjectInverseOf(ex:p)
        ex:B
    )
)
SubClassOf(
    ex:A
    ObjectMinCardinality(2 ex:p)
)
SubClassOf(
    ex:A
    DataAllValuesFrom(ex:p
        ex:q
        ex:D
    )
)
DataPropertyRange(
    ex:p
    DatatypeRestriction(
        xsd:integer
        xsd:minInclusive \"1\"^^xsd:integer
        xsd:maxInclusive \"9\"^^xsd:integer
    )
)
HasKey(
    ex:A
    (
        ex:p
        ObjectInverseOf(ex:q)
    )
    ()
)
Declaration(Class(ex:A))
";
    assert_eq!(opened(axioms, 10).await, expected);
}

#[tokio::test]
async fn brackets_and_quotes_in_names_and_texts_are_no_structure() {
    let axiom =
        "EquivalentClasses(<https://example.com/a(b> DataHasValue(ex:p \"( \\\" \\\\\") ex:C)\n";
    let expected = "EquivalentClasses(
    <https://example.com/a(b>
    DataHasValue(ex:p \"( \\\" \\\\\")
    ex:C
)
";
    assert_eq!(opened(axiom, 40).await, expected);
}

#[tokio::test]
async fn every_construct_reads_back_in_every_width() {
    let source = events(EVERYTHING).await;
    let line = write(&source, None).await;
    let expected = events(&line).await;
    for width in 1..130 {
        let text = write(&source, Some(width)).await;
        let again = events(&text).await;
        assert_eq!(again, expected, "{width}: {text}");
        assert_eq!(write(&again, Some(width)).await, text);
        // Every line that is too long is one that cannot be divided.
        assert_eq!(write(&again, None).await, line);
    }
}

#[tokio::test]
async fn deep_and_wide_axioms_are_opened() {
    let depth = 60;
    let deep = format!(
        "SubClassOf(ex:A {}ex:B{})\n",
        "ObjectSomeValuesFrom(ex:p ".repeat(depth),
        ")".repeat(depth)
    );
    let text = opened(&deep, 120).await;
    // The innermost parts fit on one line until the indentation is as wide.
    assert!(text.lines().count() > depth);
    assert!(text.contains(&format!("\n{}ex:B\n", " ".repeat(4 * (depth + 1)))));

    // Text is compared here: comparing so many operands is slow.
    let names = (0..20_000).map(|index| format!("ex:C{index}"));
    let names = names.collect::<Vec<_>>();
    let line = format!("{TOP}DisjointClasses({})\n)\n", names.join(" "));
    let text = write(&events(&line).await, Some(120)).await;
    let expected = names.join("\n    ");
    assert!(text == format!("{TOP}DisjointClasses(\n    {expected}\n)\n)\n"));
    assert!(write(&events(&text).await, None).await == line);
}

#[tokio::test]
async fn the_spaces_count_for_the_event_limit() {
    let text = "SubClassOf(\n    ex:A\n    ex:B\n)\n";
    assert_eq!(text.len(), 32);
    let source = events("Prefix(ex:=<urn:e:>) Ontology(SubClassOf(ex:A ex:B))").await;
    let text = format!("Prefix(ex:=<urn:e:>)\nOntology(\n{text})\n");
    assert_eq!(try_write(&source, Some(9), 32).await.unwrap(), text);
    let error = try_write(&source, Some(9), 31).await;
    assert!(matches!(error, Err(WriteError::EventLimit { limit: 31 })));
    // On one line it fits.
    try_write(&source, None, 31).await.unwrap();
}
