//! Tokens that cross read-ahead chunk boundaries lex exactly as tokens that
//! lie inside one chunk.

use std::{
    io,
    num::NonZeroUsize,
    pin::Pin,
    task::{Context, Poll},
};

use owl_functional_codec::{Event, FunctionalReader, Limits};
use tokio::io::{AsyncRead, ReadBuf};

const PRIMER: &str = include_str!("w3c/primer-section-13.ofn");
const EXTRA: &str = "Prefix(:=<http://example.org/x#>)\n\
    Ontology(<http://example.org/x>\n\
    # a comment between axioms\n\
    AnnotationAssertion(rdfs:label :c \"say \\\"hi\\\"\"@en-GB)\n\
    AnnotationAssertion(rdfs:comment :c \"typed\"^^xsd:string)\n\
    SubClassOf(:averyveryverylongclassnamethatdoesnotfitinline :c)\n\
    )\n";

/// Class expressions the buffered parser accepts, and nearby ones it
/// leaves to the awaiting parser, in every operand position.
const CLASSES: &str = "Prefix(:=<http://example.org/c#>)\n\
    Ontology(<http://example.org/c>\n\
    Declaration(Class(:A))\n\
    SubClassOf(:A ObjectIntersectionOf(:B ObjectSomeValuesFrom(:r ObjectAllValuesFrom(:s :C))))\n\
    SubClassOf(ObjectUnionOf(:A <http://example.org/c#B>) ObjectComplementOf(:C))\n\
    EquivalentClasses(:A ObjectIntersectionOf(:B ObjectSomeValuesFrom(:r ObjectSomeValuesFrom(:t :D))))\n\
    EquivalentClasses( :A  ObjectSomeValuesFrom( ObjectInverseOf(:r) :B ) )\n\
    DisjointClasses(:A ObjectMinCardinality(2 :r :B) ObjectExactCardinality(1 :r))\n\
    DisjointClasses(:A :B ObjectUnionOf(:C :D))\n\
    SubClassOf(Annotation(rdfs:comment \"annotated\") :A :B)\n\
    EquivalentClasses(Annotation(rdfs:comment \"annotated\") :A :B)\n\
    DisjointUnion(:A ObjectHasValue(:r :i) ObjectOneOf(:i :j) ObjectHasSelf(:r))\n\
    SubClassOf(:A # a comment inside an axiom\n\
      ObjectSomeValuesFrom(:r owl:Thing))\n\
    SubClassOf(:averyveryverylongclassnamethatdoesnotfitinline ObjectComplementOf(ObjectUnionOf(:A :B)))\n\
    )\n";

/// Yields its text a few bytes per read, the count cycling through
/// `1..=period`, so every token boundary eventually falls inside a token.
struct Chunked<'a> {
    text: &'a [u8],
    period: usize,
    next: usize,
}

impl AsyncRead for Chunked<'_> {
    fn poll_read(
        mut self: Pin<&mut Self>,
        _: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        let size = (self.next % self.period + 1)
            .min(self.text.len())
            .min(buf.remaining());
        let (head, tail) = self.text.split_at(size);
        buf.put_slice(head);
        self.text = tail;
        self.next += 1;
        Poll::Ready(Ok(()))
    }
}

fn limits() -> Limits {
    Limits {
        token_bytes: NonZeroUsize::new(4096).unwrap(),
        prefixes: 4,
    }
}

async fn events<R: AsyncRead + Unpin + Send>(source: R) -> Vec<Event> {
    let mut reader = FunctionalReader::new(source, limits());
    let mut parsed = Vec::new();
    while let Some(event) = reader.next_event().await.unwrap() {
        parsed.push(event);
    }
    parsed
}

#[tokio::test]
async fn chunked_input_reads_the_same_events() {
    let primer = PRIMER.replace(" Prefix(xsd:=<http://www.w3.org/2001/XMLSchema#>)\n", "");
    let primer = primer.replace(" Prefix(owl:=<http://www.w3.org/2002/07/owl#>)\n", "");
    for text in [primer.as_str(), EXTRA, CLASSES] {
        let whole = events(text.as_bytes()).await;
        assert!(whole.len() > 2);
        for period in [1, 2, 3, 5, 7, 13] {
            let chunked = Chunked {
                text: text.as_bytes(),
                period,
                next: 0,
            };
            assert_eq!(events(chunked).await, whole, "period {period}");
        }
    }
}

/// Every outcome until the first error, rendered for comparison.
async fn outcomes<R: AsyncRead + Unpin + Send>(source: R) -> Vec<String> {
    let mut reader = FunctionalReader::new(source, limits());
    let mut seen = Vec::new();
    loop {
        match reader.next_event().await {
            Ok(Some(event)) => seen.push(format!("{event:?}")),
            Ok(None) => return seen,
            Err(error) => {
                seen.push(format!("error: {error:?}"));
                return seen;
            }
        }
    }
}

#[tokio::test]
async fn malformed_class_expressions_fail_alike_buffered_or_not() {
    let header = "Prefix(:=<http://example.org/c#>)\nOntology(<http://example.org/c>\n";
    for axiom in [
        "SubClassOf(:A ObjectIntersectionOf(:B))",
        "SubClassOf(:A ObjectComplementOf(:B :C))",
        "SubClassOf(:A ObjectSomeValuesFrom(:r))",
        "SubClassOf(:A ObjectSomeValuesFrom(:r :B :C))",
        "SubClassOf(:A ObjectSomeValuesFrom(Class :B))",
        "SubClassOf(:A unknown:B)",
        "SubClassOf(:A :B.)",
        "SubClassOf(:A ObjectUnionOf :B)",
        "EquivalentClasses(:A)",
        "EquivalentClasses()",
        "SubClassOf(:A :B :C)",
        "SubClassOf(:A)",
        "DisjointClasses(:A ObjectComplementOf(:B)",
        "EquivalentClasses(:A ))",
        "EquivalentClasses(:A NoSuchConstructor(:B))",
    ] {
        let text = format!("{header}{axiom}\n)\n");
        let whole = outcomes(text.as_bytes()).await;
        assert!(
            whole.last().is_some_and(|last| last.starts_with("error")),
            "{axiom}"
        );
        for period in [1, 2, 3, 7] {
            let chunked = Chunked {
                text: text.as_bytes(),
                period,
                next: 0,
            };
            assert_eq!(outcomes(chunked).await, whole, "{axiom}, period {period}");
        }
    }
}
