//! Comments that are written come back with the same text and place.

mod support;

use owl_functional_codec::{
    Comment, CommentPlace, DocumentPosition, Event, EventComments, EventNumber, FunctionalReader,
    FunctionalWriter, Limits, WriteError, WriteLimits,
};
use support::{EVERYTHING, reader, size};

/// A document read with its comments.
struct Document {
    events: Vec<Event>,
    comments: Vec<(CommentPlace, Comment)>,
}

fn comment(text: &str, is_detached: bool) -> Comment {
    Comment::new(text.to_owned(), DocumentPosition::START, is_detached)
}

/// The number of the event that a comment goes with, and whether it is
/// beside it. A comment within an event is written above it.
const fn owner(place: CommentPlace) -> Option<(u64, bool)> {
    match place {
        CommentPlace::Above(event) | CommentPlace::Within(event) => Some((event.get(), false)),
        CommentPlace::Beside(event) => Some((event.get(), true)),
        CommentPlace::Start | CommentPlace::End => None,
    }
}

impl Document {
    /// The comments of one place.
    fn at(&self, is_there: impl Fn(CommentPlace) -> bool) -> Vec<Comment> {
        let there = self.comments.iter().filter(|(place, _)| is_there(*place));
        there.map(|(_, comment)| comment.clone()).collect()
    }

    /// The places and texts as they are after writing.
    fn written(&self) -> Vec<(CommentPlace, String)> {
        let comments = self.comments.iter();
        comments
            .map(|(place, comment)| {
                let place = match *place {
                    CommentPlace::Within(event) => CommentPlace::Above(event),
                    place => place,
                };
                (place, comment.text().to_owned())
            })
            .collect()
    }

    /// The same events, each with two comments above and one beside it, and
    /// two at the start and at the end.
    fn with_comments_everywhere(mut self) -> Self {
        self.comments = vec![
            (CommentPlace::Start, comment(" start", true)),
            (CommentPlace::Start, comment("", false)),
        ];
        for (index, _) in self.events.iter().enumerate() {
            let event = EventNumber::new(index as u64);
            let named = |what: &str| format!(" {what} {index}");
            // Below an empty line, a comment before the first event would be
            // above it, and not at the start.
            let above = [
                comment(&named("above"), index > 0),
                comment(&named("also above"), false),
            ];
            let beside = comment(&named("beside"), index % 3 == 0);
            self.comments
                .extend(above.map(|it| (CommentPlace::Above(event), it)));
            self.comments.push((CommentPlace::Beside(event), beside));
        }
        self
    }
}

impl Document {
    async fn read(text: &str) -> Self {
        let limits = Limits {
            token_bytes: size(4096),
            prefixes: 8,
        };
        let mut reader: FunctionalReader<_> =
            reader(text.as_bytes(), usize::MAX, limits).with_comments(size(1 << 20));
        let (mut events, mut comments) = (Vec::new(), Vec::new());
        while let Some(event) = reader.next_event().await.unwrap() {
            events.push(event);
            comments.extend(reader.take_comments());
        }
        Self { events, comments }
    }

    async fn write(&self) -> String {
        let mut writer = writer(1 << 16);
        let start = self.at(|place| place == CommentPlace::Start);
        writer.write_comments(&start).await.unwrap();
        for (index, event) in self.events.iter().enumerate() {
            let of = |beside| self.at(|place| owner(place) == Some((index as u64, beside)));
            let comments = EventComments {
                above: &of(false),
                beside: &of(true),
            };
            writer.write_commented(event, comments).await.unwrap();
        }
        let end = self.at(|place| place == CommentPlace::End);
        writer.write_comments(&end).await.unwrap();
        String::from_utf8(writer.into_inner()).unwrap()
    }

    /// Write and read this document, and expect the same.
    async fn check(self) -> String {
        let text = self.write().await;
        let again = Self::read(&text).await;
        assert_eq!(again.events, self.events, "{text}");
        assert_eq!(again.written(), self.written(), "{text}");
        assert_eq!(again.write().await, text);
        text
    }
}

fn writer(event_bytes: usize) -> FunctionalWriter<Vec<u8>> {
    let limits = WriteLimits {
        event_bytes: size(event_bytes),
        prefixes: 8,
    };
    FunctionalWriter::new(Vec::new(), limits)
}

