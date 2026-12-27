# Changelog

All notable changes to the Apache FOP Rust implementation will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.0] - Unreleased

This version reworks styling, layout and rendering, and breaks API compatibility with 0.1.x.

### Fixed

- **Inheritance**: `font-size`, `line-height`, `color`, `font-family`, `font-weight`, `text-align` and all other inherited properties set on `fo:root`, `fo:page-sequence`, `fo:flow`, `fo:wrapper`, tables, lists or blocks reach the text of the blocks and inlines in them. Layout used to look at some properties of the nearest block only, with 12pt as the font size otherwise.
- **`fo:wrapper`** no longer hides its content.
- **Column widths of tables** in percent or `proportional-column-width()`, and `number-columns-repeated`, are honoured. Cells in columns without a usable width were dropped.
- **Percentages** in indents, margins, spaces and the margins and extents of page masters refer to the size that XSL-FO names. `column-count` and `column-gap` are read from the page master of the page sequence.
- **Percentages in `baseline-shift`** refer to the line height of the parent.
- **`fo:leader`** with a `leader-pattern-width` of zero no longer panics, and dots have the distance of the pattern.
- **`fo:basic-link` in an inline** or link, and text directly in an `fo:marker`, are laid out. The content of a marker has the styles of the place that retrieves it.
- **Long expressions** with more than 500 operators in a property value are reported as invalid; they could exhaust the stack.
- **Unspecified backgrounds** no longer paint black boxes over the page: a transparent `background-color` is skipped by the PDF (standard and streaming), SVG and PostScript renderers, and a painted background no longer changes the colour of the text that follows.
- **Unspecified borders** are no longer painted; a side without a `border-*-style` has no border. Borders specified on `fo:table` and `fo:table-cell` are now painted, as are `border="solid"` and the `border-before/after/start/end-*` properties.
- **`opacity`** now takes effect; its property ID was out of range and every value was dropped. It applies to the area and its content only.
- **`line-height="0"`** (and `0pt`, `0%`, …) is accepted and collapses the block; previously the document was rejected. Negative values are still rejected.
- **`fo:list-block`** content is now laid out and rendered, in both the standard and the streaming engine, including nested lists, multi-column flows and table cells; the standard engine also renders lists in static content. Lists break across pages between items and, if an item is too tall, inside it.
- **Blocks nested in blocks** are no longer dropped.
- **Non-ASCII Latin text in the standard fonts** is encoded as WinAnsi (`/Encoding /WinAnsiEncoding`), so `Übersicht`, `€` or `–` display and extract correctly. Characters outside WinAnsi become `?` with a warning.
- **PDF reader**: octal escapes and line continuations in literal strings are decoded, and text extraction honours the encoding of simple fonts.
- **Font subsetting** now performs real TrueType glyph subsetting via the pure-Rust `subsetter` crate; `create_simple_subset` previously returned the full font unchanged (e.g. DejaVu Sans 757 KB → 15 KB when only a few glyphs are used).
- **Knuth-Plass line breaking** is now a real optimal line breaker (box/glue/penalty model, adjustment ratios, demerits, active-node frontier) and is wired into the layout engine; previously the engine emitted one full-width area per text run and the Knuth-Plass module was dead/greedy code.
- **Pagination** now breaks content taller than the region-body across multiple pages with real area reparenting and repeated static content (headers/footers), honoring forced `break-before`/`break-after` and `keep-with-previous`/`-next`/`keep-together`; previously all flow content was placed on a single page and silently overflowed.
- **Multi-column flows** now paginate across pages; previously content overflowed the last column off the page.
- **`table-layout="auto"`** now measures cell content (real min/max content widths via font metrics) to size columns; previously it produced an empty grid and fell back to equal-width columns. Tables that are direct children of `fo:flow` now render (they previously produced no area).
- **`fo:marker` / `fo:retrieve-marker`** running headers/footers now resolve per page (all four `retrieve-position` values; `retrieve-boundary` page / page-sequence / document); previously every page showed the same marker.
- **Block height** now honors the `line-height` property; previously block height was always one font-size.
- **`font-size="Xem"`** now resolves against the parent font-size; previously it silently rendered at 12 pt.
- **Table outer-area height** now reflects real row content; previously hardcoded to 100 pt.
- **PNG indexed-color images** in the pure-Rust PDF renderer are now expanded through the palette; previously palette indices were decoded as grayscale (wrong colors).
- **PostScript image output** now emits real Level-2 `image`/`colorimage` raster data; previously a gray placeholder rectangle.
- **Parallel rendering (`--jobs N`)** now embeds custom/system fonts; previously it silently fell back to built-in Helvetica.
- **PDF clip paths (`W`/`W*`)** are now applied as real masks in the pure-Rust PDF renderer; previously discarded.

### Changed

- The 14 standard PDF fonts now carry distinct bold/italic AFM metrics; previously bold/italic variants reused the regular widths (wrong text measurement).
- **Styles are computed while the document is read**, for all 272 properties of XSL-FO 1.1, by the property engine of `oxixml-fo`. Inheritance (also from `fo:root` and `fo:wrapper`), initial values, expressions, property value functions, shorthands, compound properties and the correspondence of absolute and relative sides follow the specification. Values that XSL-FO does not have but Apache FOP accepts (numbers without a unit, `ex`, alpha values) still work.
- **`FoTree` replaces `FoArena`** and has no lifetime parameter. A node has a `ComputedStyle` and the line and column of its element instead of a property list. `PropertyList`, `PropertyId`, `PropertyValue`, `PropertyValidator`, `ShorthandExpander` and `NestingValidator` are no longer public.
- Invalid values are ignored one by one, with the attribute as it is written in the warning. New warnings: a property does not apply to an object, an object is not allowed where it is, and the fonts of a system (`font="caption"`, `system-font()`) are not supported.
- The `quick-xml` dependency is now sourced via `oxixml-quickxml-compat` (a drop-in compatibility shim over the Pure-Rust `oxixml-xml` crate); no API or behavior change.

### Security

- **AES-256 PDF encryption** now derives salts and the CBC IV from an OS CSPRNG (`getrandom`); previously they were deterministically derived via SHA-256 from the password/key, so identical inputs produced identical ciphertext.

### Honesty

- **PDF/UA-1** now returns an explicit "not implemented" error instead of emitting `/MarkInfo /Marked true` with an empty `/StructTreeRoot` that falsely claimed conformance. Full tagged-PDF support remains future work.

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

## [Unreleased] - Future Work

### Planned Features

#### Phase 2: Advanced Security
- AES-256 encryption (PDF 2.0)
- Digital signatures
- Certificate-based encryption

#### Phase 3: Accessibility
- Tagged PDF (PDF/UA)
- Screen reader support
- Alternative text for images

#### Phase 4: Optimization
- True parallel page rendering (requires thread-safe font manager)
- Streaming mode for very large documents
- Font cache implementation (`--cache`, `--flush` backends)

#### Phase 5: Extended Features
- XSLT transformation (complete processor)
- PDF forms support
- Advanced annotations
- Incremental updates
- Pure Rust PDF renderer for testing

---

[0.1.0]: https://github.com/apache-fop-rust/fop/releases/tag/v0.1.0
