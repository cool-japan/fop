# COOLJAPAN FOP

[![Crates.io](https://img.shields.io/crates/v/fop-cli.svg)](https://crates.io/crates/fop-cli)
[![License](https://img.shields.io/crates/l/fop-cli.svg)](LICENSE)

An XSL-FO processor in Rust. It converts [XSL-FO](https://www.w3.org/TR/xsl11/)
documents to PDF, SVG, PostScript, PNG, JPEG and plain text, without Java and
without C libraries.

It is an independent implementation, compatible with the command line of
[Apache FOP](https://xmlgraphics.apache.org/fop/). It is not a product of the
Apache Software Foundation and does not produce the same output as Apache FOP.

## Status of 0.2.2

Version 0.2.2 is in development; the last release is 0.2.1 of 31 December 2026. It has the
same functions as 0.2.0, an example that combines the
`fop` command with `oxixml`, and version 0.2.1 of the `oxixml` crates.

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
  command and Python use the fonts of the system, unless `--no-system-fonts` or
  `system_fonts=False` forbids it.
- **An XML document (`-xml`) in several files**, joined by external entities, needs
  `--allow` with their directory; FOP refuses to read them otherwise.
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
brew install cool-japan/tap/fop        # macOS and Linux; or: cargo install fop-cli

fop input.fo output.pdf
fop -fo input.fo -pdf output.pdf       # the syntax of Apache FOP
fop input.fo output.svg
fop input.fo output.pdf --stats
fop input.fo output.pdf --font-dir fonts --allow pictures --timeout 60
fop input.fo --validate-only
```

XSLT (`-xml data.xml -xsl style.xsl`) is built in, and `-c fop.xconf` reads a
configuration file of Apache FOP.
Options that are not implemented are rejected with an error.
[USAGE.md](crates/fop-cli/USAGE.md) describes all of them.

## Rust

The library `fop` (this package) converts a document in one call:

```rust
use fop::{process, Context, Format, Input, Output};

fn convert(xsl_fo: &str) -> fop::Result<Vec<u8>> {
    let mut pdf = Vec::new();
    let output = Output::to_writer(Format::Pdf, &mut pdf);
    let report = process(Input::text(xsl_fo), output, &Context::new())?;
    for event in &report.events {
        eprintln!("{event}");
    }
    Ok(pdf)
}
```

- `Input` is a text, bytes, a file or a reader, and with a `Stylesheet` any XML document.
- `Output` goes to a writer, to a file, or to a function that gets each page of SVG, PNG
  and JPEG. `PdfOptions` has PDF/A, PDF/UA, tags, encryption and document information.
- `Context` has fonts, a configuration file, the access to files, limits, a timeout, a token
  for cancelling, and the receiver of events. Without settings it has the standard fonts,
  and documents can read no files.
- `Error` has a kind, a code, and the file, line and column.

The features `xslt`, `config`, `raster` (PNG and JPEG), `system-fonts`, `fs`, `hyphenation`,
`segment-icu`, `gif` and `tiff` are on by default; `woff` is not. The `fop` command, Python
and WebAssembly use this library, and it uses the crates below: `fop-core` reads a document,
`fop-layout` makes pages and `fop-render` writes them; the example `streaming` shows the
last two.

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
| `embedding` | one context for many documents, with limits, a timeout, events and pictures of the program |

The shell script [`oxixml-fop-dag.sh`](examples/oxixml-fop-dag.sh) shows the `fop` command
at work with `oxixml`, the command of [OxiXML](https://github.com/cool-japan/oxixml)
(`brew install cool-japan/tap/oxixml`): XML with XInclude, RELAX NG and Schematron, XSLT to
XSL-FO, a tagged PDF that is validated and rendered again, PDF/A-2b, PDF/UA-1, an encrypted
PDF, PostScript, SVG and text. `oxixml` checks the XSL-FO and the SVG that `fop` wrote.
Without arguments the script tests itself; `--keep-dir DIR` keeps the files.

## Python and WebAssembly

[fop-python](crates/fop-python/README.md) (package `fop2` on PyPI) has all formats and
options of the library, XSLT included.
[fop-wasm](crates/fop-wasm/README.md) (package `@cooljapan/fop` on npm) has them too, for
browsers and Node.js; the program supplies fonts, pictures, stylesheets and the
configuration file as bytes. They have the limits above.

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
| `fop` (this package) | the library with a whole conversion in one call; examples, benchmarks and acceptance tests |

## Development

Rust 1.89 or later is required, because dependencies need it. The tests of version 0.2.0
were run on Linux (x86-64) and macOS (Apple silicon), those of version 0.2.1 on Linux (ARM);
on Windows, only those of the Python package were. The newest 0.2.x is maintained, and older versions get no fixes.
[SECURITY.md](SECURITY.md) says how to report a weakness.

```bash
cargo nextest run --workspace --all-features
cargo test --test corpus                                      # acceptance corpus only
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo deny --workspace check                                  # dependency policy, see deny.toml
fuzz/run.sh                                                   # fuzz targets; needs a nightly toolchain
```

There is no continuous integration; the workflows in `.github` only build and publish: the
bindings, for Python with a test of the wheels, and the `fop` command for macOS and Linux, which
goes to the [release page](https://github.com/cool-japan/fop/releases) and from there to
Homebrew. No performance figures are given, because no comparison with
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
