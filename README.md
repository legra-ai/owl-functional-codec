# owl-functional-codec

Rust reader and writer for a subset of OWL 2 Functional-Style Syntax.

`FunctionalReader` pulls UTF-8 document events from a Tokio reader. The first
slice handles prefix declarations, named or anonymous ontology headers,
version IRIs, import declarations, all six entity declaration forms, and
`SubClassOf`, `EquivalentClasses`, `DisjointClasses`, and
`DisjointUnion` with supported class expressions. The defined class in
`DisjointUnion` must be named. It also supports all seven unary
object-property characteristic axioms, including a named property or
an `ObjectInverseOf` expression. `SubObjectPropertyOf` and
`InverseObjectProperties` support those same operands. `SubObjectPropertyOf` also accepts ordered
`ObjectPropertyChain` operands with named or inverse members. Reading a chain
takes as many members as `StructureLimits` allows. The two object property domain and range
axioms accept a named or inverse property and a supported class expression.
`ClassAssertion` accepts a supported class expression and a named individual.
`ObjectPropertyAssertion` accepts individuals and a named or inverse
property, preserving subject and object positions. It returns ontology IDs and
axioms from `owl-structural-model` and leaves import retrieval to the caller.

The reader bounds input read-ahead to 8 KiB by default (see
[Memory](#memory)), with caller limits for tokens,
comments, expanded IRIs, and retained prefix count. A class axiom list is
limited to what `StructureLimits` allows. Errors and cancelled
reads stop the reader. To accept a complete document, require the `End`
event, which verifies that the closing ontology parenthesis is followed only
by whitespace or comments and EOF.

This slice follows the [2012 OWL 2 grammar](https://www.w3.org/TR/2012/REC-owl2-syntax-20121211/#Functional-Style_Syntax)
and its [SPARQL 1.0 abbreviated IRI grammar](https://www.w3.org/TR/2008/REC-rdf-sparql-query-20080115/#rPNAME_LN).
Named and nested `ObjectIntersectionOf`, `ObjectUnionOf`, and
`ObjectComplementOf` class operands share a parser and writer across
axioms. Object restrictions support some and all values, has value, has self,
and minimum, maximum and exact cardinalities. The codec also supports
`ObjectOneOf` with named or scoped anonymous individuals. An unqualified object cardinality
uses `owl:Thing` in the shared model. The writer omits that filler.
Data restrictions support some and all values, has value, and minimum,
maximum and exact cardinalities. Property lists retain order and repeated
positions. Datatype arity is a semantic validation concern. An unqualified
data cardinality uses `rdfs:Literal` in the model and omits it in output.
`StructureLimits` bounds the levels and nodes of each expression, including
enumeration members, data property lists and nested data ranges.
Supported axioms accept leading annotations, including nested annotations
and scoped anonymous values. Each axiom's annotations share a limit on
nesting levels and annotation nodes. Ontology-level annotations use the
same bounded grammar. The reader and writer emit or accept one
`Event::OntologyAnnotation` per top-level annotation, between imports and
axioms. `AnnotationAssertion`, `SubAnnotationPropertyOf`,
`AnnotationPropertyDomain`, and `AnnotationPropertyRange` use the same
axiom annotations. Annotation assertions accept IRI or scoped anonymous
subjects and IRI, literal, or scoped anonymous values.

`FunctionalWriter` accepts the same events and writes each IRI as an
abbreviated IRI with the longest declared prefix whose local part is a
SPARQL 1.0 `PN_LOCAL`, or as a full `<IRI>` otherwise. The addresses of the
ontology, its version and its imports are always written in full, as other
tools do: `Ontology(<http://example.com/shop>`. The standard prefixes
`rdf`, `rdfs`, `owl` and `xsd` need no declaration: OWL 2 predefines them, and
a document must not declare them. The writer refuses such a declaration.
Prefix declaration, expansion and abbreviation use the `PrefixMap` of
[`iri-namespace`](https://crates.io/crates/iri-namespace) with
`NameSyntax::OwlFunctional`. The writer writes
all six declaration forms and the reader's class and property axioms, preserving
the source order and repeated list operands in the shared model.
It buffers one bounded UTF-8 event and awaits the Tokio sink before accepting
another. Prefixes must precede the ontology header, and imports must precede
axioms. A successful `End` closes the document and flushes the sink. Output
errors and interrupted writes stop the writer and may leave a partial event.
Validation failures are reported before writing any bytes for that event.
The reader and writer have the same [structure limits](#structure-limits) by
default. When you change them, change them on both sides.

## Structure limits

`StructureLimits` says how long the lists of an event may be, how deep it may
nest and how many nodes it may have. The defaults take the axioms of large
ontologies, such as a `DifferentIndividuals` with 100,000 members; what an
event takes in memory is limited in bytes. `FunctionalReader` and
`FunctionalWriter` take other limits with `with_structure_limits`.

## Memory

`FunctionalReader::with_memory_budget` sets how many bytes the reader's input
buffer may take. The budget changes speed and memory, never which events are
read or when one is returned: an event is returned as soon as its bytes have
arrived, whatever the size of the buffer.

`MemoryBudget` and `MemoryBudgetError` come from
[`memory-budget`](https://docs.rs/memory-budget/latest/memory_budget/reader/),
which the other codecs share. The default is 8 KiB. The smallest budget is
512 bytes, and less is refused with `MemoryBudgetError`. A larger budget
starts at 8 KiB and doubles only while reads fill the buffer, so a slow
source never pays for it.

Time relative to the default, and peak heap, for a generated document of
11.4 MB (median of six hosted runners: AMD EPYC 9V74, Intel Xeon 6975P-C and
8370C, Neoverse-V3):

| Budget | Time, in memory | Time, `tokio::fs` | Peak heap, in memory | Peak heap, `tokio::fs` |
| ---: | ---: | ---: | ---: | ---: |
| 512 B | 1.06 | 3.2 | 6.7 KB | 7.6 KB |
| 1 KiB | 1.03 | 2.1 | 8.2 KB | 9.3 KB |
| 4 KiB | 1.01 | 1.16 | 13.3 KB | 17.4 KB |
| 8 KiB (default) | 1.00 | 1.00 | 17.4 KB | 25.6 KB |
| 16 KiB | 1.00 | 0.93 | 25.6 KB | 42.3 KB |
| 32 KiB | 1.00 | 0.89 | 42.0 KB | 74.8 KB |
| 64 KiB | 1.00 | 0.87 | 74.8 KB | 140 KB |
| 128 KiB | 0.99 | 0.86 | 140 KB | 271 KB |

In memory a larger buffer gains nothing. Every read of a `tokio::fs::File` is
a round trip to another thread, so there it pays, and the file holds a buffer
of the same size.

The budget is not a cap on the reader's heap. These parts depend on the
document and come on top of it:

| Memory | Limit |
| --- | --- |
| A token that crosses the end of the input buffer | `Limits::token_bytes` |
| The prefix table, with the four standard prefixes | `Limits::prefixes` |
| The event being read | `with_event_bytes_limit`, and the operand, nesting and node limits above |

A `Vec` that grows may take twice what it holds, and more for the moment it
moves.

### Many files

`FunctionalReader::into_buffers` drops the source and all state of its
document and returns its `ReaderBuffers`; `FunctionalReader::with_buffers`
reads another document in them. Nothing of the earlier document carries over,
also when it failed or was abandoned.

```rust
use owl_functional_codec::{Event, FunctionalReader, Limits, ReadError, ReaderBuffers};
use tokio::fs::File;

async fn count_axioms(files: Vec<File>, limits: Limits) -> Result<usize, ReadError> {
    let mut buffers = ReaderBuffers::new();
    let mut axioms = 0;
    for file in files {
        let mut reader = FunctionalReader::with_buffers(file, limits, buffers);
        while let Some(event) = reader.next_event().await? {
            axioms += usize::from(matches!(event, Event::Axiom(_)));
        }
        buffers = reader.into_buffers();
    }
    Ok(axioms)
}
```

Reuse saves 21 allocations per document. In memory that is about 7 % of the
time for a document of 0.7 KB and 2 % at 0.7 to 6 KB. Through `tokio::fs`
opening and reading the file hides it (1 %). There, reading a file known to be small with
one `tokio::fs::read` and parsing it from memory takes a third less time.

## Comments

Comments are not part of an ontology. `FunctionalReader::comments` tells how
many the reader has passed and where the first one is, so that a program can
warn before it writes a document without them.

`FunctionalReader::with_comments` keeps them, and `take_comments` hands over
each one with its `CommentPlace`: at the top of the document, above an event,
within it, beside it at the end of its line, or below everything. Events have
numbers, so a comment can go along when a program changes the order of the
axioms. `Comment::is_detached` tells whether an empty line follows. An event
is still returned as soon as its last byte has arrived, so a comment beside it
comes with the next event.

```rust
use std::num::NonZeroUsize;

use owl_functional_codec::{CommentPlace, EventNumber, FunctionalReader, Limits, ReadError};

async fn comments() -> Result<(), ReadError> {
    let document = "Ontology(<urn:o>\n# People.\nDeclaration(Class(<urn:Person>)) # new\n)";
    let size = |bytes| NonZeroUsize::new(bytes).expect("not zero");
    let limits = Limits { token_bytes: size(64 << 10), prefixes: 256 };
    let mut reader =
        FunctionalReader::new(document.as_bytes(), limits).with_comments(size(1 << 20));
    let mut places = Vec::new();
    while reader.next_event().await?.is_some() {
        for (place, comment) in reader.take_comments() {
            places.push((place, comment.text().to_owned()));
        }
    }
    let person = EventNumber::new(1);
    assert_eq!(
        places,
        [
            (CommentPlace::Above(person), " People.".to_owned()),
            (CommentPlace::Beside(person), " new".to_owned()),
        ]
    );
    Ok(())
}
```

`FunctionalWriter::write_commented` writes an event with the comments above and
beside it, and `write_comments` those of the document, before its first event
and after its last. They come back with the same text and place. Only a comment
within an event goes above it, because the place does not tell at which operand
it stood.

A comment ends with its line in this syntax, so one of several lines becomes as
many comments, and only one of a single line has room beside an event. The
others go above it.

`write_empty_line` sets apart groups of axioms. It writes nothing where an empty
line is already, so a program can ask for one before every group.

## Long axioms

The writer puts each axiom on one line. `FunctionalWriter::with_line_width` opens
an axiom, or an annotation of the ontology, that is longer than so many
characters. The rules are fixed, and made so that a small change in an axiom
changes few lines:

1. What fits on one line stays on one line. The limit counts characters, not
   bytes, and the indentation too. A comment beside the axiom does not count.
2. Otherwise the name and its bracket end the line, each part has a line of its
   own, indented by four spaces, and so has the closing bracket.
3. The same goes for each part. Whether it fits depends only on its own text and
   its indentation, not on its neighbours.
4. Some things stay together, even on a line that is too long: a name, a number,
   a literal, an inverse property, a declaration; the number and the first
   property of a restriction, on its opening line; the property, subject and
   value of an assertion or annotation; a facet and its value.
5. A text is never changed. If it has a line break, what it stands in does not
   fit.

A nested axiom with a limit of 120 characters. Another operand adds one line, wherever
it goes:

```text
SubClassOf(
    ex:Teapot
    ObjectIntersectionOf(
        ex:Pot
        ObjectSomeValuesFrom(ex:hasPart
            ObjectIntersectionOf(
                ex:Spout
                ObjectSomeValuesFrom(ex:madeOf ex:Clay)
                ObjectSomeValuesFrom(ex:connectedTo ex:TeapotBody)
            )
        )
        ObjectExactCardinality(1 ex:hasPart ex:Lid)
    )
)
```

The last part of this one fits, so it stays whole:

```text
EquivalentClasses(
    ex:TeaDrinker
    ex:PersonWhoDrinksTea
    ObjectIntersectionOf(ex:Person ObjectSomeValuesFrom(ex:drinks ObjectUnionOf(ex:BlackTea ex:GreenTea ex:WhiteTea)))
)
```

Annotations come on lines of their own:

```text
SubClassOf(
    Annotation(rdfs:comment "Agreed with the shop on 3 March.")
    Annotation(dcterms:source <https://example.com/shop/rules>)
    ex:Teapot
    ObjectSomeValuesFrom(ex:hasPart ex:Lid)
)
```

A long text is not divided, so opening the first of these would not help:

```text
AnnotationAssertion(skos:definition ex:Teapot "A pot with a spout, a lid and a handle, in which tea is brewed and from which it is poured into cups."@en)
AnnotationAssertion(
    Annotation(dcterms:source <https://example.com/shop/glossary>)
    skos:definition ex:Teapot "A pot with a spout, a lid and a handle, in which tea is brewed and from which it is poured into cups."@en
)
```

An opened axiom reads back as the same axiom, and writing that again gives the
same text. The added line breaks and spaces count for
`WriteLimits::event_bytes`.

## As a format for any program

A loader or a validator that takes any `OntologyFormat` of `owl-structural-model`
needs no codec of its own. With the feature `format`, `FunctionalFormat` is that format for
Functional-Style Syntax:

```toml
owl-functional-codec = { version = "0.0", features = ["format"] }
```

It gives the header first and then the annotations and axioms as a stream with
back-pressure. An error has its line, and the error of this crate as its cause; a
document that is too large for the limits is an error of the kind `Limit`.

## Untrusted input

The reader can be handed a document from an unknown sender. Every such
document ends in events or a typed error, within these limits:

| Limit | Default | Set with |
| --- | --- | --- |
| Bytes of a token, a comment or an expanded IRI | none, always given | `Limits::token_bytes` |
| Prefix declarations | none, always given | `Limits::prefixes` |
| Bytes of comments that are held | nothing is held, or as given | `with_comments` |
| Bytes of one event | 64 MiB, or four times `token_bytes` if that is more | `with_event_bytes_limit` |
| Operands of a class axiom | 1,048,576 | `StructureLimits::with_class_operands` |
| Members of a property chain | 1,048,576 | `StructureLimits::with_chain_members` |
| Operands of other lists and keys | 1,048,576 | `StructureLimits::with_list_operands` |
| Nesting of an expression or a data range | 64, at most 256 | `StructureLimits::with_expression_depth` |
| Nodes of an expression or a data range | 1,048,576 | `StructureLimits::with_expression_nodes` |
| Nesting of annotations | 64, at most 256 | `StructureLimits::with_annotation_depth` |
| Annotations of an axiom | 1,048,576 | `StructureLimits::with_annotation_nodes` |

The event limit counts what the reader has to hold, not what was sent: a
prefixed name counts with its namespace, so a few bytes that stand for a long
IRI count in full. Each name, literal and nested expression counts 256 bytes
more for the structure around it. A server that reads many documents at once
should set a lower limit than the default.

The number of events has no limit, and neither has the length of the document:
limit the source for that. Text in an error, such as an unknown prefix, is at
most one token. Time is proportional to the length of the document after
expansion, also when it arrives a byte at a time.

`FunctionalReader::error_position` returns the byte offset and line at which
reading failed, whatever the reads of the source were. `event_position` returns
where the last event starts, for a message about an axiom that could be read.

The futures of `next_event` and `write_event` are `Send` for a source or sink
that is. Dropping one that was polled and is not ready loses a part of an
event, so every later call returns `Stopped`; no wrong data follows.

```rust
use std::num::NonZeroUsize;

use owl_functional_codec::{Event, FunctionalReader, Limits};
use tokio::io::{AsyncRead, AsyncReadExt};

async fn check_upload(upload: impl AsyncRead + Unpin + Send) -> Result<usize, String> {
    let size = |bytes| NonZeroUsize::new(bytes).expect("not zero");
    let limits = Limits { token_bytes: size(64 << 10), prefixes: 256 };
    let mut reader = FunctionalReader::new(upload.take(100 << 20), limits)
        .with_event_bytes_limit(size(4 << 20));
    let mut axioms = 0;
    loop {
        match reader.next_event().await {
            Ok(Some(event)) => axioms += usize::from(matches!(event, Event::Axiom(_))),
            Ok(None) => return Ok(axioms),
            Err(error) => {
                return Err(match reader.error_position() {
                    Some(position) => format!("{position}: {error}"),
                    None => error.to_string(),
                });
            }
        }
    }
}
```

## Standards and conformance targets

Read and write [OWL 2 Functional-Style Syntax, Second Edition](https://www.w3.org/TR/owl2-syntax/).

The shared RDF stack targets full [RDF 1.1](https://www.w3.org/TR/rdf11-concepts/) and
[RDF 1.2](https://www.w3.org/TR/rdf12-concepts/) support. Each RDF codec will
track applicable syntax, processing and round-trip evidence separately by
revision. Use pinned specification snapshots and official test suites, and
record draft revisions and unsupported cases explicitly. OWL codecs and
validators follow their OWL 2 specifications. The mapper owns conversion
between OWL structural values and RDF graphs.

These are implementation targets. Conformance will be reported with test evidence.

## Related projects

- [rdf-line-codec](https://github.com/legra-ai/rdf-line-codec)
- [rdf-turtle-codec](https://github.com/legra-ai/rdf-turtle-codec)
- [rdf-xml-codec](https://github.com/legra-ai/rdf-xml-codec)
- [rdf-jsonld-codec](https://github.com/legra-ai/rdf-jsonld-codec)
- [rdf-rdfa-codec](https://github.com/legra-ai/rdf-rdfa-codec)
- [owl-xml-codec](https://github.com/legra-ai/owl-xml-codec)
- [owl-manchester-codec](https://github.com/legra-ai/owl-manchester-codec)
- [owl-rdf-mapping](https://github.com/legra-ai/owl-rdf-mapping)
- [owl-profile-validator](https://github.com/legra-ai/owl-profile-validator)

See the [OWL ecosystem map](https://github.com/legra-ai/owl-structural-model/blob/main/ECOSYSTEM.md).

The codec reads and writes SameIndividual and DifferentIndividuals, preserving
source order and repeated occurrences.
`StructureLimits` bounds the individuals per axiom.

`DataPropertyAssertion` and `NegativeDataPropertyAssertion` support named properties and individuals. Values can be plain strings, typed literals, or language-tagged strings.

Other tools write a literal also with the datatype `rdf:PlainLiteral`, and then its language is in
the text. The reader gives the literal that it stands for, so that `"tea"@en` is one literal,
however it was written:

| Written | Literal |
| --- | --- |
| `"tea@en"^^rdf:PlainLiteral` | `"tea"@en` |
| `"tea@"^^rdf:PlainLiteral` | `"tea"` |
| `"tea"^^rdf:PlainLiteral` | `"tea"` |
| `"jane.doe@example.com"^^rdf:PlainLiteral` | `"jane.doe@example.com"` |

The writer never writes this datatype for a literal. The datatype itself, such as the range of a
property, stays. By its
[specification](https://www.w3.org/TR/rdf-plain-literal/#Definition_of_the_rdf:PlainLiteral_Datatype)
each text has an `@`, and a language tag or nothing after the last one. So the last two rows are
not valid. The reader accepts them because programs write them.

`"jane@home"^^rdf:PlainLiteral` is `"jane"@home`, because `home` is a well-formed language tag.
The OWL API also splits the address, into `jane.doe` in the language `example.com`. This reader does
not, on purpose: that is no language tag.

`DataPropertyDomain`, `DataPropertyRange`, `FunctionalDataProperty`, and `SubDataPropertyOf` support named operands. Domains use the supported class-expression grammar. DataPropertyRange and DatatypeDefinition support named datatypes and nested DataUnionOf, DataIntersectionOf, and DataComplementOf. `StructureLimits` bounds the levels and nodes of each data range. DataOneOf and DatatypeRestriction share the literal codec, retaining exact lexical forms and facet IRIs. Each enumeration value or facet/literal pair counts as a node.

`EquivalentDataProperties` and `DisjointDataProperties` preserve operand order and repeated occurrences.

`EquivalentObjectProperties` and `DisjointObjectProperties` preserve operand order and repeats, including inverse expressions. `NegativeObjectPropertyAssertion` supports individuals and named or inverse properties.

`HasKey` accepts a supported class expression and separate object and data property groups. One group may be empty, but the key must have at least one property. The groups share one operand limit. Object properties may be inverse expressions.

Anonymous individuals require a caller-owned scope supplied through
`FunctionalReader::with_blank_node_scope`. Equal labels refer to the same
individual within that scope. The reader validates the OWL 2 node-ID syntax
against SPARQL 1.0 blank node labels and bounds the supplied scope by the
token byte limit. The writer emits labels without their scope and requires
all anonymous individuals in a document to share one scope. It validates
labels and scope consistency before emitting an event.

The [pinned OWL 2 Primer example](tests/w3c/SOURCE.md) exercises 111 axioms
and compares the complete structural event stream after writing and parsing
again. The fixture test removes the example's two redundant standard-prefix
declarations and separately verifies that the reader rejects the first such
declaration. A duplex test withholds the document tail until the first axiom
is delivered and checks that dropping the reader closes the source.
