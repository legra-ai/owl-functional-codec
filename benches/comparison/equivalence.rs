use crate::{
    codec::Codec,
    corpus::Corpus,
    subjects::{Input, Subject},
};

/// Every subject of an operation must see the same axioms, and both writers
/// must emit documents that read back to the same axioms, so that the
/// comparison is fair.
pub fn assert_equivalent(corpus: &Corpus) {
    let read = Subject::CodecRead.execute(&Input::Text, corpus);
    for subject in Subject::ALL
        .into_iter()
        .filter(|subject| subject.operation() == "read")
    {
        let axioms = subject.execute(&subject.prepare(corpus), corpus);
        assert_eq!(axioms, read, "{} reads every axiom", subject.label());
    }
    let snomed = Subject::CodecReadSnomed.execute(&Input::Text, corpus);
    let competitor = Subject::SnomedOwlRead.execute(&Input::Text, corpus);
    assert_eq!(snomed, competitor, "snomed-owl reads every axiom");
    let codec = Codec::new();
    for subject in [Subject::CodecWrite, Subject::HornedOwlWrite] {
        let written = match subject.prepare(corpus) {
            Input::Events(events) => codec.write(&events),
            Input::Ontology(ontology) => crate::competitors::Horned::write(&ontology),
            Input::Text => unreachable!("writers start from parsed input"),
        };
        let text = String::from_utf8(written).expect("UTF-8 output");
        assert_eq!(
            codec.count(&text),
            read,
            "{} writes every axiom",
            subject.label()
        );
    }
}
