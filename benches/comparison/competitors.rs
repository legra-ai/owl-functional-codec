use std::io::Cursor;

use horned_owl::{
    io::{ParserConfiguration, StreamComponent, ofn},
    model::{HigherKinded, RcAnnotatedComponent, RcStr},
    ontology::component_mapped::ComponentMappedOntology,
};

pub type HornedOntology = ComponentMappedOntology<RcStr, RcAnnotatedComponent>;

/// horned-owl's `io::ofn` reader and writer, and horned-pest's OFN reader.
pub struct Horned;

impl Horned {
    /// Stream the document through horned-owl and count its axioms.
    pub fn count_stream(text: &str) -> usize {
        let config: ParserConfiguration<RcStr> = ParserConfiguration::default();
        ofn::reader::read_to_stream(Cursor::new(text), config)
            .map(|item| item.expect("horned-owl streams the corpus"))
            .filter(|item| match item {
                StreamComponent::Component(component) => component.component.is_axiom(),
                StreamComponent::Prefix(..) => false,
            })
            .count()
    }

    pub fn read(text: &str) -> HornedOntology {
        ofn::reader::read(&mut Cursor::new(text), ParserConfiguration::default())
            .expect("horned-owl reads the corpus")
            .0
    }

    pub fn read_pest(text: &str) -> HornedOntology {
        horned_pest::ofn::read(&mut Cursor::new(text), ParserConfiguration::default())
            .expect("horned-pest reads the corpus")
            .0
    }

    pub fn axioms(ontology: &HornedOntology) -> usize {
        ontology
            .i()
            .into_iter()
            .filter(|component| component.component.is_axiom())
            .count()
    }

    pub fn write(ontology: &HornedOntology) -> Vec<u8> {
        ofn::writer::write(Vec::new(), ontology, None).expect("horned-owl writes the corpus")
    }
}

/// snomed-owl, which parses one SNOMED CT OWL expression per call.
pub struct SnomedOwl;

impl SnomedOwl {
    pub fn count(lines: &str) -> usize {
        let mut axioms = 0;
        for line in lines.lines() {
            std::hint::black_box(snomed_owl::parse(line).expect("snomed-owl reads the corpus"));
            axioms += 1;
        }
        axioms
    }
}
