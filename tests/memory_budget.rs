//! Reading under every memory budget: same events, same promptness.

use std::num::NonZeroUsize;
use std::pin::{Pin, pin};
use std::task::{Context, Poll, Waker};

use owl_functional_codec::{Event, FunctionalReader, Limits, MemoryBudget};
use tokio::io::{AsyncRead, ReadBuf};

type SliceReader<'a> = FunctionalReader<&'a [u8]>;

/// Budgets from the minimum to far beyond every document below.
fn budgets() -> impl Iterator<Item = MemoryBudget> {
    let minimum = SliceReader::MINIMUM_MEMORY_BUDGET.bytes();
    [minimum, minimum + 1, 1024, 4096, 1 << 16, 1 << 20]
        .into_iter()
        .map(MemoryBudget::new)
        .chain([SliceReader::DEFAULT_MEMORY_BUDGET])
}

fn limits() -> Limits {
    Limits {
        token_bytes: NonZeroUsize::new(1 << 16).unwrap(),
        prefixes: 4,
    }
}

fn reader<R: AsyncRead + Unpin + Send>(source: R, budget: MemoryBudget) -> FunctionalReader<R> {
    FunctionalReader::new(source, limits())
        .with_memory_budget(budget)
        .unwrap()
}

async fn events<R: AsyncRead + Unpin + Send>(mut reader: FunctionalReader<R>) -> Vec<Event> {
    let mut events = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        events.push(event);
    }
    events
}

/// Delivers the released bytes, then stays pending; counts its polls.
struct Stalling<'a> {
    released: &'a [u8],
    polls: usize,
}

impl AsyncRead for &mut Stalling<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buffer: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        self.polls += 1;
        if self.released.is_empty() {
            return Poll::Pending;
        }
        let (now, rest) = self
            .released
            .split_at(self.released.len().min(buffer.remaining()));
        buffer.put_slice(now);
        self.released = rest;
        Poll::Ready(Ok(()))
    }
}

const HEAD: &str = "Prefix(:=<urn:e:>) Ontology(<urn:o>";

/// Axioms of several shapes, the last one longer than the small buffers.
fn axioms(index: usize) -> String {
    let long = "x".repeat(if index.is_multiple_of(7) { 9000 } else { index });
    format!(
        "Declaration(Class(:C{index}))\n\
         SubClassOf(:C{index} ObjectSomeValuesFrom(:p ObjectUnionOf(:A :B)))\n\
         SubClassOf(:C{index} ObjectMinCardinality({index} :p))\n\
         AnnotationAssertion(<urn:label> :C{index} \"ü{long}\"@en)\n"
    )
}

#[test]
fn an_event_is_returned_once_its_bytes_have_arrived() {
    let mut document = HEAD.to_owned();
    // The header ends with the first token that is no part of it.
    document.push_str(" Declaration(");
    let mut released = vec![(2, document.clone())];
    document.push_str("Class(:A))");
    released.push((3, document.clone()));
    document.push_str(" SubClassOf(:A :B)");
    released.push((4, document.clone()));
    document.push_str(&format!(
        " AnnotationAssertion(<urn:l> :A \"{}\")",
        "x".repeat(3000)
    ));
    released.push((5, document));
    for budget in budgets() {
        for (expected, document) in &released {
            let mut source = Stalling {
                released: document.as_bytes(),
                polls: 0,
            };
            let mut reader = reader(&mut source, budget);
            let mut cx = Context::from_waker(Waker::noop());
            for number in 1..=*expected {
                let pull = pin!(reader.next_event()).poll(&mut cx);
                assert!(
                    matches!(pull, Poll::Ready(Ok(Some(_)))),
                    "{budget:?} withheld event {number} that had arrived"
                );
            }
            assert!(pin!(reader.next_event()).poll(&mut cx).is_pending());
        }
    }
}

#[test]
fn the_source_is_read_only_while_polled() {
    for budget in budgets() {
        let document = format!("{HEAD} SubClassOf(:A :B)");
        let mut source = Stalling {
            released: document.as_bytes(),
            polls: 0,
        };
        let mut reader = reader(&mut source, budget);
        drop(reader.next_event());
        let mut cx = Context::from_waker(Waker::noop());
        for _ in 0..3 {
            assert!(pin!(reader.next_event()).poll(&mut cx).is_ready());
        }
        drop(reader);
        // The document fits in one read of any budget.
        assert_eq!(source.polls, 1, "{budget:?}");
    }
}

#[tokio::test]
async fn every_budget_reads_the_same_events() {
    let body: String = (0..60).map(axioms).collect();
    let document = format!("{HEAD}\n{body})\n");
    let expected = events(FunctionalReader::new(document.as_bytes(), limits())).await;
    assert_eq!(expected.len(), 3 + 60 * 4);
    for budget in budgets() {
        let read = events(reader(document.as_bytes(), budget)).await;
        assert_eq!(read, expected, "{budget:?}");
    }
}

#[test]
fn a_budget_below_the_minimum_is_a_typed_error() {
    let minimum = SliceReader::MINIMUM_MEMORY_BUDGET;
    let budget = MemoryBudget::new(minimum.bytes() - 1);
    let Err(error) = SliceReader::new(b"", limits()).with_memory_budget(budget) else {
        panic!("{budget:?} was accepted");
    };
    assert_eq!((error.requested(), error.minimum()), (budget, minimum));
}
