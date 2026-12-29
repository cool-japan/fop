# COOLJAPAN FOP

[![Crates.io](https://img.shields.io/crates/v/fop-cli.svg)](https://crates.io/crates/fop-cli)
[![License](https://img.shields.io/crates/l/fop-cli.svg)](LICENSE)

An XSL-FO processor in Rust. It converts [XSL-FO](https://www.w3.org/TR/xsl11/)
documents to PDF, SVG, PostScript, PNG, JPEG and plain text, without Java and
without C libraries.

It is an independent implementation, compatible with the command line of
[Apache FOP](https://xmlgraphics.apache.org/fop/). It is not a product of the
Apache Software Foundation and does not produce the same output as Apache FOP.

## Status: 0.2.0 is in development

**Check the output before you use it for real documents.** An audit after version 0.1.2
found that it could not typeset an ordinary business document correctly, although its
documentation said otherwise. Version 0.2.0 replaces the style system, the layout engine
and the output backends, and those of 0.1.x are gone; the programming interface changes with
it, see [Moving from 0.1.x](CHANGELOG.md#moving-from-01x). What works:

- parsing of XSL-FO, with warnings for input that is ignored or invalid
- styles: inheritance, expressions, shorthands and relative units for all
  properties of XSL-FO 1.1
- text in lines with fonts, colours, links, page numbers and pictures in them, in
  Japanese as well as in Latin text, and from right to left; words are divided in 34
  languages
- blocks, lists and tables with borders, padding and spaces, broken across pages with
  repeated headers, keeps, widows and orphans
- block-containers with positions and turns, floats, footnotes, and columns
- headers, footers, markers, page numbers and page masters
- pictures, SVG included
- links, bookmarks, document information, embedded files and encryption with AES-256 in PDF
- tagged PDF, with headings, lists, tables and the order of reading for screen readers, and
  files written to the rules of PDF/UA-1
- files for archives, written to the rules of PDF/A-1, PDF/A-2 and PDF/A-3. Neither these
  nor those for PDF/UA were checked with an independent validator
- the same pages as SVG, PostScript, PNG, JPEG and plain text
- long documents: each page is written and forgotten when it is finished

The most important limits:

- There is no vertical text.
- **WebAssembly has no fonts of its own** beyond the 14 standard ones, which have no
  Japanese, Cyrillic or Arabic letters; the page has to hand others over. The `fop`
  command and Python use the fonts of the system.
- Only some extensions of Apache FOP (`fox:`, `pdf:`) have an effect: rounded corners,
  descriptions of pictures and what else tagged PDF needs, named destinations, and
  embedded files.

[docs/LIMITATIONS.md](docs/LIMITATIONS.md) has the details, a table of test
results that is generated from the [acceptance corpus](tests/corpus/README.md), and what
every formatting object and property does.
[docs/README.md](docs/README.md) has the guides
[Moving from Apache FOP](docs/README.md#moving-from-apache-fop) and
[FOP as a service](docs/README.md#fop-as-a-service).

## Command line

```bash
cargo install --path crates/fop-cli

fop input.fo output.pdf
fop -fo input.fo -pdf output.pdf       # the syntax of Apache FOP
fop input.fo output.svg
fop input.fo output.pdf --stats
fop input.fo output.pdf --font-dir fonts --allow pictures --timeout 60
fop input.fo --validate-only
```

The first build needs a connection to GitHub as well as crates.io: a version of
[oxixml](https://github.com/cool-japan/oxixml) that is not published yet comes
from its repository.

XSLT (`-xml data.xml -xsl style.xsl`) is built in, and `-c fop.xconf` reads a
configuration file of Apache FOP.
Options that are not implemented are rejected with an error.
[USAGE.md](crates/fop-cli/USAGE.md) describes all of them.

## Rust

There is no single library crate yet; `fop-core`, `fop-layout` and `fop-render`
are the three steps of a conversion. The renderer calls the layout:

```rust
use fop_core::FoTreeBuilder;
use fop_render::PdfRenderer;

fn convert(xsl_fo: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let fo_tree = FoTreeBuilder::new().parse_str(xsl_fo)?;
    Ok(PdfRenderer::new().convert(&fo_tree)?)
}
```

`convert` uses the standard fonts only. With an `Engine`, a program has its own fonts,
pictures, limits and events, and `PdfRenderer::stream` writes to a file page by page; the
example `streaming` shows it. `fop_render::job::convert` does all steps in one call.

The programs in `examples/` run with `cargo run --example NAME`:

| Example | Shows |
|---|---|
| `hello_pdf` | conversion of a document to PDF |
| `output_formats` | one document as PDF, SVG, PostScript and text |
| `parse_fo_document` | the formatting object tree of a document |
| `layout_demo` | the areas of every page of a document |
| `properties`, `shorthand` | computed values and what shorthands set |
| `validation` | which element may contain which |
| `basic_types` | lengths, colours, points and standard fonts |
| `embed_font` | text in the font of a file: `cargo run --example embed_font FONT` |
| `pdf_encryption` | passwords and permissions |
| `streaming` | a PDF file that is written page by page |
| `embedding` | one engine for many documents, with limits, a deadline, events and pictures of the program |

## Python and WebAssembly

[fop-python](crates/fop-python/README.md) (package `fop2` on PyPI) and
[fop-wasm](crates/fop-wasm/README.md) (package `@cooljapan/fop` on npm) convert
XSL-FO to PDF, SVG and text, with fonts, limits and a function for warnings that the
program supplies. They have the limits above.

## Crates

| Crate | Purpose |
|---|---|
| [`fop-types`](crates/fop-types/README.md) | lengths, colours, metrics of the standard fonts, errors, diagnostics |
| [`fop-context`](crates/fop-context/README.md) | limits, cancellation, deadline and events of a job |
| [`fop-resources`](crates/fop-resources/README.md) | URIs, access to files, pictures |
| [`fop-fonts`](crates/fop-fonts/README.md) | search, choice, shaping and subsets of fonts |
| [`fop-core`](crates/fop-core/README.md) | XML and property parsing, formatting object tree |
| `fop-xslt` | XSLT transformation of XML to a formatting object tree |
| [`fop-layout`](crates/fop-layout/README.md) | layout: formatting objects to pages with positioned areas |
| [`fop-render`](crates/fop-render/README.md) | output of pages as PDF, SVG, PostScript, PNG, JPEG, text |
| [`fop-pdf-renderer`](crates/fop-pdf-renderer/README.md) | PDF reader and rasterizer for checking the output; `fop-render-pdf` command |
| [`fop-cli`](crates/fop-cli/README.md) | the `fop` command |
| [`fop-python`](crates/fop-python/README.md), [`fop-wasm`](crates/fop-wasm/README.md) | bindings |
| `fop` (this package) | examples, benchmarks and acceptance tests; no library |

## Development

Rust 1.89 or later is required, because dependencies need it.

```bash
cargo nextest run --workspace --all-features
cargo test --test corpus                                      # acceptance corpus only
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny --workspace check                                  # dependency policy, see deny.toml
fuzz/run.sh                                                   # fuzz targets; needs a nightly toolchain
```

There is no continuous integration; the two workflows in `.github` only publish
the bindings. No performance figures are given, because no comparison with
Apache FOP has been made; [benches](benches/README.md) measures the crates
themselves.

[CHANGELOG.md](CHANGELOG.md) lists the changes and [TODO.md](TODO.md) the plan.

## Sponsorship

COOLJAPAN FOP is developed by COOLJAPAN OU (Team KitaSan). You can support it on
[GitHub Sponsors](https://github.com/sponsors/cool-japan).

## License

Apache License, Version 2.0; see [LICENSE](LICENSE). [NOTICE](NOTICE) lists the
parts that are derived from Apache FOP, and has the licences of libraries that ask
for it.

Apache, Apache FOP and the Apache feather logo are trademarks of the Apache
Software Foundation.

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
