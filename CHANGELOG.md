# Changelog

All notable changes to the Apache FOP Rust implementation will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.1.4] - Unreleased

## [0.1.3] - 2026-12-30

**Encrypt documents again that 0.1.2 or an earlier version encrypted**: see Security. Some public types have
changed, and Rust 1.89 is needed: see Changed.

### Security

- **AES-256 files can be opened.** What earlier versions wrote with `--encryption aes256` could not be opened by any other PDF reader, whatever the password: the files announced revision 6 of the encryption but used the password hash of revision 5 and key entries of the wrong length. They now follow ISO 32000-2; poppler and Apple's PDFKit open them with the user and the owner password.
- **AES-256 files have a random key.** The key of the file, the salts and the initialization vectors were derived from the passwords, so that the same passwords gave the same key in every document. They now come from the random number generator of the operating system.
- **The whole document is encrypted**, with AES-256 and with RC4-128. Only the text of the pages was; the title and the other metadata, bookmarks, link addresses, images and embedded fonts stayed readable in the file.
- **RC4-128 files have a random file ID.** `fop` gave all documents with the same number of pages the same ID, and with it the same key wherever the passwords were the same; two such files show how their texts differ. Programs that use the library take the new `random_file_id()` for encrypted documents instead of `generate_file_id()`.
- **Without an owner password** a random one is used, so that nobody opens the file as its owner. RC4-128 used the empty password, with which anybody could read the user password from the file.

RC4-128 remains the default, for old readers, but it no longer protects against an attacker: use `--encryption aes256`. Restrictions such as `--noprint` are, with either algorithm, a request that the PDF reader has to respect.

### Added

- **Bookmarks, the language and the metadata of the document** (`fo:bookmark-tree`, `xml:lang`, XMP in `fo:declarations`) are in the PDFs of the command line, the WASM and the Python bindings; only `PdfRenderer::render_with_fo` wrote them. `ParallelRenderer::render_with_fo` is new.
- **`FontConfig::add_font_data`** registers a font held in memory, so that fonts can be embedded on targets without a file system (WebAssembly).
- **`FontConfig::registry` with `LayoutEngine::with_font_registry`** (and the same on `StreamingLayoutEngine`) lets the layout measure text with the widths of embedded fonts; until now every text was measured as one of the standard fonts.
- **Images held in memory**: `fo:external-graphic` accepts `data:` URIs (base64 or percent-encoded), so images can be embedded on targets without a file system.
- **Line breaks in text without spaces**: Japanese and Chinese text breaks between characters, but not before closing punctuation or small kana and not after opening brackets. A zero-width space (`&#x200B;`) allows a break anywhere.

### Fixed

- **Bookmarks and internal links lead to their target.** Every bookmark led to the first page, and an internal link led nowhere. A bookmark now opens the page of its element, a link its place on the page. The target can be a block, a block container, a list, a list item or a page sequence; an `id` on another element, such as `fo:inline`, `fo:table` or `fo:external-graphic`, is not found yet.
- **Text around `fo:inline`, links and page numbers** can be read: the pieces of the line were printed on top of each other. Each piece has a line of its own now; continuing the line is still to come.
- **`external-destination="url('https://…')"`** gives a working link; only an address without `url(…)` did. Bookmarks with an external destination open it.
- **Titles, bookmarks and other metadata with characters beyond ASCII** are written as Unicode; readers showed wrong characters.
- **PostScript pages are the right way up**: the first line was at the bottom of the page. Characters beyond ASCII that the standard fonts have (`Ü`, `€`, `–`) are shown, and hyphens are no longer minus signs.
- **`fop input.fo -`** writes the PDF alone to the standard output, and `--quiet --stats --output-format json` the JSON alone; status lines were in front of both.
- **`fop-pdf-renderer` goes on after a stray `)`, `>`, `{` or `}`** in a page; there it never came to an end.
- **`PdfPage::add_gradient_background`** paints its rectangle only, not the whole page.
- **The Python wheels** (`fop2`): one per platform serves every CPython from 3.8 on. Those for macOS no longer need one particular installation of Python 3.11, and those for Linux can be built again. There are no wheels for PyPy any more.
- **`fo:external-graphic` inside a block** is laid out: it was dropped there, which is where XSL-FO wants images. It takes its height, follows `text-align`, and works in table cells.
- **PNG images of every kind** are drawn: gray, colour or palette, with 1 to 16 bits. Transparent parts are white.
- **An image that is missing or in another format than PNG and JPEG** is left out with a warning, and takes only the room that the document gives it.
- **Images keep their proportions**: the area had the width of the viewport and the height of the content; with only one of `content-width` and `content-height` the other follows from the image, and `scale-to-fit` works with only one of `width` and `height`.
- **`space-before` of a table** takes effect in the flow, in columns, in blocks and in cells; it was ignored there.
- **`text-align="start"` and `"end"`** take effect; only `text-align-last` knew them.
- **`space-after`** takes effect in single-column pages and between nested blocks; it was ignored there.
- **Table rows** are as high as their content or their declared `height`; previously every row had 30pt. Cells respect padding, borders, `display-align` and the order of several blocks.
- **Long tables** break between rows and repeat their header on every page; previously they ran over the bottom of the page. A break does not cut cells that span several rows.
- **`number-columns-spanned` and `number-rows-spanned`** take effect; whole numbers were ignored.
- **Text properties** (font, size, colour, alignment, line height, spacing) are inherited from the parent element, `fo:root` included.
- **Text in embedded fonts** shows the right characters in documents rendered from XSL-FO, also beyond U+FFFF, and can be copied; it showed wrong ones. The pages of the PDF now hold glyph IDs, no longer Unicode values, which matters only to programs that read these codes themselves.
- **Font subsetting takes effect** in documents rendered from XSL-FO; previously the whole font was embedded (a one-line Japanese document: 2.3 MB → 18 KB).
- **Glyph widths and font metrics** are written in thousandths of the font size, also for fonts whose em is not 1000 units; the letters of such fonts stood twice as far apart.
- **Entity and character references** in text (`&amp;`, `&#x416;`) are no longer dropped, and markup captured from foreign objects and XMP packets stays escaped. Entities that the document declares (`<!ENTITY co "Company">`) are replaced, in text and in attributes. A reference to any other entity, such as `&nbsp;`, is an error now; write `&#160;`.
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
- **PostScript output contains the images**, where it had gray rectangles.
- **`ParallelRenderer`** embeds the fonts that are registered with it; it silently fell back to the built-in Helvetica.
- **PDF clip paths (`W`/`W*`)** are now applied as real masks in the pure-Rust PDF renderer; previously discarded.

