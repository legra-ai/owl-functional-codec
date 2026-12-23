//! Where reading failed, whatever the reads of the source.

mod support;

use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};

use owl_functional_codec::{DocumentPosition, FunctionalReader, Limits, ReadError};
use support::{outcome, same_outcome, size};
use tokio::io::{AsyncRead, AsyncReadExt, ReadBuf};

const HEAD: &str = "Prefix(:=<urn:e:>)\r\nOntology(<urn:o>\n";

fn limits() -> Limits {
    Limits {
        token_bytes: size(700),
        prefixes: 2,
    }
}

/// The error of `marked` without its `§`, which must be where it is placed.
async fn failure_at_mark(marked: &str) -> String {
    let (before, after) = marked.split_once('§').expect("a mark");
    let document = format!("{before}{after}");
    let seen = same_outcome(document.as_bytes(), limits(), |reader| reader).await;
    let (error, position) = seen.failure.expect("an error");
    let expected = DocumentPosition::START.after(before.as_bytes());
    assert_eq!(position, expected, "{error} in {marked}");
    error
}

#[tokio::test]
async fn the_position_is_the_failing_token() {
    let filler = "# é\nAnnotationAssertion(rdfs:label :A \"two\nlines\")\n\
                  SubClassOf(:A ObjectUnionOf(:B\n :C))\n";
    let long = "x".repeat(701);
    for (case, error) in [
        ("§;", "Syntax"),
        ("SubClassOf(:A §)", "Syntax"),
        ("SubClassOf(:A\n :B §:C)", "Syntax"),
        ("SubClassOf(:A\n §x:B)", "UnknownPrefix"),
        ("SubClassOf(:A ObjectUnionOf(:B §))", "Syntax"),
        (
            "SubClassOf(:A\n ObjectSomeValuesFrom(:p §NoSuch(:B)))",
            "Unsupported",
        ),
        (
            "SubClassOf(:A DataSomeValuesFrom(§x:d\n :D))",
            "UnknownPrefix",
        ),
        (
            "SubClassOf(:A DataSomeValuesFrom(:d\n §x:D))",
            "UnknownPrefix",
        ),
        ("SubClassOf(:A DataMinCardinality(\n§-1 :d))", "Syntax"),
        ("EquivalentClasses(:A\n§)", "Syntax"),
        ("ClassAssertion(:A\n §\"i\")", "Syntax"),
        ("AnnotationAssertion(:p :A \"v\"^^\n§x:t)", "UnknownPrefix"),
        (
            "AnnotationAssertion(:p :A \"v\"§@toolonglanguage)",
            "Syntax",
        ),
        ("AnnotationAssertion(:p :A §\"a\nb\\c\")", "Syntax"),
        ("Declaration(§Thing(:A))", "Syntax"),
        ("§NoSuch(:A)", "Unsupported"),
        ("SubClassOf(:A :B)\n§Import(<urn:i>)", "Syntax"),
        ("SubClassOf(:A :B)\n§Annotation(:p :A)", "Syntax"),
        (")\n§)", "Syntax"),
        ("SubClassOf(:A\n§", "Syntax"),
        ("SubClassOf(:A :B)\n\n§", "Syntax"),
    ] {
        for fill in [0, 1, 40] {
            let seen = failure_at_mark(&format!("{HEAD}{}{case}", filler.repeat(fill))).await;
            assert!(seen.starts_with(error), "{seen} in {case}");
        }
    }
    for token in [
        format!("<urn:{long}>"),
        format!(":{long}"),
        format!("\"{long}\n\""),
        format!("#{long}\n"),
    ] {
        let seen = failure_at_mark(&format!("{HEAD}\n SubClassOf(:A §{token}")).await;
        assert!(seen.starts_with("TokenLimit"), "{seen}");
    }
}

#[tokio::test]
async fn a_scalar_cut_by_a_read_is_judged_whole() {
    for token in [&b"@en"[..], b"@en-GB", b"^^:t", b"^^_:a", b"^^12"] {
        for bytes in [
            &b"\xc3("[..],
            b"\xc3\x97",
            b"\xe2\x82 ",
            b"\xf0\x9f\x98\x80",
        ] {
            let start = format!("{HEAD}AnnotationAssertion(:p :A \"v\"");
            let document = [start.as_bytes(), token, bytes, b" )"].concat();
            let seen = same_outcome(&document, limits(), |reader| reader).await;
            assert!(seen.failure.is_some());
        }
    }
}

#[tokio::test]
async fn header_errors_have_a_position() {
    for (marked, error) in [
        ("§", "Syntax"),
        ("\n§Class(:A)", "Syntax"),
        ("Prefix(§owl=<urn:x>)", "PrefixDeclaration"),
        ("Prefix(\nowl:=§<urn:x>)", "StandardPrefixNamespace"),
        (
            "Prefix(a:=<urn:a>)\nPrefix(§a:=<urn:b>)",
            "PrefixDeclaration",
        ),
        (
            "Prefix(a:=<urn:a>)\nPrefix(b:=<urn:b>)\nPrefix(§c:=<urn:c>)",
            "PrefixLimit",
        ),
        ("Prefix(a:=\n§<a>)", "Syntax"),
        ("Ontology(§x:o)", "UnknownPrefix"),
    ] {
        let seen = failure_at_mark(marked).await;
        assert!(seen.starts_with(error), "{seen} in {marked}");
    }
}

#[tokio::test]
async fn a_token_may_be_as_long_as_the_limit() {
    let name = "x".repeat(limits().token_bytes.get() - "urn:e:".len());
    let document = format!("{HEAD}SubClassOf(:{name} :{name}))");
    let seen = same_outcome(document.as_bytes(), limits(), |reader| reader).await;
    assert_eq!(seen.failure, None);
}

#[tokio::test]
async fn an_unlimited_token_limit_is_no_overflow() {
    let limits = Limits {
        token_bytes: size(usize::MAX),
        prefixes: usize::MAX,
    };
    let document = format!("{HEAD}SubClassOf(:A :{}))", "x".repeat(2000));
    let seen = same_outcome(document.as_bytes(), limits, |reader| {
        reader.with_event_bytes_limit(size(usize::MAX))
    })
    .await;
    assert_eq!(seen.failure, None);
    assert_eq!(seen.events.len(), 4);
}

struct Broken;

impl AsyncRead for Broken {
    fn poll_read(
        self: Pin<&mut Self>,
        _: &mut Context<'_>,
        _: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        Poll::Ready(Err(io::Error::other("lost")))
    }
}

#[tokio::test]
async fn a_failed_source_has_no_position() {
    let source = HEAD.as_bytes().chain(Broken);
    let mut reader = FunctionalReader::new(source, limits());
    let error = loop {
        match reader.next_event().await {
            Ok(event) => assert!(event.is_some()),
            Err(error) => break error,
        }
    };
    assert!(matches!(error, ReadError::Io(_)));
    assert_eq!(reader.error_position(), None);
    assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
    assert_eq!(reader.error_position(), None);
}

#[tokio::test]
async fn a_reader_in_reused_buffers_starts_at_line_one() {
    let first = FunctionalReader::new("\n\n;".as_bytes(), limits());
    assert_eq!(outcome(first).await.failure.unwrap().1.line().get(), 3);
    let mut reader = FunctionalReader::new("\n\n;".as_bytes(), limits());
    assert!(reader.next_event().await.is_err());
    let second = FunctionalReader::with_buffers(";".as_bytes(), limits(), reader.into_buffers());
    let place = outcome(second).await.failure.unwrap().1;
    assert_eq!(place, DocumentPosition::START);
}
