//! The reader's future is `Send`: a document can be read inside a task
//! spawned on a multi-threaded executor.

use std::num::NonZeroUsize;

use owl_functional_codec::{Event, FunctionalReader, Limits};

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