### Changed

- **The initial `font-family` is `sans-serif`**, as in Apache FOP; it was `serif`. PDF and PostScript show Helvetica unless a font is embedded, but text without a named font was measured as Times, so that lines ran over the right margin and `text-align="end"` missed it. SVG shows such text without serifs now.
- PNG images are decoded with `oxiarc-png`, and `fop-layout` reads the size of an image from its header; `fop-layout` no longer depends on the `image` crate.
- The 14 standard PDF fonts now carry distinct bold/italic AFM metrics; previously bold/italic variants reused the regular widths (wrong text measurement).
- `PropertyList` inherits all of the about 60 inheritable properties of XSL-FO 1.1 from the list that is set as its parent; it knew 14 of them. In documents, the text properties named above are inherited.
- XML is read with OxiXML 0.1.4, through `oxixml-quickxml-compat`, which has the API of `quick-xml`.
- PNG and JPEG output is drawn with `resvg` and `usvg` 0.51.
- Rust 1.89 or later is needed, and the manifests say so (`rust-version`).
- Public types that a program may have to follow:
  - `fop-layout`: `Area` has the new fields `child_flow` and `repeated_children`; `PageBreaker::split_area` takes a fourth argument, `empty_page`.
  - `fop-render`: `PdfDocument` has the new field `destinations`, `PdfFont` the new fields `char_to_orig_glyph` and `orig_glyph_widths`. `PdfPage::add_text` and `add_text_with_spacing` take the text as it is and write it as WinAnsi; a program that escaped `(`, `)` and `\` itself, or wrote octal codes, has to stop doing so.
  - `fop-pdf-renderer`: `GraphicsState` and the variants `FillPath`, `StrokePath` and `DrawImage` of `DrawCommand` have the new field `clip`; the variant `DrawGlyph` holds one struct.
- `LICENSE` has the official text of the Apache License 2.0; the wording of the former file differed from it in many places.
- `fop --help` and the documents say which options have no effect yet (such as `--title`, `--compress` and `--font-dir`), and their examples can be run as they are.

### Honesty

- **PDF/UA-1** now returns an explicit "not implemented" error instead of emitting `/MarkInfo /Marked true` with an empty `/StructTreeRoot` that falsely claimed conformance. Full tagged-PDF support remains future work.
- **Speed**: the documents said "10–1200× faster than Java FOP", which does not hold. The README now has a comparison with Apache FOP 2.12 that was measured with this version.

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

## Planned

- Tagged PDF (PDF/UA), with alternative text for images
- Digital signatures and certificate-based encryption
- AES-256 as the default encryption
- Text in PNG and JPEG output
- A font cache (`--cache`, `--flush`)
- XSLT without the external `xsltproc`
- PDF forms and further kinds of annotations
- Incremental updates

[0.1.4]: https://github.com/cool-japan/fop/compare/v0.1.3...0.1.4
[0.1.3]: https://github.com/cool-japan/fop/compare/v0.1.2...v0.1.3
[0.1.2]: https://github.com/cool-japan/fop/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/cool-japan/fop/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/cool-japan/fop/releases/tag/v0.1.0
