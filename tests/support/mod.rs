//! Sources that divide a document into reads, and what a reader makes of it.
// Each integration test crate uses a different subset.
#![allow(dead_code)]

use std::io;
use std::num::NonZeroUsize;
use std::pin::Pin;
use std::task::{Context, Poll};

use iri_rfc3987::Iri;
use owl_functional_codec::{
    DocumentPosition, Event, FunctionalReader, Limits, MemoryBudget, ReadError,
};
use tokio::io::{AsyncRead, ReadBuf};

pub fn size(value: usize) -> NonZeroUsize {
    NonZeroUsize::new(value).unwrap()
}

pub fn iri(text: &str) -> Iri<String> {
    Iri::parse_owned(text.to_owned()).unwrap()
}

/// Every construct the reader knows, over several lines.
pub const EVERYTHING: &str = include_str!("everything.ofn");

/// Delivers at most `size` bytes per read, then ends.
pub struct Pieces<'a> {
    pub rest: &'a [u8],
    pub size: usize,
}

impl AsyncRead for Pieces<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let count = self.size.min(self.rest.len()).min(buffer.remaining());
        let (now, rest) = self.rest.split_at(count);
        buffer.put_slice(now);
        self.rest = rest;
        Poll::Ready(Ok(()))
    }
}

/// How reading a document ended: the events before the end, and the error
/// with its place.
#[derive(Debug, PartialEq)]
pub struct Outcome {
    pub events: Vec<Event>,
    pub failure: Option<(String, DocumentPosition)>,
}

pub fn reader(document: &[u8], size: usize, limits: Limits) -> FunctionalReader<Pieces<'_>> {
    let source = Pieces {
        rest: document,
        size,
    };
    FunctionalReader::new(source, limits).with_blank_node_scope(iri("urn:scope"))
}

/// Read to the end or the first error, which must have a place and stop the
/// reader.
pub async fn outcome<R: AsyncRead + Unpin + Send>(mut reader: FunctionalReader<R>) -> Outcome {
    let mut events = Vec::new();
    loop {
        assert_eq!(reader.error_position(), None);
        match reader.next_event().await {
            Ok(Some(event)) => events.push(event),
            Ok(None) => {
                return Outcome {
                    events,
                    failure: None,
                };
            }
            Err(error) => {
                let position = reader.error_position().expect("a place in the document");
                assert!(matches!(reader.next_event().await, Err(ReadError::Stopped)));
                assert_eq!(reader.error_position(), Some(position));
                let failure = Some((format!("{error:?}"), position));
                return Outcome { events, failure };
            }
        }
    }
}

/// [`outcome`], which must not depend on how the document is delivered.
pub async fn same_outcome(
    document: &[u8],
    limits: Limits,
    configure: impl Fn(FunctionalReader<Pieces<'_>>) -> FunctionalReader<Pieces<'_>>,
) -> Outcome {
    let whole = outcome(configure(reader(document, usize::MAX, limits))).await;
    for (budget, size) in [(512, 1), (512, 7), (512, usize::MAX), (1 << 16, 61)] {
        let reader = reader(document, size, limits)
            .with_memory_budget(MemoryBudget::new(budget))
            .unwrap();
        let divided = outcome(configure(reader)).await;
        assert_eq!(
            divided,
            whole,
            "budget {budget}, reads of {size}: {}",
            String::from_utf8_lossy(&document[..document.len().min(2000)])
        );
    }
    whole
}
