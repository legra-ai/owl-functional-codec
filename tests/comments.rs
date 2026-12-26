//! Comments are counted, and kept with what they belong to on request.

mod support;

use owl_functional_codec::{
    Comment, CommentPlace, DocumentPosition, Event, EventNumber, FunctionalReader, Limits,
    MemoryBudget, ReadError,
};
use support::{EVERYTHING, Pieces, reader, size};

fn limits() -> Limits {
    Limits {
        token_bytes: size(4096),
        prefixes: 8,
    }
}

const fn number(event: u64) -> EventNumber {
    EventNumber::new(event)
}

/// The comments that come with each event.
async fn collect(mut reader: FunctionalReader<Pieces<'_>>) -> Vec<Vec<(CommentPlace, Comment)>> {
    let mut seen = Vec::new();
    while reader.next_event().await.unwrap().is_some() {
        seen.push(reader.take_comments());
    }
    assert_eq!(reader.take_comments(), []);
    seen
}

/// The place, text and detachment of all comments, however the document is
/// divided into reads.
async fn placed(document: &str) -> Vec<(CommentPlace, String, bool)> {
    let new = |pieces| reader(document.as_bytes(), pieces, limits()).with_comments(size(1 << 16));
    let whole = collect(new(usize::MAX)).await;
    for pieces in [1, 2, 7, 64] {
        let small = new(pieces)
            .with_memory_budget(MemoryBudget::new(512))
            .unwrap();
        assert_eq!(collect(small).await, whole, "reads of {pieces}");
    }
    let all = whole.into_iter().flatten().collect::<Vec<_>>();
    for (_, comment) in &all {
        let at = usize::try_from(comment.position().byte_offset()).unwrap();
        assert!(document[at + 1..].starts_with(comment.text()));
        assert_eq!(&document[at..=at], "#");
        let position = DocumentPosition::START.after(&document.as_bytes()[..at]);
        assert_eq!(comment.position(), position);
    }
    all.into_iter()
        .map(|(place, comment)| (place, comment.text().to_owned(), comment.is_detached()))
        .collect()
}

/// [`placed`] without the detachment.
async fn places(document: &str) -> Vec<(CommentPlace, String)> {
    let all = placed(document).await;
    all.into_iter()
        .map(|(place, text, _)| (place, text))
        .collect()
}

fn at(place: CommentPlace, text: &str) -> (CommentPlace, String) {
    (place, text.to_owned())
}

