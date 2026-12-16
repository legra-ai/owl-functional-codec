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
defaults to at most 1024 members, configurable with
`with_property_chain_limit`. The two object property domain and range
axioms accept a named or inverse property and a supported class expression.
`ClassAssertion` accepts a supported class expression and a named individual.
`ObjectPropertyAssertion` accepts individuals and a named or inverse
property, preserving subject and object positions. It returns ontology IDs and
axioms from `owl-structural-model` and leaves import retrieval to the caller.

The reader bounds input read-ahead to 8 KiB, with caller limits for tokens,
comments, expanded IRIs, and retained prefix count. A class axiom list is
limited to 1024 operands by default, configurable with
`FunctionalReader::with_class_operand_limit`. Errors and cancelled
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
Each expression is limited to 64 levels and 4096 nodes, including
enumeration members, data property lists and nested data ranges.
Supported axioms accept leading annotations, including nested annotations
and scoped anonymous values. Each axiom's annotations share a limit of 64
nesting levels and 4096 annotation nodes. Ontology-level annotations use the
same bounded grammar. The reader and writer emit or accept one
`Event::OntologyAnnotation` per top-level annotation, between imports and
axioms. `AnnotationAssertion`, `SubAnnotationPropertyOf`,
`AnnotationPropertyDomain`, and `AnnotationPropertyRange` use the same
axiom annotations. Annotation assertions accept IRI or scoped anonymous
subjects and IRI, literal, or scoped anonymous values.

`FunctionalWriter` accepts the same events and writes each IRI as an
abbreviated IRI with the longest declared prefix whose local part is a
SPARQL 1.0 `PN_LOCAL`, or as a full `<IRI>` otherwise. It never abbreviates
with the undeclared standard prefixes. Prefix declaration, expansion and
abbreviation use the `PrefixMap` of
[`iri-namespace`](https://crates.io/crates/iri-namespace) with
`NameSyntax::OwlFunctional`. The writer writes
all six declaration forms and the reader's class and property axioms, preserving
the source order and repeated list operands in the shared model.
It buffers one bounded UTF-8 event and awaits the Tokio sink before accepting
another. Prefixes must precede the ontology header, and imports must precede
axioms. A successful `End` closes the document and flushes the sink. Output
errors and interrupted writes stop the writer and may leave a partial event.
Validation failures are reported before writing any bytes for that event.
The reader and writer default to 1024 operands for n-ary class, object
property, data property and individual axioms, and for object property
chains. Configure class axiom and chain limits on both sides when using
non-default limits.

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
The reader accepts up to 1024 individuals per axiom.

`DataPropertyAssertion` and `NegativeDataPropertyAssertion` support named properties and individuals. Values can be plain strings, typed literals, or language-tagged strings.

`DataPropertyDomain`, `DataPropertyRange`, `FunctionalDataProperty`, and `SubDataPropertyOf` support named operands. Domains use the supported class-expression grammar. DataPropertyRange and DatatypeDefinition support named datatypes and nested DataUnionOf, DataIntersectionOf, and DataComplementOf. Reader and writer bound each data range to 64 levels and 4096 nodes. DataOneOf and DatatypeRestriction share the literal codec, retaining exact lexical forms and facet IRIs. Each enumeration value or facet/literal pair counts toward the 4096-node budget.

`EquivalentDataProperties` and `DisjointDataProperties` preserve operand order and repeated occurrences. The reader accepts up to 1024 properties per axiom.

`EquivalentObjectProperties` and `DisjointObjectProperties` preserve operand order and repeats, including inverse expressions. The reader accepts up to 1024 properties per axiom. `NegativeObjectPropertyAssertion` supports individuals and named or inverse properties.

`HasKey` accepts a supported class expression and separate object and data property groups. One group may be empty, but the key must have at least one property. The groups share a 1024-operand limit. Object properties may be inverse expressions.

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
