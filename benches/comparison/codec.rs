use std::num::NonZeroUsize;

use owl_functional_codec::{Event, FunctionalReader, FunctionalWriter, Limits, WriteLimits};
use tokio::runtime::Runtime;

/// Our reader and writer, driven through the async API on a current-thread
/// runtime.
pub struct Codec {
    runtime: Runtime,
}

impl Codec {
    pub fn new() -> Self {
        Self {
            runtime: tokio::runtime::Builder::new_current_thread()
                .build()
                .expect("current-thread runtime"),
        }
    }

    fn size(value: usize) -> NonZeroUsize {
        NonZeroUsize::new(value).expect("nonzero bound")
    }

    fn reader(text: &str) -> FunctionalReader<&[u8]> {
        FunctionalReader::new(
            text.as_bytes(),
            Limits {
                token_bytes: Self::size(4096),
                prefixes: 16,
            },
        )
    }

    /// Stream the document and count its axioms.
    pub fn count(&self, text: &str) -> usize {
        self.runtime.block_on(async {
            let mut reader = Self::reader(text);
            let mut axioms = 0;
            while let Some(event) = reader.next_event().await.expect("corpus reads") {
                axioms += usize::from(matches!(event, Event::Axiom(_)));
            }
            axioms
        })
    }

    /// Read every event into memory.
    pub fn events(&self, text: &str) -> Vec<Event> {
        self.runtime.block_on(async {
            let mut reader = Self::reader(text);
            let mut events = Vec::new();
            while let Some(event) = reader.next_event().await.expect("corpus reads") {
                events.push(event);
            }
            events
        })
    }

    /// Write the events and return the document.
    pub fn write(&self, events: &[Event]) -> Vec<u8> {
        self.runtime.block_on(async {
            let limits = WriteLimits {
                event_bytes: Self::size(1 << 16),
                prefixes: 16,
            };
            let mut writer = FunctionalWriter::new(Vec::new(), limits);
            for event in events {
                writer.write_event(event).await.expect("corpus writes");
            }
            writer.into_inner()
        })
    }

    /// The number of axioms among the events.
    pub fn axioms(events: &[Event]) -> usize {
        events
            .iter()
            .filter(|event| matches!(event, Event::Axiom(_)))
            .count()
    }
}
