//! Reader and writer throughput and peak heap use against the Rust crates
//! that read or write OWL 2 Functional-Style Syntax: horned-owl (`io::ofn`
//! reader, streaming reader and writer), horned-pest (pest OFN reader) and
//! snomed-owl (the SNOMED CT axiom subset, one axiom per call) and
//! tree-sitter-owl-fn (a concrete syntax tree, no OWL model; its C heap is
//! routed through the measured allocator).
//!
//! Not compared: horned-functional 0.4 is built on horned-owl 0.11 and does
//! not build against horned-owl 7 (its reader moved into `horned_owl::io::ofn`);
//! and horned-macro expands syntax at compile time.
//!
//! Run with `cargo bench --bench comparison`. `BENCH_CLASSES` sets the size
//! of the generated ontology; without `--bench`, as under `cargo test`, a
//! small corpus runs as a smoke test. `BENCH_SUBJECT=<index>` runs only that
//! subject repeatedly, for a profiler. `BENCH_RESULTS=<path>` also writes
//! the measurements as TSV for `scripts/competitor_watch.py`.

mod c_heap;
mod codec;
mod competitors;
mod corpus;
mod equivalence;
mod measure;
mod subjects;
mod tree_sitter;

use c_heap::CHeap;
use measure::{Measurement, PeakAllocator, Results};
use subjects::Subject;

#[global_allocator]
static ALLOCATOR: PeakAllocator = PeakAllocator::new();

fn main() {
    CHeap::install();
    let corpus = corpus::Corpus::from_env();
    println!(
        "corpus: {} classes, {} bytes; snomed corpus: {} bytes",
        corpus.classes(),
        corpus.text().len(),
        corpus.snomed().document().len(),
    );
    if let Some(subject) = Subject::from_env() {
        let input = subject.prepare(&corpus);
        for _ in 0..10 {
            subject.execute(&input, &corpus);
        }
        return;
    }
    equivalence::assert_equivalent(&corpus);
    let mut results = Results::from_env();
    println!("{}", Measurement::HEADER);
    for subject in Subject::ALL {
        let measurement = Measurement::take(&ALLOCATOR, subject, &corpus);
        println!("{measurement}");
        results.record(&measurement);
    }
    results.finish();
}
