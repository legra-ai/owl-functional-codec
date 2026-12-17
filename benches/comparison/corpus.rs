use std::fmt::Write;

use snomed_core::sctid::{ComponentType, SctId};

/// Generated documents that every compared reader accepts.
pub struct Corpus {
    classes: usize,
    text: String,
    snomed: Snomed,
}

/// A SNOMED CT OWL expression refset shaped corpus: one axiom per line for
/// snomed-owl, and the same axioms wrapped in one ontology document for us.
pub struct Snomed {
    lines: String,
    document: String,
}

impl Corpus {
    const DEFAULT_CLASSES: usize = 20_000;
    /// The size used when `cargo test --all-targets` runs the benchmark
    /// without `--bench`, as a smoke test.
    const SMOKE_CLASSES: usize = 50;
    const OBJECT_PROPERTIES: usize = 32;
    const DATA_PROPERTIES: usize = 16;

    pub fn from_env() -> Self {
        let classes = std::env::var("BENCH_CLASSES")
            .ok()
            .and_then(|value| value.parse().ok())
            .unwrap_or(if std::env::args().any(|arg| arg == "--bench") {
                Self::DEFAULT_CLASSES
            } else {
                Self::SMOKE_CLASSES
            });
        Self::generate(classes)
    }

    pub fn generate(classes: usize) -> Self {
        let mut text = String::with_capacity(classes * 700);
        text.push_str(
            "Prefix(ex:=<http://example.org/bench#>)\n\
             Ontology(<http://example.org/bench>\n",
        );
        for property in 0..Self::OBJECT_PROPERTIES {
            writeln!(
                text,
                "Declaration(ObjectProperty(ex:p{property}))\n\
                 ObjectPropertyDomain(ex:p{property} ex:C0)"
            )
            .unwrap();
        }
        for property in 0..Self::DATA_PROPERTIES {
            writeln!(
                text,
                "Declaration(DataProperty(ex:d{property}))\n\
                 DataPropertyRange(ex:d{property} <http://www.w3.org/2001/XMLSchema#integer>)"
            )
            .unwrap();
        }
        for class in 0..classes {
            Self::class(&mut text, class, classes);
        }
        text.push_str(")\n");
        Self {
            classes,
            text,
            snomed: Snomed::generate(classes),
        }
    }

    fn class(text: &mut String, class: usize, classes: usize) {
        let parent = class / 2;
        let object = class % Self::OBJECT_PROPERTIES;
        let data = class % Self::DATA_PROPERTIES;
        let filler = (class * 7 + 3) % classes;
        let sibling = (class + 1) % classes;
        writeln!(
            text,
            "Declaration(Class(ex:C{class}))\n\
             AnnotationAssertion(<http://www.w3.org/2000/01/rdf-schema#label> ex:C{class} \"Class {class}\"@en)\n\
             SubClassOf(ex:C{class} ex:C{parent})\n\
             SubClassOf(ex:C{class} ObjectSomeValuesFrom(ex:p{object} ex:C{filler}))\n\
             SubClassOf(ex:C{class} DataSomeValuesFrom(ex:d{data} <http://www.w3.org/2001/XMLSchema#integer>))\n\
             SubClassOf(ex:C{class} ObjectAllValuesFrom(ex:p{object} \
             ObjectUnionOf(ex:C{sibling} ex:C{parent})))\n\
             DisjointClasses(ex:C{class} ex:C{sibling})\n\
             Declaration(NamedIndividual(ex:i{class}))\n\
             ClassAssertion(ex:C{class} ex:i{class})\n\
             ObjectPropertyAssertion(ex:p{object} ex:i{class} ex:i{sibling})\n\
             DataPropertyAssertion(ex:d{data} ex:i{class} \"{class}\"^^<http://www.w3.org/2001/XMLSchema#integer>)"
        )
        .unwrap();
    }

    pub fn classes(&self) -> usize {
        self.classes
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn snomed(&self) -> &Snomed {
        &self.snomed
    }
}

impl Snomed {
    /// SNOMED's role group attribute.
    const ROLE_GROUP: &str = "609096000";
    const ATTRIBUTES: u64 = 16;

    fn generate(concepts: usize) -> Self {
        let mut lines = String::with_capacity(concepts * 160);
        for concept in 0..concepts as u64 {
            let id = Self::id(10_000 + concept);
            let parent = Self::id(10_000 + concept / 2);
            let attribute = Self::id(1_000 + concept % Self::ATTRIBUTES);
            let value = Self::id(10_000 + (concept * 7 + 3) % concepts as u64);
            writeln!(
                lines,
                "EquivalentClasses(:{id} ObjectIntersectionOf(:{parent} \
                 ObjectSomeValuesFrom(:{role} ObjectSomeValuesFrom(:{attribute} :{value}))))\n\
                 SubClassOf(:{id} :{parent})",
                role = Self::ROLE_GROUP,
            )
            .unwrap();
        }
        let document = format!(
            "Prefix(:=<http://snomed.info/id/>)\nOntology(<http://snomed.info/sct/900000000000207008>\n{lines})\n"
        );
        Self { lines, document }
    }

    fn id(item: u64) -> SctId {
        SctId::compose(item, ComponentType::Concept, None).expect("valid concept identifier")
    }

    pub fn lines(&self) -> &str {
        &self.lines
    }

    pub fn document(&self) -> &str {
        &self.document
    }
}
