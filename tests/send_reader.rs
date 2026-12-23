//! The futures are `Send`: a document can be read inside a task
//! spawned on a multi-threaded executor.

use std::num::NonZeroUsize;

use owl_functional_codec::{Event, FunctionalReader, FunctionalWriter, Limits, WriteLimits};
use tokio::io::{AsyncRead, AsyncWrite};

fn assert_send<T: Send>(value: T) -> T {
    value
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_reader_is_pulled_inside_a_spawned_task() {
    let limits = Limits {
        token_bytes: NonZeroUsize::new(64).unwrap(),
        prefixes: 1,
    };
    // A read-ahead buffer far smaller than the document, so tokens cross
    // its end and take the boxed, unbuffered path.
    let document = b"Prefix(:=<urn:test:>) Ontology(:onto Declaration(Class(:Person)))";
    let source = tokio::io::BufReader::with_capacity(4, document.as_slice());
    let mut reader = FunctionalReader::new(source, limits);
    let axioms = tokio::spawn(assert_send(async move {
        let mut axioms = 0;
        while let Some(event) = reader.next_event().await.unwrap() {
            axioms += usize::from(matches!(event, Event::Axiom(_)));
        }
        axioms
    }))
    .await
    .unwrap();
    assert_eq!(axioms, 1);
}

/// Compiles only while every public future is `Send` for a `Send` source or
/// sink.
#[test]
fn public_futures_are_send() {
    fn check<S: AsyncRead + AsyncWrite + Unpin + Send>(source: S, sink: S, limits: Limits) {
        let mut reader = FunctionalReader::new(source, limits);
        drop(assert_send(reader.next_event()));
        let write_limits = WriteLimits {
            event_bytes: limits.token_bytes,
            prefixes: limits.prefixes,
        };
        let mut writer = FunctionalWriter::new(sink, write_limits);
        drop(assert_send(writer.write_event(&Event::End)));
        assert_send((reader, writer));
    }
    let limits = Limits {
        token_bytes: NonZeroUsize::MIN,
        prefixes: 0,
    };
    check(tokio::io::empty(), tokio::io::empty(), limits);
}
