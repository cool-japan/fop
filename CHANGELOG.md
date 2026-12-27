# Changelog

All notable changes to COOLJAPAN FOP are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - Unreleased

In development. This version replaces styling, layout and rendering, and breaks API compatibility with 0.1.x. [docs/LIMITATIONS.md](docs/LIMITATIONS.md) says what does not work yet.

### Corrections to earlier statements

An audit after 0.1.2 compared the documentation with the output. The entries for 0.1.0 to 0.1.2 below are left as they were published, but these statements in them, or in the documentation of those versions, were wrong:

- "Production ready", "10-1200x faster than Java FOP" and all other performance figures. No comparison was ever made.
- Support for 16 languages, right-to-left text and automatic font fallback. The converted PDF is always in black Helvetica, and characters outside Windows-1252 become `?`.
- Property inheritance: it does not work in converted documents.
- Images, table page breaks, streaming with bounded memory, PDF/A conformance, and a matrix of CI jobs.

### Added

- Command lines of Apache FOP (`-fo in.fo -pdf out.pdf` and so on), `--title`, `--author`, `--subject`, `--pdf-version`, and exit codes for the kinds of failure.
- Warnings with line and column for input that is unknown, invalid or not supported.
- An acceptance corpus of whole documents, with expectations derived by hand from the XSL-FO Recommendation (`tests/corpus`), and fuzz targets for layout and the PDF reader.
- `NOTICE`, with the parts derived from Apache FOP, and the licence text in every crate.
- `deny.toml`, the dependency policy, and `rust-version` 1.89.

### Changed

- **Command line**: options that had no effect are errors now, among them `--font-dir`, `--images-dir`, `--compress` and `--encryption aes256`. Only the document is written to stdout; messages go to stderr. The output appears under its name when it is complete, and a failed run leaves no output file.
- **PDF reader** (`fop-pdf-renderer`): rewritten. It has limits for damaged or hostile files, reports everything it skips or approximates, and has a strict mode.
- The `quick-xml` dependency comes from `oxixml-quickxml-compat`.
- The READMEs, the package descriptions and the `fop` command no longer present the product as Apache FOP.
- `LICENSE` contained a text that differed from the Apache License, Version 2.0 in several clauses. It is replaced by the official text, which is the licence that the packages have always declared.
- The examples are registered and build again. Those that showed features which do not work are removed.

### Fixed

- **Text**: `&amp;`, `&#160;` and other references, text after comments and CDATA sections are no longer lost. Entities of the DTD and other encodings than UTF-8 are read.
- **Whole documents are no longer rejected** for `#ccc`, `rgb()`, `fo:title`, `single-page-master-reference`, `text-align="inside"` or an invalid value. Invalid values are reported and the initial value is used.
- **Unspecified backgrounds and borders** are no longer painted: a transparent background used to be a black box. Borders of `fo:table` and `fo:table-cell` and `border-before/after/start/end-*` are painted.
- **`opacity`** takes effect.
- **`line-height`**: blocks honour it, and `0` is accepted.
- **`font-size` in `em` or `%`** refers to 12pt instead of being ignored; the size of the parent is not known without inheritance.
- **Lists** and **blocks nested in blocks** are laid out.
- **Page breaks**: content that is taller than the page continues on the next one, with headers and footers, `break-before`, `break-after`, keeps, and widows and orphans. Tables still do not break.
- **Lines** are broken with the Knuth-Plass algorithm; there was no line breaking before.
- **`fo:retrieve-marker`** takes the marker of its page, if the content of the marker is a block.
- **`table-layout="auto"`** measures the cells. Tables directly in `fo:flow` appear.
- **Latin text outside ASCII** is encoded as WinAnsi, so `Übersicht`, `€` or `–` display and extract correctly in PDF.
- **Deep nesting, huge lengths and invalid colours** no longer end the program.
- **Metrics**: the bold and italic standard fonts have widths of their own. Characters outside ASCII, and some in Times Bold, still have wrong widths.
- **Library only**, without effect on the `fop` command yet: glyph subsetting of embedded fonts, columns on `fo:flow` that continue on the next page, and custom fonts with parallel rendering.

### Security

- **Encryption**: the command refuses documents of which parts would stay unencrypted. Different documents no longer share one RC4 key. The AES-256 code of the library uses random salts, but its files cannot be opened by other programs yet.
- **PDF/UA-1** returns an error instead of a file that falsely claims conformance.

## [0.1.2] - 2026-05-16

