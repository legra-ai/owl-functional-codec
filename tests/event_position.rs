//! Where each event starts, whatever the reads of the source.

mod support;

use owl_functional_codec::{DocumentPosition, Event, FunctionalReader, Limits, MemoryBudget};
use support::{EVERYTHING, Pieces, reader, size};

fn limits() -> Limits {
    Limits {
        token_bytes: size(4096),
        prefixes: 8,
    }
}

/// The place of every event. Asking twice makes no difference.
async fn positions(mut reader: FunctionalReader<Pieces<'_>>) -> Vec<DocumentPosition> {
    assert_eq!(reader.event_position(), None);
    let mut positions = Vec::new();
    while reader.next_event().await.unwrap().is_some() {
        let position = reader.event_position().unwrap();
        assert_eq!(reader.event_position(), Some(position));
        positions.push(position);
    }
    assert_eq!(reader.event_position(), positions.last().copied());
    positions
}

async fn same_positions(document: &str) -> Vec<DocumentPosition> {
    let document = document.as_bytes();
    let whole = positions(reader(document, usize::MAX, limits())).await;
    for pieces in [1, 7, 64, usize::MAX] {
        let small = reader(document, pieces, limits())
            .with_memory_budget(MemoryBudget::new(512))
            .unwrap();
        assert_eq!(positions(small).await, whole, "reads of {pieces}");
        let commented = reader(document, pieces, limits()).with_comments(size(1 << 16));
        assert_eq!(positions(commented).await, whole, "reads of {pieces}");
    }
    whole
}

/// Every event starts at a `§`.
#[tokio::test]
async fn an_event_starts_at_its_keyword() {
    let marked = "# top\n§Prefix(:=<urn:e:>)\r\n\n  §Ontology(<urn:o>\n\
        # é\n§Import(<urn:i>) §Annotation(rdfs:label \"two\nlines\")\n\
        §SubClassOf(:A :B) §SubClassOf(:A\n ObjectUnionOf(:B\n :C)) # beside\n\n\
        # above\n§Declaration(Class(:A))\n\t§EquivalentClasses(:A\n# within\n:B)\n\
        §SubClassOf(:A :C)\n§)\n# end\n";
    let mut expected = Vec::new();
    let mut document = String::new();
    for (index, piece) in marked.split('§').enumerate() {
        if index > 0 {
            expected.push(DocumentPosition::START.after(document.as_bytes()));
        }
        document.push_str(piece);
    }
    assert_eq!(same_positions(&document).await, expected);
}

#[tokio::test]
async fn every_construct_has_its_place() {
    for position in same_positions(EVERYTHING).await {
        let start = usize::try_from(position.byte_offset()).unwrap();
        let rest = &EVERYTHING[start..];
        assert!(rest.starts_with(|it: char| it.is_ascii_uppercase() || it == ')'));
        let expected = DocumentPosition::START.after(&EVERYTHING.as_bytes()[..start]);
        assert_eq!(position, expected);
    }
}

#[tokio::test]
async fn a_failed_reader_has_no_event() {
    let document = "Ontology(\nSubClassOf(<urn:a> <urn:b>)\nNoSuch(<urn:a>))";
    let mut reader = reader(document.as_bytes(), 7, limits());
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(Event::Ontology(_)))
    ));
    assert!(matches!(
        reader.next_event().await,
        Ok(Some(Event::Axiom(_)))
    ));
    assert_eq!(reader.event_position().unwrap().line().get(), 2);
    assert!(reader.next_event().await.is_err());
    assert_eq!(reader.event_position(), None);
}
