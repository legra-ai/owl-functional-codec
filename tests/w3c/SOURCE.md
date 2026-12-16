# OWL 2 Primer fixture

This software includes material copied from or derived from the [OWL 2 Web
Ontology Language Primer (Second Edition), 11 December 2012, section 13](https://www.w3.org/TR/2012/REC-owl2-primer-20121211/#Appendix:_The_Complete_Sample_Ontology).
Copyright © 2012 W3C® (MIT, ERCIM, Keio), All Rights Reserved.
W3C Recommendation. [W3C document license](https://www.w3.org/copyright/document-license-2023/).

`primer-section-13.ofn` contains the HTML-decoded Functional-Style Syntax
example, with NBSP replaced by ASCII space, trailing whitespace removed, and
one final newline. The SHA-256 digest of the decoded sample before this
normalization is `1279d4be4ffcca5aeaf873a4afa4561f59cb1c0adc1c1ab43959d22101179615`.
The fixture digest is `d1d986b986572595beb2e3456f4d006f7928dee82dd4203edae7921d298376f4`.

The reader refuses the first reserved prefix redeclaration in the fixture
(`xsd:`). [OWL 2 Structural Specification §3.7](https://www.w3.org/TR/2012/REC-owl2-syntax-20121211/#Functional-Style_Syntax)
prohibits redeclarations of standard prefixes. The qualification test removes
exactly the fixture's redundant `xsd:` and `owl:` declarations in memory, then
compares the complete 116-event stream with a writer round trip. The import
event preserves its IRI without loading the imported document.