#[tokio::test]
async fn a_document_keeps_its_comments() {
    let document = "# for all

# above the prefix is still for all
Prefix(:=<urn:n#>) # beside the prefix
# above the header
Ontology( # within the header
  <urn:o> # beside the header
  # the import
  Import(<urn:i>)

  # class

  # really the class
  Declaration(Class(:A)) # new
  SubClassOf( # within
    :A # also within
    :B) # beside
  # last
) # after
# the end";
    let document = Document::read(document).await;
    assert_eq!(document.comments.len(), 16);
    document.check().await;

    for text in [
        "Ontology()",
        "# a\nOntology()",
        "# a\n\n# b\nOntology(#c\n)#d",
    ] {
        Document::read(text).await.check().await;
    }
}

#[tokio::test]
async fn every_event_can_have_comments() {
    let mut document = Document::read(EVERYTHING).await;
    // The writer declares no standard prefix.
    document
        .events
        .retain(|event| !matches!(event, Event::Prefix { name, .. } if name == "owl"));
    let mut document = document.with_comments_everywhere();
    let last = document.events.len() - 1;
    // The end of the document is the last event.
    for (place, _) in &mut document.comments {
        if *place == CommentPlace::Beside(EventNumber::new(last as u64)) {
            *place = CommentPlace::End;
        }
        // The comments above the first prefix are those of the document.
        if *place == CommentPlace::Above(EventNumber::new(0)) {
            *place = CommentPlace::Start;
        }
    }
    document.check().await;
}

#[tokio::test]
async fn the_layout_is_known() {
    let document = Document::read("#s\nOntology()").await;
    let [header, end] = document.events.as_slice() else {
        panic!("two events")
    };
    let mut writer = writer(64);
    writer.write_comments(&[]).await.unwrap();
    writer.write_comments(&[comment("s", false)]).await.unwrap();
    let above = [comment("a\nb", true), comment("c", false)];
    let beside = [comment("d", false), comment("e", false)];
    let comments = EventComments {
        above: &above,
        beside: &beside,
    };
    writer.write_commented(header, comments).await.unwrap();
    let beside = [comment("f\ng", false)];
    let comments = EventComments {
        above: &[],
        beside: &beside,
    };
    writer.write_commented(end, comments).await.unwrap();
    let text = String::from_utf8(writer.into_inner()).unwrap();
    assert_eq!(text, "#s\n\n#a\n#b\n\n#c\n#e\nOntology( #d\n#f\n#g\n)\n");
}

#[tokio::test]
async fn a_refused_event_leaves_no_comment() {
    let document = Document::read("Ontology()").await;
    let mut writer = writer(16);
    let comments = [comment("1234", false)];
    let above = EventComments {
        above: &comments,
        beside: &[],
    };
    // The end cannot come first.
    let error = writer.write_commented(&document.events[1], above).await;
    assert!(matches!(error, Err(WriteError::Order)));
    // `#1234`, `Ontology(` and two line breaks are 16 bytes.
    let more = EventComments {
        above: &comments,
        beside: &comments,
    };
    let error = writer.write_commented(&document.events[0], more).await;
    assert!(matches!(error, Err(WriteError::EventLimit { limit: 16 })));
    let long = [comment("1234567890123456", false)];
    let error = writer.write_comments(&long).await;
    assert!(matches!(error, Err(WriteError::EventLimit { limit: 16 })));
    writer
        .write_commented(&document.events[0], above)
        .await
        .unwrap();
    assert_eq!(writer.into_inner(), b"#1234\nOntology(\n");
}

#[tokio::test]
async fn an_empty_line_is_written_once() {
    let document =
        Document::read("Ontology(Declaration(Class(<urn:A>)) Declaration(Class(<urn:B>)))").await;
    let mut writer = writer(1 << 10);
    // The document starts here.
    writer.write_empty_line().await.unwrap();
    writer.write_comments(&[comment("a", false)]).await.unwrap();
    writer.write_empty_line().await.unwrap();
    let detached = [comment("b", true)];
    for event in &document.events {
        let comments = EventComments {
            above: &[],
            beside: &detached[..usize::from(matches!(event, Event::Ontology(_)))],
        };
        writer.write_commented(event, comments).await.unwrap();
        writer.write_empty_line().await.unwrap();
        writer.write_empty_line().await.unwrap();
    }
    writer.write_comments(&detached).await.unwrap();
    writer.write_empty_line().await.unwrap();
    let text = String::from_utf8(writer.into_inner()).unwrap();
    assert_eq!(
        text,
        "#a\n\nOntology( #b\n\nDeclaration(Class(<urn:A>))\n\nDeclaration(Class(<urn:B>))\n\n)\n\n#b\n\n"
    );
    let again = Document::read(&text).await;
    assert_eq!(again.events, document.events);
}
