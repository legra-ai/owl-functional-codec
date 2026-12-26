//! A byte order mark at the start of a document is not a part of it.

mod support;

use owl_functional_codec::{DocumentPosition, Limits};
use support::{EVERYTHING, Outcome, outcome, reader, size};

const MARK: &str = "\u{FEFF}";
const HEAD: &str = "Prefix(:=<urn:e:>)\nOntology(<urn:o>\n";

fn limits() -> Limits {
    Limits {
        token_bytes: size(4096),
        prefixes: 8,
    }
}

/// What the reader makes of `document`, which must not depend on the reads.
async fn read(document: &[u8]) -> Outcome {
    let whole = outcome(reader(document, usize::MAX, limits())).await;
    for size in 1..=5 {
        let divided = outcome(reader(document, size, limits())).await;
        assert_eq!(divided, whole, "reads of {size}");
    }
    whole
}

/// Checks that reading fails where `§` stands, which is left out.
async fn fails_at_mark(marked: &str) {
    let (before, after) = marked.split_once('§').expect("a mark");
    let document = format!("{before}{after}");
    let (error, position) = read(document.as_bytes()).await.failure.expect("an error");
    let expected = DocumentPosition::START.after(before.as_bytes());
    assert_eq!(position, expected, "{error} in {marked:?}");
}

#[tokio::test]
async fn a_mark_at_the_start_is_skipped() {
    for document in [
        EVERYTHING.to_owned(),
        format!("\r\n# a comment\r\n{EVERYTHING}"),
    ] {
        let expected = read(document.as_bytes()).await;
        assert_eq!(expected.failure, None);
        let marked = format!("{MARK}{document}");
        assert_eq!(read(marked.as_bytes()).await, expected);
    }
}

#[tokio::test]
async fn it_counts_in_the_position_of_an_error() {
    let long = "# é\n".repeat(400);
    for document in [
        "§",
        "\n§",
        "§;",
        &format!("{HEAD}SubClassOf(:A §)"),
        &format!("{long}{HEAD}SubClassOf(:A §)"),
    ] {
        fails_at_mark(document).await;
        fails_at_mark(&format!("{MARK}{document}")).await;
    }
}

#[tokio::test]
async fn a_mark_elsewhere_is_not_skipped() {
    for document in [
        format!("{MARK}§{MARK}{HEAD}"),
        format!(" §{MARK}{HEAD}"),
        format!("\n§{MARK}{HEAD}"),
        format!("Prefix(:=<urn:e:>)\nOntology §{MARK}(<urn:o>)"),
    ] {
        fails_at_mark(&document).await;
    }
}

#[tokio::test]
async fn a_part_of_a_mark_is_an_error() {
    for start in [&b"\xEF"[..], b"\xEF\xBB"] {
        for rest in ["", HEAD] {
            let document = [start, rest.as_bytes()].concat();
            let seen = read(&document).await;
            let (_, position) = seen.failure.expect("an error");
            assert_eq!(position, DocumentPosition::START);
            assert_eq!(seen.events, []);
        }
    }
}

/// U+FEFF is a name character of the grammar, which only the start of a
/// document is an exception to.
#[tokio::test]
async fn a_name_keeps_its_mark() {
    let document = format!("{HEAD}SubClassOf(:A :{MARK}))");
    let seen = read(document.as_bytes()).await;
    assert_eq!(seen.failure, None);
    let name = format!("{:?}", format!("e:{MARK}"));
    assert!(format!("{:?}", seen.events).contains(&name), "{seen:?}");
}
