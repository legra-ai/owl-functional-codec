use owl_functional_codec::Event;

use crate::{
    codec::Codec,
    competitors::{Horned, HornedOntology, SnomedOwl},
    corpus::Corpus,
    tree_sitter::TreeSitter,
};

/// One measured operation.
#[derive(Clone, Copy)]
pub enum Subject {
    CodecRead,
    CodecReadCollect,
    HornedOwlStream,
    HornedOwlRead,
    HornedPestRead,
    TreeSitterRead,
    CodecWrite,
    HornedOwlWrite,
    CodecReadSnomed,
    SnomedOwlRead,
}

/// Which implementation a subject measures.
#[derive(Clone, Copy)]
pub enum Side {
    Ours,
    Competitor,
}

/// The parsed input a writer starts from, prepared outside the measurement.
pub enum Input {
    Text,
    Events(Vec<Event>),
    Ontology(Box<HornedOntology>),
}

impl Subject {
    pub const ALL: [Self; 10] = [
        Self::CodecRead,
        Self::CodecReadCollect,
        Self::HornedOwlStream,
        Self::HornedOwlRead,
        Self::HornedPestRead,
        Self::TreeSitterRead,
        Self::CodecWrite,
        Self::HornedOwlWrite,
        Self::CodecReadSnomed,
        Self::SnomedOwlRead,
    ];

    /// The subject chosen by its index in `ALL` through `BENCH_SUBJECT`.
    pub fn from_env() -> Option<Self> {
        let index: usize = std::env::var("BENCH_SUBJECT").ok()?.parse().ok()?;
        Self::ALL.get(index).copied()
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::CodecRead => "owl-functional-codec",
            Self::CodecReadCollect => "owl-functional-codec+Vec",
            Self::HornedOwlStream => "horned-owl 7.1 ofn stream",
            Self::HornedOwlRead => "horned-owl 7.1 ofn",
            Self::HornedPestRead => "horned-pest 0.2 ofn",
            Self::TreeSitterRead => "tree-sitter-owl-fn 1.5 (syntax tree)",
            Self::CodecWrite => "owl-functional-codec",
            Self::HornedOwlWrite => "horned-owl 7.1 ofn",
            Self::CodecReadSnomed => "owl-functional-codec",
            Self::SnomedOwlRead => "snomed-owl 0.62",
        }
    }

    /// Subjects with the same operation run on the same corpus and produce
    /// equivalent output.
    pub fn operation(self) -> &'static str {
        match self {
            Self::CodecWrite | Self::HornedOwlWrite => "write",
            Self::CodecReadSnomed | Self::SnomedOwlRead => "read-snomed",
            _ => "read",
        }
    }

    pub fn side(self) -> Side {
        match self {
            Self::CodecRead | Self::CodecReadCollect | Self::CodecWrite | Self::CodecReadSnomed => {
                Side::Ours
            }
            _ => Side::Competitor,
        }
    }

    pub fn prepare(self, corpus: &Corpus) -> Input {
        match self {
            Self::CodecWrite => Input::Events(Codec::new().events(corpus.text())),
            Self::HornedOwlWrite => Input::Ontology(Box::new(Horned::read(corpus.text()))),
            _ => Input::Text,
        }
    }

    /// Run once and return the number of axioms read or bytes written.
    pub fn execute(self, input: &Input, corpus: &Corpus) -> usize {
        match (self, input) {
            (Self::CodecRead, _) => Codec::new().count(corpus.text()),
            (Self::CodecReadCollect, _) => Codec::axioms(&Codec::new().events(corpus.text())),
            (Self::HornedOwlStream, _) => Horned::count_stream(corpus.text()),
            (Self::HornedOwlRead, _) => Horned::axioms(&Horned::read(corpus.text())),
            (Self::HornedPestRead, _) => Horned::axioms(&Horned::read_pest(corpus.text())),
            (Self::TreeSitterRead, _) => TreeSitter::axioms(corpus.text()),
            (Self::CodecWrite, Input::Events(events)) => Codec::new().write(events).len(),
            (Self::HornedOwlWrite, Input::Ontology(ontology)) => Horned::write(ontology).len(),
            (Self::CodecReadSnomed, _) => Codec::new().count(corpus.snomed().document()),
            (Self::SnomedOwlRead, _) => SnomedOwl::count(corpus.snomed().lines()),
            _ => unreachable!("prepare supplies the matching input"),
        }
    }
}

impl Side {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ours => "ours",
            Self::Competitor => "competitor",
        }
    }
}
