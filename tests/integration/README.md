# Integration tests

`cargo test --test integration` runs documents through parsing, layout and output
with the library.

Most of these tests check only that a conversion succeeds and that the output is
not empty or has the right file header. They do **not** show that the output is
correct. Tests of the content are in

- [`tests/corpus`](../corpus/README.md): whole documents, with positions, fonts,
  colours and links that are derived from the XSL-FO Recommendation
- `pdf_output_regressions.rs`: painted text, lines and fills in small documents
- `regression_tests.rs` and `verify_tests.rs`: text that `fop-pdf-renderer` reads
  back from the PDF file

Add new tests to the corpus or to `pdf_output_regressions.rs`, and check content,
positions or values. The names `conformance_*` do not mean that a feature
conforms to the Recommendation.

`fixtures/` holds documents for these tests. They came with version
0.1.0, the first commit of the repository, and have no other record of their origin.
No sign was found that they were copied from another project, but this has not
been proved. New documents belong in the corpus, where the origin is required.