### Added
- **XMP Metadata Embedding** - `<fo:declarations>` block now embeds XMP metadata into generated PDF output
- **Namespace Scope Management** - XmlParser now correctly tracks namespace scopes during parsing

### Changed
- Version bump to 0.1.2

## [0.1.1] - 2026-04-20

### Added

#### PDF Rendering
- **Glyph Outline Rendering** - Real TrueType/OpenType glyph outlines via `ttf-parser` and `tiny-skia`
  - `OutlinePathBuilder` converts ttf-parser contours to tiny-skia paths
  - Standard-14 substitute font discovery with OS-specific directory search and TTC index support
  - `OnceLock`-based font cache for efficient repeated rendering
  - Correct Y-flip transform chain for proper glyph orientation
- **PDF Text Extraction** - `PdfRenderer::extract_text(page_index)` and `extract_all_text()` with ToUnicode CMap decoding
- **`SimpleDocumentBuilder`** - Lightweight programmatic PDF builder (no FO pipeline required); supports all 14 standard PDF Type 1 fonts
- **`--render-verify` CLI flag** - Re-parses and rasterizes the generated PDF as a self-verification step; exits non-zero on failure

#### CI / Testing
- Matrix GitHub Actions CI (Linux / macOS / Windows) with a separate bindings job (maturin + wasm-pack on Ubuntu)
- Integration test modules `verify_tests` and `regression_tests` now fully wired in; all 17 `.fo` fixtures covered by the auto-verify pipeline

#### Dependencies
- Replaced `flate2` with `oxiarc-deflate` in `fop-pdf-renderer` and `fop-render` (Pure Rust policy)
- Added npm publishing workflow for WASM bindings

### Changed
- **pyo3 upgraded to 0.28** - `Python::with_gil` → `Python::attach` across all `fop-python` tests
- `fop-python` dev-dependencies now include `pyo3` with `auto-initialize` feature for native test support
- Refactored formatting and method-chaining style across `fop-cli`, `fop-pdf-renderer`, `fop-render`, and integration tests for improved readability

### Fixed
- **macOS build fix** - `crates/fop-python/build.rs` emits `-undefined dynamic_lookup` and explicit Python library link args for `cargo test` (without maturin) on macOS
- `content.rs` correctness fix: `show_string` now falls back to `simple_byte_to_char(encoding, cid as u8)` for non-composite fonts when `cid_to_char(cid)` returns `None`, preventing wrong glyph IDs for standard-14 Helvetica text

## [0.1.0] - 2026-02-17

### Added - Phase 1 Complete ✅

#### Security
- **PDF Encryption Support** - Full RC4-128 encryption implementation
  - Owner and user password support
  - Permission flags: print, copy, edit, annotations
  - Integrated directly into `PdfDocument::to_bytes()`
  - Content streams properly encrypted (not visible in plaintext)
  - CLI flags: `-o`/`--owner-password`, `-u`/`--user-password`, `--noprint`, `--nocopy`, `--noedit`, `--noannotations`

#### Performance
- **Parallel Rendering Infrastructure** - `--jobs N` support
  - `ParallelRenderer` implementation with thread auto-detection
  - Falls back to sequential rendering (safe baseline)
  - Ready for future multi-threaded optimization

#### Core Features
- XSL-FO 1.1 parsing (29 elements, 294 properties)
- Knuth-Plass line breaking algorithm
- Multi-page document generation
- Table and list layout
- Font embedding (Type 0 composite fonts, CIDFontType2)
- Multi-format output: PDF, SVG, PostScript, PNG, JPEG, Text
- i18n support for 16+ languages with automatic font fallback
- Apache FOP CLI compatibility
- Stdin/stdout support (`-` filename)
- `--version` flag with detailed info

#### Language Bindings
- WASM bindings for browser usage (complete)
- Python bindings via PyO3 (complete)

#### Testing
- 616 comprehensive tests (all passing)
- 3 new encryption tests
- 3 new parallel rendering tests
- Zero compiler warnings
- Zero clippy warnings

#### Documentation
- 23 working examples
- Comprehensive README
- API documentation (rustdoc)
- Implementation blueprint (fop.md)

### Changed
- Encryption now applied during PDF serialization (not post-processing)
- Improved CLI help text and usage examples
- Enhanced error messages with context

### Fixed
- Clippy warnings in security.rs (borrowed expression)

[0.1.2]: https://github.com/cool-japan/fop/releases/tag/v0.1.2
[0.1.1]: https://github.com/cool-japan/fop/releases/tag/v0.1.1
[0.1.0]: https://github.com/cool-japan/fop/releases/tag/v0.1.0
