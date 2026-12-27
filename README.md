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

**Do not use it for real documents yet.** An audit after version 0.1.2 found
that it could not typeset an ordinary business document correctly, although its
documentation said otherwise. The most important limits, all of which still
apply to the present state of 0.2.0:

- **Styles are not inherited.** A font size or colour applies only to the text
  directly inside the element that sets it, not to the blocks within.
- **PDF text is always black Helvetica.** `color`, `font-family`, `font-weight`
  and `font-style` have no effect. Characters outside the Windows-1252 set,
  such as Japanese, Greek or Arabic, are printed as `?`.
- **Lines can be too long.** They are broken with the widths of the font that the
  document asks for (Times, if it names none), but painted in Helvetica, so the
  text can run over the right margin.
- **Inline elements break the line.** Each `fo:inline`, `fo:basic-link` and
  `fo:page-number` starts a new line.
- **Tables do not break across pages** and have a fixed row height, and the
  blocks of a cell are painted over each other.
- **Content is lost without a warning**: `fo:wrapper`, captions of tables, and
  headers and footers in regions with a name of their own, as the DocBook
  stylesheets write them.
- **Images are not shown**, and PNG and JPEG output has no text.

Version 0.2.0 replaces the style system, the layout engine and the output
backends; the programming interface changes with it. What works today:

- parsing of XSL-FO, with warnings for input that is ignored or invalid
- blocks with absolute font sizes, line heights, `space-before`, indents,
  backgrounds and borders, and line and page breaking of plain text
- lists, headers and footers in regions with the standard names, page numbers,
  and footnotes that do not avoid the text above them
- document information, and RC4 encryption of simple documents

[docs/LIMITATIONS.md](docs/LIMITATIONS.md) has the details and a table of test
results that is generated from the [acceptance corpus](tests/corpus/README.md).

## Command line

```bash
cargo install --path crates/fop-cli

fop input.fo output.pdf
fop -fo input.fo -pdf output.pdf       # the syntax of Apache FOP
fop input.fo output.svg
fop input.fo output.pdf --stats
fop input.fo --validate-only
```

XSLT (`-xml data.xml -xsl style.xsl`) runs the external program `xsltproc`.
Options that are not implemented are rejected with an error.
[USAGE.md](crates/fop-cli/USAGE.md) describes all of them.

## Rust

There is no single library crate yet; `fop-core`, `fop-layout` and `fop-render`
are the three steps of a conversion:

```rust
use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::PdfRenderer;

fn convert(xsl_fo: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let fo_tree = FoTreeBuilder::new().parse_str(xsl_fo)?;
    let area_tree = LayoutEngine::new().layout(&fo_tree)?;
    let pdf = PdfRenderer::new().render_with_fo(&area_tree, &fo_tree)?;
    Ok(pdf.to_bytes()?)
}
```

The programs in `examples/` run with `cargo run --example NAME`:

| Example | Shows |
|---|---|
| `hello_pdf` | conversion of a document to PDF |
| `output_formats` | PDF, SVG, PostScript and text from one area tree |
| `parse_fo_document` | the formatting object tree of a document |
| `layout_demo` | the positioned areas of a document |
| `properties`, `shorthand` | property values and the expansion of shorthands |
| `validation` | which element may contain which |
| `basic_types` | lengths, colours and geometry |
| `embed_font` | text in an embedded font, with the PDF writer alone |
| `pdf_encryption` | passwords and permissions |
| `streaming` | the prototype of the streaming engine |

## Python and WebAssembly

[fop-python](crates/fop-python/README.md) (package `fop2` on PyPI) and
[fop-wasm](crates/fop-wasm/README.md) (package `@cooljapan/fop` on npm) convert
strings to PDF, SVG and text. They have the limits above; bookmarks and document
information are missing from their PDF output as well.

## Crates

| Crate | Purpose |
|---|---|
| [`fop-types`](crates/fop-types/README.md) | lengths, colours, geometry, font metrics, errors, diagnostics |
| [`fop-core`](crates/fop-core/README.md) | XML and property parsing, formatting object tree |
| [`fop-layout`](crates/fop-layout/README.md) | layout: formatting objects to positioned areas |
| [`fop-render`](crates/fop-render/README.md) | output of areas as PDF, SVG, PostScript, PNG, JPEG, text |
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
cargo deny check                                              # dependency policy, see deny.toml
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
parts that are derived from Apache FOP.

Apache, Apache FOP and the Apache feather logo are trademarks of the Apache
Software Foundation.

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
