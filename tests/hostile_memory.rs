//! The memory hostile documents make the reader take.

mod support;

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use owl_functional_codec::{Event, Limits, ReadError};
use support::{reader, size};

/// Counts the bytes in use and their maximum.
struct Peak {
    now: AtomicUsize,
    most: AtomicUsize,
}

// SAFETY: every call is passed on to the system allocator unchanged.
unsafe impl GlobalAlloc for Peak {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let now = self.now.fetch_add(layout.size(), Relaxed) + layout.size();
        self.most.fetch_max(now, Relaxed);
        // SAFETY: the caller keeps the contract of `alloc`.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        self.now.fetch_sub(layout.size(), Relaxed);
        // SAFETY: the caller keeps the contract of `dealloc`.
        unsafe { System.dealloc(pointer, layout) }
    }
}

#[global_allocator]
static HEAP: Peak = Peak {
    now: AtomicUsize::new(0),
    most: AtomicUsize::new(0),
};

/// The error, and the most heap the reader took; events are dropped at once.
async fn peak(document: &str, limits: Limits, event_bytes: usize) -> (ReadError, usize) {
    let before = HEAP.now.load(Relaxed);
    HEAP.most.store(before, Relaxed);
    let mut reader =
        reader(document.as_bytes(), 997, limits).with_event_bytes_limit(size(event_bytes));
    loop {
        match reader.next_event().await {
            Ok(event) => assert_ne!(event, None::<Event>),
            Err(error) => return (error, HEAP.most.load(Relaxed) - before),
        }
    }
}

// One test: the allocator counts the whole process.
#[tokio::test]
async fn memory_stays_near_the_limits() {
    const EVENT: usize = 1 << 20;
    let limits = Limits {
        token_bytes: size(16 << 10),
        prefixes: 100,
    };
    let head = "Prefix(:=<urn:e:>) Ontology(";
    let wide = format!("Prefix(:=<urn:{}:>) Ontology(", "n".repeat(16_000));
    let names = ":a ".repeat(4000);
    let lists = format!("ObjectOneOf({names}) ").repeat(1000);
    let ranges = "DataIntersectionOf(:a :a ".repeat(60);
    for (document, error) in [
        // A few bytes that stand for many.
        (format!("{wide}EquivalentClasses({lists}"), "EventLimit"),
        (format!("{wide}SameIndividual({names}"), "EventLimit"),
        (
            format!("{wide}SubClassOf(:a DataSomeValuesFrom(:a :a {ranges}"),
            "EventLimit",
        ),
        // More names than one event may hold.
        (format!("{head}EquivalentClasses({lists}"), "EventLimit"),
        (
            format!("{head}SubClassOf({}", "ObjectUnionOf(:a ".repeat(1_000_000)),
            "ClassExpressionLimit",
        ),
        (format!("{head}SubClassOf(\"{names}"), "Syntax"),
        (
            format!("{head}SubClassOf(\"{}", "x".repeat(4_000_000)),
            "TokenLimit",
        ),
        (
            format!("{head}{}", "Annotation(".repeat(1_000_000)),
            "AnnotationLimit",
        ),
        (
            (0..100_000)
                .map(|index| format!("Prefix(p{index}:=<urn:{index}>)"))
                .collect(),
            "PrefixLimit",
        ),
    ] {
        let (seen, bytes) = peak(&document, limits, EVENT).await;
        let seen = format!("{seen:?}");
        assert!(seen.starts_with(error), "{seen}");
        // Growing lists take up to twice their length, and three times while
        // they move.
        assert!(bytes < 3 * EVENT, "{bytes} bytes for {error}");
    }
}