#[tokio::test]
async fn every_comment_has_its_place() {
    use CommentPlace::{Above, Beside, End, Start, Within};
    let document = "\
# A licence.
Prefix(:=<urn:e:>) # beside the prefix
# above the second prefix
Prefix(e:=<urn:f:>)

# above the header
Ontology(<urn:o> # beside the header
# above the import
Import(<urn:i>)
# above the annotation
Annotation(:p \"a # in a string\") # beside the annotation
# above the class
# on two lines
Declaration(Class(:A)) # beside the class
SubClassOf( # within, after the keyword
  # within, on its own line
  :A
  ObjectUnionOf(:B # within an operand
    :C)
  # within, before the end
) # beside the axiom
SubClassOf(:A :B) SubClassOf(:B :C) # beside the last of the line
# at the end of the axioms
) # beside the end
# below everything";
    let expected = [
        at(Start, " A licence."),
        at(Beside(number(0)), " beside the prefix"),
        at(Above(number(1)), " above the second prefix"),
        at(Above(number(2)), " above the header"),
        at(Beside(number(2)), " beside the header"),
        at(Above(number(3)), " above the import"),
        at(Above(number(4)), " above the annotation"),
        at(Beside(number(4)), " beside the annotation"),
        at(Above(number(5)), " above the class"),
        at(Above(number(5)), " on two lines"),
        at(Beside(number(5)), " beside the class"),
        at(Within(number(6)), " within, after the keyword"),
        at(Within(number(6)), " within, on its own line"),
        at(Within(number(6)), " within an operand"),
        at(Within(number(6)), " within, before the end"),
        at(Beside(number(6)), " beside the axiom"),
        at(Beside(number(8)), " beside the last of the line"),
        at(Above(number(9)), " at the end of the axioms"),
        at(End, " beside the end"),
        at(End, " below everything"),
    ];
    assert_eq!(places(document).await, expected);
    let windows = document.replace('\n', "\r\n");
    assert_eq!(places(&windows).await, expected);
    let old_mac = document.replace('\n', "\r");
    assert_eq!(places(&old_mac).await, expected);
}

#[tokio::test]
async fn a_document_without_prefixes_has_its_own_comments_too() {
    use CommentPlace::{Above, Start};
    assert_eq!(
        placed("# a\n# b\n\n# c\nOntology()").await,
        [
            (Start, " a".to_owned(), false),
            (Start, " b".to_owned(), true),
            (Above(number(0)), " c".to_owned(), false),
        ]
    );
}

#[tokio::test]
async fn an_empty_line_after_a_comment_is_reported() {
    let seen = placed("Ontology(\n#a\n\n#b\n \t\n\n#c\nImport(<urn:i>)#d\n\n)#e").await;
    let detached = seen
        .iter()
        .map(|(_, text, is_detached)| (text.as_str(), *is_detached));
    assert_eq!(
        detached.collect::<Vec<_>>(),
        [
            ("a", true),
            ("b", true),
            ("c", false),
            ("d", true),
            ("e", false)
        ]
    );
}

#[tokio::test]
async fn an_event_does_not_wait_for_the_comment_beside_it() {
    use tokio::io::AsyncWriteExt;
    let (mut sender, source) = tokio::io::duplex(256);
    sender.write_all(b"Prefix(:=<urn:e:>)").await.unwrap();
    let mut reader = FunctionalReader::new(source, limits()).with_comments(size(256));
    assert!(matches!(
        reader.next_event().await.unwrap(),
        Some(Event::Prefix { .. })
    ));
    assert_eq!(reader.take_comments(), []);
    sender.write_all(b" # beside\nOntology()").await.unwrap();
    drop(sender);
    reader.next_event().await.unwrap();
    let seen = reader.take_comments();
    assert_eq!(seen.len(), 1);
    assert_eq!(seen[0].0, CommentPlace::Beside(number(0)));
}

#[tokio::test]
async fn keeping_comments_changes_no_event() {
    let document = EVERYTHING.replace(")\n", ") # x\n# y\n");
    for pieces in [1, 61, usize::MAX] {
        let mut plain = reader(EVERYTHING.as_bytes(), pieces, limits());
        let mut kept = reader(document.as_bytes(), pieces, limits()).with_comments(size(1 << 16));
        let mut comments = 0;
        loop {
            let event = plain.next_event().await.unwrap();
            assert_eq!(kept.next_event().await.unwrap(), event);
            comments += kept.take_comments().len() as u64;
            if event.is_none() {
                break;
            }
        }
        assert_eq!(comments, kept.comments().count());
        assert!(comments >= 2 * EVERYTHING.matches(")\n").count() as u64);
    }
}

#[tokio::test]
async fn comments_that_nobody_asks_for_are_counted() {
    let document = "Ontology(#a\n#b\nSubClassOf(<urn:a#x> #c\n<urn:b>)\n)#d";
    for pieces in [1, usize::MAX] {
        let mut reader = reader(document.as_bytes(), pieces, limits());
        assert_eq!(reader.comments().count(), 0);
        assert_eq!(reader.comments().first(), None);
        while reader.next_event().await.unwrap().is_some() {
            assert_eq!(reader.take_comments(), []);
        }
        assert_eq!(reader.comments().count(), 4);
        assert_eq!(
            reader.comments().first(),
            Some(DocumentPosition::START.after(b"Ontology("))
        );
    }
}

#[tokio::test]
async fn comments_that_are_held_are_limited() {
    let document = format!(
        "Ontology(\n{}SubClassOf(<urn:a> <urn:b>)\n)",
        "# 7 bytes\n".repeat(100_000)
    );
    for pieces in [1000, usize::MAX] {
        let mut reader = reader(document.as_bytes(), pieces, limits()).with_comments(size(1000));
        // The header comes with the token after it.
        assert!(matches!(
            reader.next_event().await,
            Err(ReadError::CommentLimit { limit: 1000 })
        ));
        // At the comment that is too much.
        let position = reader.error_position().unwrap();
        assert!(position.byte_offset() < 1000);
        assert_eq!((position.byte_offset() - 10) % 10, 0);
        assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
    }
}

#[tokio::test]
async fn taking_comments_makes_room_for_others() {
    let axiom = "# a comment of 30 characters..\nDeclaration(Class(<urn:a>))\n";
    let document = format!("Ontology(\n{})", axiom.repeat(1000));
    let mut reader = reader(document.as_bytes(), usize::MAX, limits()).with_comments(size(300));
    let mut seen = 0;
    while reader.next_event().await.unwrap().is_some() {
        seen += reader.take_comments().len();
    }
    assert_eq!(seen, 1000);
}

#[tokio::test]
async fn a_byte_order_mark_is_no_part_of_a_comment() {
    let seen = placed("\u{feff}# a\nPrefix(:=<urn:e:>)\nOntology()").await;
    assert_eq!(seen, [(CommentPlace::Start, " a".to_owned(), false)]);
}
