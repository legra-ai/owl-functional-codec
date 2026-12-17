//! Tokens that cross read-ahead chunk boundaries lex exactly as tokens that
//! lie inside one chunk.

use std::{
    io,
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

use owl_functional_codec::{Event, FunctionalReader, Limits};
use tokio::io::{AsyncRead, ReadBuf};

const PRIMER: &str = include_str!("w3c/primer-section-13.ofn");
const EXTRA: &str = "Prefix(:=<http://example.org/x#>)\n\
    Ontology(<http://example.org/x>\n\
    # a comment between axioms\n\
    AnnotationAssertion(rdfs:label :c \"say \\\"hi\\\"\"@en-GB)\n\
    AnnotationAssertion(rdfs:comment :c \"typed\"^^xsd:string)\n\
    SubClassOf(:averyveryverylongclassnamethatdoesnotfitinline :c)\n\
    )\n";

/// Yields its text a few bytes per read, the count cycling through
/// `1..=period`, so every token boundary eventually falls inside a token.
struct Chunked<'a> {
    text: &'a [u8],
    period: usize,
    next: usize,
}

impl AsyncRead for Chunked<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let size = (self.next % self.period + 1)
            .min(self.text.len())
            .min(buf.remaining());
        let (head, tail) = self.text.split_at(size);
        buf.put_slice(head);
        self.text = tail;
        self.next += 1;
        Poll::Ready(Ok(()))
    }
}

fn limits() -> Limits {
    Limits {
        token_bytes: NonZeroUsize::new(4096).unwrap(),
        prefixes: 4,
    }
}

async fn events<R: AsyncRead + Unpin>(source: R) -> Vec<Event> {
    let mut reader = FunctionalReader::new(source, limits());
    let mut parsed = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        parsed.push(event);
    }
    parsed
}

#[tokio::test]
async fn chunked_input_reads_the_same_events() {
    let primer = PRIMER.replace(" Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n", "");
    let primer = primer.replace(" Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n", "");
    for text in [primer.as_str(), EXTRA] {
        let whole = events(text.as_bytes()).await;
        assert!(whole.len() > 2);
        for period in [1, 2, 3, 5, 7, 13] {
            let chunked = Chunked {
                text: text.as_bytes(),
                period,
                next: 0,
            };
            assert_eq!(events(chunked).await, whole, "period {period}");
        }
    }
}
