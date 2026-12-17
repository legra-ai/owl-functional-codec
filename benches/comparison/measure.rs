use std::{
    alloc::{GlobalAlloc, Layout, System},
    fmt,
    fmt::Write as _,
    hint::black_box,
    sync::atomic::{AtomicUsize, Ordering},
    time::{Duration, Instant},
};

use crate::{corpus::Corpus, subjects::Subject};

/// System allocator that tracks live and peak heap bytes.
pub struct PeakAllocator {
    live: AtomicUsize,
    peak: AtomicUsize,
}

impl PeakAllocator {
    pub const fn new() -> Self {
        Self {
            live: AtomicUsize::new(0),
            peak: AtomicUsize::new(0),
        }
    }

    fn reset_peak(&self) -> usize {
        let live = self.live.load(Ordering::SeqCst);
        self.peak.store(live, Ordering::SeqCst);
        live
    }

    fn peak(&self) -> usize {
        self.peak.load(Ordering::SeqCst)
    }

    fn grow(&self, bytes: usize) {
        let live = self.live.fetch_add(bytes, Ordering::Relaxed) + bytes;
        self.peak.fetch_max(live, Ordering::Relaxed);
    }

    fn shrink(&self, bytes: usize) {
        self.live.fetch_sub(bytes, Ordering::Relaxed);
    }
}

// SAFETY: every call delegates to `System` with the caller's layout.
unsafe impl GlobalAlloc for PeakAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let pointer = unsafe { System.alloc(layout) };
        if !pointer.is_null() {
            self.grow(layout.size());
        }
        pointer
    }

    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        // SAFETY: forwarded unchanged.
        unsafe { System.dealloc(pointer, layout) };
        self.shrink(layout.size());
    }

    unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // SAFETY: forwarded unchanged.
        let moved = unsafe { System.realloc(pointer, layout, size) };
        if !moved.is_null() {
            if size > layout.size() {
                self.grow(size - layout.size());
            } else {
                self.shrink(layout.size() - size);
            }
        }
        moved
    }
}

/// Best-of-N time and the peak heap growth of one run.
pub struct Measurement {
    subject: Subject,
    best: Duration,
    peak_bytes: usize,
    bytes: usize,
    result: usize,
}

impl Measurement {
    const RUNS: usize = 5;
    pub const HEADER: &str = "operation    subject                          best ms     MiB/s   \
                              peak heap MiB   axioms or bytes";

    pub fn take(allocator: &PeakAllocator, subject: Subject, corpus: &Corpus) -> Self {
        let input = subject.prepare(corpus);
        let base = allocator.reset_peak();
        let result = black_box(subject.execute(&input, corpus));
        let peak_bytes = allocator.peak().saturating_sub(base);
        let best = (0..Self::RUNS)
            .map(|_| {
                let start = Instant::now();
                black_box(subject.execute(&input, corpus));
                start.elapsed()
            })
            .min()
            .unwrap_or_default();
        Self {
            subject,
            best,
            peak_bytes,
            bytes: match subject.operation() {
                "read-snomed" => corpus.snomed().document().len(),
                _ => corpus.text().len(),
            },
            result,
        }
    }
}

impl fmt::Display for Measurement {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let seconds = self.best.as_secs_f64();
        write!(
            f,
            "{:<12} {:<30} {:>9.1} {:>9.1} {:>15.1} {:>17}",
            self.subject.operation(),
            self.subject.label(),
            seconds * 1e3,
            self.bytes as f64 / seconds / (1 << 20) as f64,
            self.peak_bytes as f64 / (1 << 20) as f64,
            self.result,
        )
    }
}

/// The TSV rows for `scripts/competitor_watch.py`, written when
/// `BENCH_RESULTS` names a file.
pub struct Results {
    path: Option<String>,
    rows: String,
}

impl Results {
    pub fn from_env() -> Self {
        Self {
            path: std::env::var("BENCH_RESULTS").ok(),
            rows: String::from("operation\tsubject\tside\tnanos\tpeak_bytes\n"),
        }
    }

    pub fn record(&mut self, measurement: &Measurement) {
        let subject = measurement.subject;
        writeln!(
            self.rows,
            "{}\t{}\t{}\t{}\t{}",
            subject.operation(),
            subject.label(),
            subject.side().as_str(),
            measurement.best.as_nanos(),
            measurement.peak_bytes,
        )
        .expect("writing to a String succeeds");
    }

    pub fn finish(self) {
        if let Some(path) = self.path {
            std::fs::write(&path, self.rows).expect("BENCH_RESULTS is writable");
        }
    }
}
