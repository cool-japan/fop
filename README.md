# FOP — Pure Rust XSL-FO Processor

[![Crates.io](https://img.shields.io/crates/v/fop.svg)](https://crates.io/crates/fop)
[![docs.rs](https://img.shields.io/docsrs/fop-core)](https://docs.rs/fop-core)
[![License](https://img.shields.io/crates/l/fop.svg)](LICENSE)

A high-performance, pure Rust reimplementation of [Apache FOP](https://xmlgraphics.apache.org/fop/) (Formatting Objects Processor), translating XSL-FO documents to PDF, SVG, PostScript, raster images, and plain text.

**189 Rust files · 86,943 lines of code · 3,315 tests · Zero warnings**
<!-- stats regenerated: 2026-12-30 -->

## Project Status

**Version 0.1.3**, released 2026-12-30. [CHANGELOG.md](CHANGELOG.md) lists the changes, [docs/LIMITATIONS.md](docs/LIMITATIONS.md) what does not work yet.

| Phase | Status | Description |
|-------|--------|-------------|
| Phase 1: Foundation | ✅ Done | Core types, property system, FO tree parsing |
| Phase 2: Basic Layout | 🔄 Partial | Area tree, block layout and PDF output are done; inline elements still start a new line |
| Phase 3: Advanced Layout | ✅ Done | Knuth-Plass line breaking, tables, lists, images |
| Phase 4: Integration | ✅ Done | Multi-page breaking, engine integration |
| Phase 5: Advanced Features | 🔄 Partial | Links, bookmarks, encryption and font embedding (library API) are done; right-to-left text is not implemented |
| Phase 6: Optimization | 🔄 Partial | Benchmarks, streaming layout and parallel page rendering are done; text in PNG/JPEG and PDF/UA are not implemented |

**Current stats:** 3,315 tests (all passing), 0 compiler warnings, 0 clippy warnings

## Key Features

### XSL-FO Processing
- **295 properties** are parsed (269 of XSL-FO 1.1, 25 extensions, `opacity`), with shorthand expansion; font, colour, alignment and spacing properties of text are inherited. Not every parsed property affects the layout
- **59 FO element types** are parsed — [Supported XSL-FO Elements](#supported-xsl-fo-elements) lists those that take part in the output
- **Knuth-Plass line breaking** — the total-fit algorithm that TeX uses
- **Multi-page breaking** with widow/orphan control, `keep-together` and repeated table headers

### Output Formats
- **PDF** — text can be selected and extracted. The CLI, WASM and Python bindings write all text in black Helvetica; the Rust API can embed fonts
- **SVG** — scalable vector graphics output
- **PostScript** — for print workflows
- **PNG / JPEG** — backgrounds, borders and images; text is not drawn
- **Plain text** — text extraction mode

### PDF Advanced Features
- **PDF encryption** — RC4-128 (default) or AES-256 (`--encryption aes256`) with owner/user passwords and permission control; all strings and streams of the file are encrypted
- **PDF/A-1b mode** (`--pdfa`) — writes the PDF/A identification and an sRGB output intent; not together with encryption. PDF/A also requires embedded fonts, which the CLI does not write
- **PDF/UA-1** — not implemented; `--pdfua` returns an error
- **Bookmarks and outlines** — document navigation
- **Internal and external links** — clickable hyperlinks
- **Font embedding and subsetting** (Rust API) — TrueType outlines with CIDFontType2 + Identity-H encoding
- **XMP metadata embedding** — an `x:xmpmeta` element in `fo:declarations` is embedded into the PDF

### XML Parsing
- **Namespace scope management** — XmlParser correctly tracks namespace scope inheritance during parsing

### Internationalization (i18n)
- **Embedded fonts** (Rust API) — Type 0 composite fonts show every character that the font has, one glyph per character
- **CJK line breaks** — Japanese and Chinese text breaks between characters, but not before closing punctuation or small kana
- **Without an embedded font** — PDF text is limited to Western European characters (WinAnsi); other characters are printed as `?`
- **Not implemented** — right-to-left text and glyph shaping, which Arabic, Hebrew and Hindi need
- See [docs/I18N_CAPABILITIES.md](docs/I18N_CAPABILITIES.md) for the full guide

### Streaming & Performance
- **Streaming layout** (Rust API) — returns one area tree per page; the page size comes from its configuration, not from `fo:simple-page-master`
- **Parallel rendering** — `ParallelRenderer` and `fop --jobs N` render the pages of a PDF in threads
- **No start-up time of a JVM** — a document of one page takes less than 0.01 s on the command line; see [Performance](#performance)

### Self-verification (Pure Rust)

The `fop-pdf-renderer` crate parses and rasterizes PDF output with no C dependencies (no poppler, no Ghostscript). Use it programmatically or from the CLI:

```rust
use fop_pdf_renderer::PdfRenderer;

let renderer = PdfRenderer::from_bytes(&pdf_bytes)?;
let page = renderer.render_page(0, 150.0)?;  // 150 DPI → RasterPage
let text = renderer.extract_text(0)?;        // user-visible text extraction
```

CLI equivalents:

```bash
# Round-trip self-verification (generates PDF then rasterizes it internally)
fop input.fo output.pdf --render-verify

# Standalone PDF → PNG conversion
fop-render-pdf output.pdf page.png --dpi 150
```

### Bindings
- **CLI** — command-line interface with option names from Apache FOP (long options take two dashes: `--fo`, `--pdf`), progress output and JSON stats
- **WASM** — JavaScript bindings via `wasm-bindgen` (published as `@cooljapan/fop` on npm)
- **Python** — bindings via PyO3 (published as `fop2` on PyPI)

## Performance

The same documents with the command lines of Apache FOP 2.12 (OpenJDK 17) and of fop 0.1.3, on an Apple M3, best of three runs:

| Document | Apache FOP 2.12 | fop 0.1.3 |
|----------|-----------------|-----------|
| One line on one page | 0.8 s, 90 MB | less than 0.01 s, 4 MB |
| 75 pages of text | 3.4 s, 290 MB | 0.1 s, 35 MB |
| 741 pages of text | 10 s, 976 MB | 1.5 s, 291 MB |

The times are CPU times, because the computer was busy with other work. Apache FOP spends most of this time on starting and warming up Java. In a program that has converted the same document many times, one conversion takes 0.34 ms, 124 ms and 1.5 s with Apache FOP, and 0.09 ms, 99 ms and 1.4 s with fop. Apache FOP also compresses the content of the pages, which fop does not do yet.

## Quick Start

FOP needs Rust 1.89 or later.

```bash
# Build
cargo build --release

# Run tests (zero warnings policy)
cargo nextest run --all-features
cargo clippy --all-targets -- -D warnings

# Convert a sample document
target/release/fop tests/integration/fixtures/simple_invoice.fo output.pdf
```

### Generate a PDF from XSL-FO

Add the crates with `cargo add fop-core fop-layout fop-render`:

```rust
use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::PdfRenderer;
use std::io::Cursor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4"
            page-width="210mm" page-height="297mm">
            <fo:region-body margin="1in"/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block font-size="14pt">Hello, FOP!</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    // Parse -> Layout -> Render
    let fo_tree = FoTreeBuilder::new().parse(Cursor::new(xml))?;
    let area_tree = LayoutEngine::new().layout(&fo_tree)?;
    // render_with_fo also writes bookmarks, the document language and XMP metadata
    let pdf_doc = PdfRenderer::new().render_with_fo(&area_tree, &fo_tree)?;
    let pdf_bytes = pdf_doc.to_bytes()?;

    std::fs::write("output.pdf", &pdf_bytes)?;
    println!("Wrote output.pdf ({} bytes)", pdf_bytes.len());
    Ok(())
}
```

### CLI Usage

```bash
# Install the fop command
cargo install fop-cli

# Convert XSL-FO to PDF
fop input.fo output.pdf

# The same with named options
fop --fo input.fo --pdf output.pdf

# Convert to SVG
fop --fo input.fo --svg output.svg

# Convert to PostScript
fop --fo input.fo --ps output.ps

# With JSON stats
fop input.fo output.pdf --stats --output-format json

# See all options
fop --help
```

See [crates/fop-cli/USAGE.md](crates/fop-cli/USAGE.md) for the full CLI reference.

## Python Bindings

The Python package is available on PyPI as `fop2`.

```bash
pip install fop2
```

```python
import fop

# One-shot conversion
pdf_bytes = fop.convert_to_pdf(fo_xml_string)

# Or use the converter class
converter = fop.FopConverter()
pdf = converter.convert_to_pdf(fo_xml)
svg = converter.convert_to_svg(fo_xml)
text = converter.convert_to_text(fo_xml)
```

## WASM Bindings

The WASM package is available on npm as `@cooljapan/fop`.

```bash
npm install @cooljapan/fop
```

```javascript
// The npm package is the wasm-pack build for bundlers
import { FopConverter } from '@cooljapan/fop';

const converter = new FopConverter();
const pdfBytes = converter.convertToPdf(foXml);
const svgString = converter.convertToSvg(foXml);
```

## Documentation

📚 **[Documentation in `docs/`](docs/)**

- [docs/README.md](docs/README.md) — Documentation index
- [docs/I18N_CAPABILITIES.md](docs/I18N_CAPABILITIES.md) — Internationalization guide (fonts, Japanese and other languages)
- [docs/LIMITATIONS.md](docs/LIMITATIONS.md) — Current limitations and migration guide from Java FOP

## Workspace Structure

```
fop/
├── Cargo.toml                  # Workspace root + package fop (only tests and benchmarks, no library)
├── crates/
│   ├── fop-types/              # Core types (Length, Color, Rect, FontMetrics, errors)
│   ├── fop-core/               # FO tree parsing & property system
│   ├── fop-layout/             # Layout engine (block, inline, table, list, page breaking)
│   ├── fop-render/             # Rendering backends (PDF, SVG, PostScript, raster, text)
│   ├── fop-pdf-renderer/       # Pure Rust PDF-to-image renderer (glyph outlines, text extraction, self-verification)
│   ├── fop-cli/                # CLI tool (fop binary)
│   ├── fop-wasm/               # WebAssembly bindings
│   └── fop-python/             # Python bindings via PyO3
├── examples/                   # 23 example programs
├── benches/                    # Performance & comparison benchmarks
├── tests/                      # Integration tests
├── fuzz/                       # Fuzz testing targets
└── docs/                       # Documentation
```

### Dependency Graph

```
fop-types                          (+ thiserror)
    │
    └── fop-core                   (+ quick-xml, log)
            │
            └── fop-layout         (+ png, jpeg-decoder, log)
                    │
                    └── fop-render (+ oxiarc-deflate, ttf-parser, subsetter, png, jpeg-decoder,
                            │         aes, cbc, sha2, md-5, getrandom, log;
                            │         feature `raster`: resvg, usvg, tiny-skia, jpeg-encoder)
                            │
                            ├── fop-cli      (+ fop-pdf-renderer, clap, anyhow, indicatif, console,
                            │                   env_logger, log, humantime, bytesize, serde_json)
                            │
                            ├── fop-wasm     (+ wasm-bindgen, js-sys, serde-wasm-bindgen)
                            │
                            └── fop-python   (+ pyo3)

fop-pdf-renderer                   (standalone: thiserror, log, oxiarc-deflate, ttf-parser, png,
                                      jpeg-decoder, tiny-skia)
```

Each crate also depends directly on the fop crates above it, for example `fop-render` on `fop-types`, `fop-core` and `fop-layout`. All crates except the two bindings use `thiserror`.

## Supported XSL-FO Elements

These elements take part in the layout or the output:

| Category | Elements |
|----------|----------|
| Root & Structure | `fo:root`, `fo:layout-master-set`, `fo:simple-page-master`, `fo:page-sequence-master`, `fo:repeatable-page-master-alternatives`, `fo:conditional-page-master-reference` |
| Regions | `fo:region-body`, `fo:region-before`, `fo:region-after`, `fo:region-start`, `fo:region-end` |
| Page Sequences | `fo:page-sequence`, `fo:flow`, `fo:static-content` (only the region names `xsl-region-before`, `-after`, `-start` and `-end`) |
| Block-level | `fo:block`, `fo:block-container` |
| Inline-level | `fo:inline`, `fo:page-number`, `fo:page-number-citation` (each starts a new line) |
| Tables | `fo:table`, `fo:table-column`, `fo:table-header`, `fo:table-footer`, `fo:table-body`, `fo:table-row`, `fo:table-cell` |
| Lists | `fo:list-block`, `fo:list-item`, `fo:list-item-label`, `fo:list-item-body` |
| Graphics & Links | `fo:external-graphic` (PNG and JPEG), `fo:basic-link` (each starts a new line) |
| Leaders | `fo:leader` |
| Footnotes & Floats | `fo:footnote`, `fo:footnote-body`, `fo:float` (as a child of `fo:flow`) |
| Markers | `fo:marker` (with `fo:block` content), `fo:retrieve-marker` |
| Bookmarks & Metadata | `fo:bookmark-tree`, `fo:bookmark`, `fo:bookmark-title`, `fo:declarations` (XMP metadata) |

The parser accepts 17 more elements, for example `fo:character`, `fo:wrapper`, `fo:instream-foreign-object`, `fo:table-and-caption` and `fo:multi-switch`, but leaves them and their content out of the output. Any other element is an error.

## Examples

The programs in `examples/` show the Rust API. They are not Cargo targets, so `cargo run --example` does not find them; to run one, copy it into a project that depends on the fop crates. Five of them do not work with version 0.1.3: `streaming_demo` does not compile, `generate_japanese_pdfs` reads input files that are not in the repository, and `i18n_multi_font`, `i18n_showcase` and `manual_japanese_font` write wrong characters, because they call `add_text_with_font` instead of `add_text_with_font_tracked`.

| Example | Description |
|---------|-------------|
| `basic_types` | Length, Color, Geometry type usage |
| `border_background_demo` | Borders and background styling |
| `cli_production_example` | Production CLI workflow demonstration |
| `comprehensive_demo` | All Phase 3 features combined |
| `generate_japanese_pdfs` | Japanese PDF generation with CJK fonts |
| `hello_pdf` | Minimal PDF generation |
| `i18n_multi_font` | Multi-font internationalization |
| `i18n_showcase` | Text samples in many languages with one embedded font |
| `layout_demo` | FO tree to area tree transformation |
| `manual_japanese_font` | Manual Japanese font configuration |
| `parse_fo_document` | Full XSL-FO document parsing |
| `pdf_encryption` | PDF encryption with RC4-128 |
| `phase5_complete_demo` | Phase 5 complete feature demonstration |
| `phase5_features` | Phase 5 individual features |
| `properties` | Property IDs and property values |
| `ps_output_demo` | PostScript output generation |
| `shorthand` | Shorthand property expansion (margin, padding, border) |
| `streaming_demo` | Streaming mode for large documents |
| `styled_pdf` | PDF with colors and fonts |
| `svg_output_demo` | SVG output generation |
| `tables_lists_demo` | Tables and lists end-to-end |
| `text_extraction_demo` | Plain text output from XSL-FO documents |
| `validation` | Element nesting validation |

## Dependencies

All dependencies are **pure Rust** — no C/Fortran/system libraries required (the Python bindings need a Python interpreter).

### Production Dependencies

| Crate | Version | Purpose |
|-------|---------|---------|
| `oxixml-quickxml-compat` | 0.1.4 | XML parsing (used under the name `quick-xml`) |
| `thiserror` | 2.0 | Error type derivation |
| `log` | 0.4 | Logging facade |
| `oxiarc-deflate` | 0.4.2 | Compression of images in PDF, decompression of PDF streams |
| `ttf-parser` | 0.25 | TrueType/OpenType font parsing |
| `subsetter` | 0.2.6 | Font subsetting |
| `oxiarc-png` | 0.4.2 | PNG image encoding/decoding (used under the name `png`) |
| `jpeg-decoder` | 0.3 | JPEG image decoding |
| `jpeg-encoder` | 0.7 | JPEG image encoding (feature `raster`) |
| `tiny-skia` | 0.12 | 2D raster rendering |
| `resvg` | 0.51 | SVG rendering (feature `raster`) |
| `usvg` | 0.51 | SVG tree simplification (feature `raster`) |
| `aes` | 0.9 | AES encryption (PDF security) |
| `cbc` | 0.2 | CBC block cipher mode |
| `sha2` | 0.11 | SHA-256/384/512 hashing (PDF encryption) |
| `md-5` | 0.11 | MD5 hashing (PDF encryption) |
| `getrandom` | 0.4 | Random keys, passwords and file IDs (PDF encryption) |

### CLI Dependencies

| Crate | Version | Purpose |
|-------|---------|---------|
| `clap` | 4.6 | Command-line argument parsing |
| `anyhow` | 1.0 | Error handling |
| `indicatif` | 0.18 | Progress display |
| `console` | 0.16 | Terminal formatting |
| `env_logger` | 0.11 | Log output |
| `humantime` | 2.4 | Human-readable durations |
| `bytesize` | 2.9 | Human-readable byte sizes |
| `serde_json` | 1.0 | JSON statistics output |

### Bindings Dependencies

| Crate | Version | Purpose |
|-------|---------|---------|
| `pyo3` | 0.29 | Python bindings (ABI3, Python 3.8+) |
| `wasm-bindgen` | 0.2 | WebAssembly bindings |
| `js-sys` | 0.3 | JavaScript interop |
| `serde-wasm-bindgen` | 0.6 | Conversion between Rust and JavaScript values |

## Architecture

### Pipeline

```
XSL-FO XML ──→ FO Tree ──→ Area Tree ──→ Output (PDF/SVG/PS/PNG/text)
  (parse)       (layout)     (render)
```

### Design Principles

- **Arena allocation** — index-based tree nodes (no `Rc<RefCell<>>` overhead)
- **Static dispatch** — enum dispatch over trait objects where possible
- **Millipoint arithmetic** — 1/1000 pt precision with integer math (no floating-point drift)
- **Release profile** — LTO + single codegen unit + opt-level 3 + stripped binaries

### Testing

- **3,315 tests** — unit and integration tests
- **Zero warnings** — enforced via `cargo clippy --all-targets -- -D warnings`
- **Fuzz targets** — `fuzz_xml_parser` and `fuzz_property_parser` in `fuzz/`
- **PDF self-verification** — the integration tests read generated PDFs back with `fop-pdf-renderer`

### Release Checks

There is no CI workflow for tests: `.github/workflows/` only has `npm-publish.yml` and `pypi-publish.yml`. Before a release these checks run locally, on macOS and on Linux in a container:

- `cargo fmt --check`
- `cargo clippy` with `-D warnings` for all features and targets
- `cargo nextest run` with default features and with all features
- doc tests, and `cargo doc` with `-D warnings`
- `cargo deny check bans`

The tests need no poppler and no Ghostscript.

## Development

### Zero Warnings Policy

This project enforces zero compiler warnings and zero clippy warnings:

```bash
cargo clippy --all-targets -- -D warnings
cargo nextest run --all-features
```

### Build Profiles

```bash
# Debug build
cargo build

# Optimized release build (LTO + stripped)
cargo build --release

# Build WASM bindings
cd crates/fop-wasm && wasm-pack build --target web

# Build Python bindings
cd crates/fop-python && maturin develop --release
```

### Benchmarks

```bash
cargo bench --bench fop_benchmarks
cargo bench --bench comparison_benchmarks
cargo bench --bench performance_benchmarks
```

See [benches/README.md](benches/README.md) for benchmark details.

## Reference

- Based on [Apache FOP](https://xmlgraphics.apache.org/fop/) (Java, 1566+ files across 8 Maven modules)
- Implements a subset of the [XSL-FO 1.1 Specification](https://www.w3.org/TR/xsl11/)
- [CHANGELOG.md](CHANGELOG.md) — Release history

## Sponsorship

FOP is developed and maintained by **COOLJAPAN OU (Team KitaSan)**.

If you find FOP useful, please consider sponsoring the project to support continued development of the Pure Rust ecosystem.

[![Sponsor](https://img.shields.io/badge/Sponsor-%E2%9D%A4-red?logo=github)](https://github.com/sponsors/cool-japan)

**[https://github.com/sponsors/cool-japan](https://github.com/sponsors/cool-japan)**

Your sponsorship helps us:
- Maintain and improve the COOLJAPAN ecosystem
- Keep the entire ecosystem (OxiBLAS, OxiFFT, SciRS2, etc.) 100% Pure Rust
- Provide long-term support and security updates

## License

Licensed under the Apache License, Version 2.0. See [LICENSE](LICENSE) for details.

Copyright 2024–2026 COOLJAPAN OU (Team KitaSan)
