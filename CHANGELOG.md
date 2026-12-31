# Changelog

All notable changes to COOLJAPAN FOP are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.2.2] - Unreleased

### Added

- The `fop` command for macOS (arm64 and x86_64) and Linux (x86_64 and aarch64, static) is attached to each release on GitHub from now on, and to 0.2.1 afterwards. `brew install cool-japan/tap/fop` installs it without compiling.

## [0.2.1] - 2026-12-31

### Added

- `examples/oxixml-fop-dag.sh`: 19 stages with the commands `fop` and `oxixml`, from XML to PDF, PDF/A-2b, PDF/UA-1, PostScript, SVG and text, with a check of each result.

### Changed

- Version 0.2.1 of the `oxixml` crates is needed.

## [0.2.0] - 2026-12-31

This version replaces styling, layout and rendering, and breaks API compatibility with 0.1.x. [docs/LIMITATIONS.md](docs/LIMITATIONS.md) says what does not work yet.

### Corrections to earlier statements

An audit after 0.1.2 compared the documentation with the output. The entries for 0.1.0 to 0.1.2 below are left as they were published, but these statements in them, or in the documentation of those versions, were wrong:

- "Production ready", "10-1200x faster than Java FOP" and all other performance figures. No comparison had been made.
- Support for 16 languages, right-to-left text and automatic font fallback. The converted PDF was always in black Helvetica, and characters outside Windows-1252 became `?`.
- Property inheritance: it did not work in converted documents.
- Images, table page breaks, streaming with bounded memory, PDF/A conformance, and a matrix of CI jobs.

### Added

- Command lines of Apache FOP (`-fo in.fo -pdf out.pdf` and so on), `--title`, `--author`, `--subject`, `--pdf-version`, and exit codes for the kinds of failure.
- `--keywords`, `--no-compress` and `--encryption aes256|aes128|rc4`.
- **Fonts**: `--font-file` and `--font-dir` add fonts, `--no-system-fonts` leaves out those of the computer, in all formats and for everything. They can be repeated and apply to PDF, SVG, PostScript, PNG and JPEG. Characters that the selected font lacks come from any other font that has them.
- **Hyphenation**: `hyphenate="true"` divides words in 34 languages, with all properties of hyphenation (`hyphenation-character`, `hyphenation-push-character-count`, `hyphenation-remain-character-count`, `hyphenation-ladder-count`, `hyphenation-keep`). `--hyphenation LANG=FILE`, `hyphenation-base` and `hyphenation-pattern` in the configuration file, and `Engine::with_patterns` add patterns in the formats of TeX and Apache FOP. The text of an added hyphen in a PDF file is a soft hyphen. A soft hyphen in the text (U+00AD) is painted where a line ends at it. The feature `hyphenation` puts the patterns into a program; it is on in the command, in Python and in the package `fop`, and off in WebAssembly.
- **Thai, Lao, Khmer and Burmese** text is broken between words instead of at any letter (not in WebAssembly).
- **Files that a document names**: `--base-uri` and `--allow`, which limits what may be read. `xml:base` is respected. A picture that is missing, damaged or not allowed is reported with its place in the document.
- **Limits**: `--timeout`, `--limit NAME=NUMBER` and `--strict-limits`. A run that is stopped leaves no output file.
- **Messages about the document** have names and severities: `--severity` and `--abort-on`. The JSON report lists them. After a failure it has the `kind`, `code`, `file`, `line` and `column` of the error, and it is also written if a font or another file that an option names is missing.
- **Python**: `fop.Engine`, with fonts, access to files, limits, a time limit, and a function that receives the messages. It writes all formats, to `bytes`, files, streams, or page by page to a function, and has the options of the command: XSLT with parameters, a configuration file, PDF/A, PDF/UA, tags, encryption and document information. Ctrl+C and `CancelToken` end a conversion. Errors have classes of their own with `kind`, `line`, `column` and `code`, which derive from `RuntimeError` as before, and some also from `ValueError`, `OSError` or `TimeoutError`. The package has type stubs with `py.typed`. **WebAssembly**: `FopProcessor`, with fonts and other files from the page, limits, a time limit and messages.
- **WebAssembly**: `FopProcessor`, with fonts, pictures, stylesheets, the configuration file and patterns for hyphenation as bytes, limits, a time limit, and a function that receives the messages. It writes all formats, one file or one for each page (`process`), reads documents without converting them (`check`), and has the options of the command: XSLT with parameters, PDF/A, PDF/UA, tags, encryption and document information, with types for TypeScript. The npm package has XSLT, PNG and JPEG output and reads WOFF and WOFF2 fonts, and has 4.9 MB with gzip for that, instead of 3.0 MB. A defect in one call, or a function of the program that throws, does not make the module unusable for the next. A value of the wrong type is an error with a reason.
- **XSLT** is built in: `-xml` and `-xsl` need no other program such as `xsltproc` any more. Stylesheets are XSLT 1.0 with the essentials of 2.0 and 3.0. What they read is subject to `--allow` and the limits, and what the XML document names as external entities is read only with `--allow` or a catalog. `--foout` writes the XSL-FO document, `--param` sets parameters, and `--catalog` names XML catalogs. New messages: `xslt.message`, `xslt.dtd-not-read`, `xslt.xinclude-not-read`, `xslt.secondary-result`, `xslt.catalog-not-read` and `xslt.unknown-parameter`. The limits hold for the trees that a stylesheet makes, and `stylesheet-memory` (`Limits::max_stylesheet_memory`, `max_stylesheet_memory` in Python, `maxStylesheetMemory` in WebAssembly) for its strings, sequences and the texts that it parses: 400 MB, or 100 MB with `--strict-limits`. A parameter gets the type that the stylesheet declares for it, also with `static="yes"`.
- **Configuration file** of Apache FOP: `--config` (`-c`) and `--relaxed`. Everything in it that has no effect is reported: `config.unknown`, `config.no-effect`, `config.other-format` and `config.not-read`.
- The crate `fop-xslt`, which turns a stylesheet and a document into an `FoTree` without XML in between, and the feature `xslt` of `fop-cli`, which is on by default. For it, `FoTreeBuilder::events` takes a document as events, and there are `FoTree::set_default_page_size`, `ImageStoreOptions::with_default_dpi`, `Engine::with_image_options` and `Context::time_left`. `ImageStoreOptions` is no longer `Eq`.
- **SVG images** in the renderers: as shapes and text in PDF, SVG, PostScript, PNG and JPEG, also `.svgz`, with limits against hostile files, also for the work of filters, whose inputs count. What a format cannot show is reported: `render.svg-simplified`, `render.svg-as-pixels` and `render.svg-text-left-out`.
- **A new layout engine**, `fop_layout::DocumentLayout`. That of 0.1.x is gone. It gives one page after the other to a renderer and has inline content in lines, tables and lists that break, block-containers with places and turns, side floats, footnotes and before-floats with their separators, columns with blocks over all of them, and pictures. Its work grows with the length of the text, also for words of hundreds of thousands of letters. A page with many columns, or with a few that are very narrow, can have more ways to divide its text than can be compared; only some of them are tried then, and `layout.many-columns` reports each such page.
- **`fo:retrieve-table-marker`** (XSL-FO 1.1, 6.13.7): headers and footers of tables with sums carried forward, "continued" lines and whole rows that change from page to page and from column to column. Two markers of the same object with one name are reported.
- **Rounded corners** as in Apache FOP: `fox:border-radius` and the four properties such as `fox:border-before-start-radius`, with one radius or two. The names with `x-` still work. Each corner is judged by the two borders that meet at it, so that a box that a page break divides is round where it begins and where it ends. Background pictures are cut off by round corners.
- `visibility="collapse"` takes rows and columns out of tables, and the `height` of a table makes its last row higher.
- **Signals**: Ctrl-C, SIGTERM and, on Linux, SIGHUP stop the `fop` command cleanly, without temporary files and with exit code 130, 143 or 129; a second one ends it at once.
- `Context::checkpoint_before`, for steps that cannot be stopped once they have begun, and `StagedFile::temporary_path` and `commit_all`.
- **`fo:initial-property-set`** (XSL-FO 1.1, 6.6.4): the first line of a block in another font, size, colour or background, or in capitals. It is broken where its own letters end, also when it moves to a page of another width.
- **Pages are written one by one** in all formats and forgotten, so that long documents need little memory. Only a page that waits for the number of a later one stays, except in PDF. `--jobs` writes PDF pages in a second thread while the next ones are laid out; the file is the same.
- `convert` and `stream` of `PdfRenderer`, `SvgRenderer`, `PsRenderer`, `RasterRenderer` and `TextRenderer` turn an `FoTree` into the output, whole or page by page; `Conversion::standard`, `Conversion::lay_out` and `Engine::conversion_with`; `OutputFile` for files that get their names when they are complete.
- **Pictures** of `fo:external-graphic`, `fo:instream-foreign-object` and `background-image` are in the output of the `fop` command, Python and WebAssembly. `source-resolution` in the configuration file has an effect.
- **Tagged PDF** with `-a` (`--accessibility`), `<accessibility>` in the configuration file and `PdfDocument::accessible`: headings (`role`), paragraphs, lists, tables, links, footnotes and pictures in the order of the document, over pages and columns. `fox:alt-text`, `fox:abbreviation`, `fox:header`, `role` (also of `fo:wrapper`) and `xml:lang` have an effect on it. New warnings: `render.missing-alternative-text`, `render.role-ignored` and `render.language-ignored`.
- **PDF/UA-1** with `--pdf-ua`, `pdf-ua-mode` and `PdfCompliance::PdfUA1`, and **PDF/A-1a, 2a and 3a**. A document that cannot conform is refused with the reasons. Neither was checked with an independent validator.
- `PdfValidator` compares the structure of tagged files with the marked content of the pages and with the parent tree, and counts the cells of tables for PDF/UA; `with_pdfua` and `structure` are new.
- **PDF/A-2b, 2u, 3b and 3u** beside PDF/A-1b: `--pdfa=PROFILE`, `-pdfprofile`, `pdf-a-mode` in the configuration file and `PdfALevel`. They are written to the rules of ISO 19005 and were not checked with an independent validator. Fonts with CFF outlines, such as Noto CJK, can be used in all levels. In place of the standard fonts, those of the system with the same names are embedded, as in PDF/UA, or else fonts with the same widths: Liberation or another free one, of the files given or else of the system, or Arial, Times New Roman and Courier New where there is none, as on Windows and macOS. `--pdfa-transparency flatten` mixes transparent pictures with white for PDF/A-1b, which refuses them otherwise.
- `PdfValidator::with_pdfa`, which `--validate` uses with `--pdfa`: the rules of PDF/A for everything that this program can write.
- **PDF files as a whole**: page labels with the format and prefix of the page numbers; `starting-state`, colour, weight and style of bookmarks; `fox:destination` for references from other documents; links to pages of other PDF files, and `show-destination="new"` for them; `pdf:embedded-file`, `pdf:catalog` and `pdf:info` of Apache FOP. New warnings: `render.pdf-entry-ignored`, `render.new-window-ignored`, `render.transparency-flattened` and `render.color-profile-left-out`.
- Warnings for properties without an effect, such as `font-size-adjust`, `score-spaces`, `text-shadow`, `relative-position` and `indicate-destination`; [docs/LIMITATIONS.md](docs/LIMITATIONS.md#styles) has all of them. `clip` works for pictures.
- Three new crates: `fop-context` (limits, cancellation, deadline and events of a job), `fop-resources` (URIs, access policy and images) and `fop-fonts` (search, fallback, shaping, metrics and subsets of fonts).
- **The library `fop`**, the entry point for programs: `fop::process` converts XSL-FO, or XML with a stylesheet, to any format, with options for PDF, fonts, a configuration file, an access policy, limits, a timeout, cancelling and events, and one error type with kind, code and place. The command, Python and WebAssembly use it. Its parts, such as `xslt`, `raster` and `config`, are features.
- For programs without files or a clock of the system: `fop::Context::with_configuration_text` and `with_hyphenation_uri`, `PdfOptions::produced_at` (the date of a PDF file whose document gives none; it makes files repeatable), and `fop_xslt::set_time_source`. Without a clock, a stylesheet is an error (`XsltError::NoClock`) and no panic. The message about a font in memory that a configuration names has its URI (`FontSetBuilder::name_bytes`).
- `PdfDocument::encrypt`, and the complete metrics of the 14 standard fonts (`StandardFont` in `fop-types`).
- Warnings with line and column for input that is unknown, invalid or not supported.
- `Engine` and `Conversion` in `fop-render`: one set of fonts for layout and the PDF renderer. The `fop` command uses the fonts of the system.
- An acceptance corpus of whole documents, with expectations derived by hand from the XSL-FO Recommendation (`tests/corpus`), and fuzz targets for layout and the PDF reader. Its latest documents are a bank statement, a contract, a manual, a catalogue, a report in two languages and a certificate.
- **Guides** for [moving from Apache FOP](docs/README.md#moving-from-apache-fop) and for [FOP as a service](docs/README.md#fop-as-a-service), the example `embedding`, and [a table of all formatting objects and properties](docs/LIMITATIONS.md#all-objects-and-properties) with what each does, which a test makes from the output.
- A warning for `fo:color-profile`, which has no effect. The option `-copies` and more elements of the configuration file of Apache FOP are known by name in messages.
- `NOTICE`, with the parts derived from Apache FOP and the licences of libraries that ask for it, and the licence text in every crate.
- `deny.toml`, the dependency policy, and `rust-version` 1.89.
- `SECURITY.md`: how to report a weakness, and what the program promises for documents of strangers. A README for `fop-xslt`.
- Lints for the whole workspace: `unsafe_code` is forbidden, and `unwrap()` outside of tests gives a warning.

### Changed

- **Breaking: external entities of the XML document of a transformation (`-xml`) are refused.** `xsltproc`, which 0.1.x needed, reads every file that a document names, and so does Apache FOP; a document could bring any readable file into the output. Now such an entity is an error with its name and place, and exit code 1. `--allow` (`Context::with_access`, `allow` in Python, `addResource` in WebAssembly) with its place, or an XML catalog that leads to it, lets it be read. A document type definition that may not be read is left out with the warning `xslt.dtd-not-read`; `xi:include` has no effect, with the warning `xslt.xinclude-not-read`. In `fop-resources` there is `ResourceKind::InputEntity` for these files, which `AccessPolicy::any_local_file` does not allow; `Error::EXTERNAL_ENTITY` is the code of the error. What a stylesheet names is read as before, except that a text given to `parse-xml()`, or to `transform()` as `stylesheet-text`, and a `data:` document need the same permission for the files that they bring in.
- **Breaking: without the fonts of the system, none is used for anything.** PNG and JPEG fail with `--no-system-fonts` (`system_fonts=False` in Python, and by default in the library `fop`) if they have to draw a standard font and no similar one was given; the error names the font and how to give one (`FopError::FontMissing`, code `font-missing`). So does a filter over text of an SVG picture in the other formats. `PdfRenderer::without_system_fonts` in `fop-pdf-renderer` does the same for `--render-verify`. `RasterRenderer` with a `Conversion` uses only the fonts of its `Engine`.
- **Styles are computed while the document is read**, for all 272 properties of XSL-FO 1.1, by the property engine of `oxixml-fo`. Inheritance (also from `fo:root` and `fo:wrapper`), initial values, expressions, property value functions, shorthands, compound properties and the correspondence of absolute and relative sides follow the specification. Values that XSL-FO does not have but Apache FOP accepts (numbers without a unit, `ex`, alpha values) still work.
- **`FoTree` replaces `FoArena`** and has no lifetime parameter. A node has a `ComputedStyle` and the line and column of its element instead of a property list. `PropertyList`, `PropertyId`, `PropertyValue`, `PropertyValidator`, `ShorthandExpander` and `NestingValidator` are no longer public.
- Invalid values are ignored one by one, with the attribute as it is written in the warning. New warnings: a property does not apply to an object, an object is not allowed where it is, and the fonts of a system (`font="caption"`, `system-font()`) are not supported.
- **Command line**: options that had no effect are errors now, among them `--images-dir`. Only the document is written to stdout; messages go to stderr. The output appears under its name when it is complete. A failed run writes no output file and leaves an older one as it was.
- **PDF files** are compressed and contain the time of the conversion; `SOURCE_DATE_EPOCH` sets it. Encryption uses AES-256 by default.
- **PDF/A**: `--pdfa` fails with a list of reasons if the document cannot conform, instead of writing a file that claims conformance.
- **SVG** has one file per page (`out.svg`, `out-page2.svg`); on stdout, in the bindings and with `SvgRenderer::convert` the pages are below each other. PNG files have a white background unless `RasterRenderer::with_transparent_background` is used.
- **Library**: the functions of 0.1.x for layout and output are replaced; see [Moving from 0.1.x](#moving-from-01x). `PdfSecurity::compute_encryption_dict` and `EncryptionDict::encrypt_data` return a `Result`.
- **Fonts in PDF files** are chosen before the lines are broken, and measured and painted alike, with kerning, ligatures and joined letters. A damaged glyph is printed as a box and does not affect the rest of its font. Each problem with a font is reported once.
- **SVG, PostScript, PNG and JPEG** have every letter at the same place as PDF, in the fonts that were measured: `SvgRenderer::for_conversion`, `PsRenderer::for_conversion` and `RasterRenderer::with_conversion`. PostScript embeds the outlines of fonts that are not standard ones, and prints a box in place of `?` for a character without a font. The feature `raster` turns on `system-fonts`.
- **PNG and JPEG** pages are painted directly, without a detour through SVG and without `resvg`. Fonts with coloured glyphs are shown in colour, among them the emoji of the system. Pictures that are reduced to half their size or less are averaged instead of sampled.
- **Pictures** are decoded by `fop-resources` for all output formats: PNG, JPEG, BMP, TIFF and GIF, with transparency, CMYK, palettes, 16 bits, colour profiles and the orientation in EXIF data. A picture is stored once in a PDF file, and one that is damaged is left out instead of ending the conversion. The version of the PDF rises to what the pictures need, and PDF/A-1b refuses transparency and 16 bits.
- **`letter-spacing` and `word-spacing`**: a space gets `word-spacing` and no longer `letter-spacing` too.
- **Python** 3.9 or later is required. `FopConverter` uses the fonts of the system and writes the title and other metadata, and `verbose` has an effect. So has `setVerbose` in WebAssembly.
- **Python wheels** are installed and tested on each platform before they are published, and only for a tag that is the version, such as `v0.2.0`. A manual run of the workflow publishes only if that is chosen, and only the commit that has the tag. There is one wheel for each platform, for CPython 3.9 and later; other kinds of Python need the source distribution. The page on PyPI shows the README.
- **WebAssembly** throws `Error` objects with `name`, `kind`, `code`, `file`, `line` and `column` instead of strings. In Rust, `FopConverter::fo_to_pdf`, `fo_to_svg` and `fo_to_text` return `fop_wasm::error::Failure`. `supportedFormats()` returns the names of all formats of the build. The methods of `FopConverter` that JavaScript calls take a `JsValue` in Rust.
- **A `master-reference` that names no page master** is the event `layout.unknown-page-master` with the severity error, instead of the warning `fo.unsupported-element`, so that `--abort-on error` stops at it. Without that, the document is still converted, with pages of A4.
- **Checks without layout look up references**: `--validate-only`, `fop::check`, `check` in WebAssembly and the new `Engine.check` in Python find page masters, regions and ids that do not exist, with the events of a conversion. In Rust: `Job::check_references` and `fop_layout::check_references`. `strict-validation` refuses these documents, also in a conversion, as well as missing properties and page masters with the same name. `--strict` can be used with `--validate-only` and turns that on.
- **What was only written to the log is an event now**, which the JSON report, `--severity`, `--abort-on`, the library and the bindings see: `render.metadata-left-out`, `fonts.not-shaped`, `fo.problems-omitted`, `options.password-shortened`, `options.useless-restrictions`, `render.svg-simplified` for mistakes and `@media` rules in SVG pictures, and `render.pdf-entry-ignored` for a date in the metadata that is none. The messages of the SVG library are shown with `-v` only.
- `--render-verify` reports each thing that it cannot draw once, as the warning `verify.not-checked`, and says at the end that the check is incomplete. With `--strict`, which no longer needs `--validate`, that is a failure with the exit code 3.
- `ImageStore::jpeg_stream` takes the `Context` and returns a `Result`.
- **Values that are reported as invalid** and ignored are also functions that give a value of the wrong type, such as `color="from-parent(font-size)"`, divisions by zero, lengths beyond the range of numbers, a `font-weight` outside 100 to 900, and `line-height="auto"`.
- **PDF reader** (`fop-pdf-renderer`): rewritten. It has limits for damaged or hostile files, reports everything it skips or approximates, and has a strict mode. It draws what FOP writes, also CFF fonts, form XObjects, transparency groups, soft masks, blend modes, gradients, patterns and the appearances of annotations. What remains is in its [README](crates/fop-pdf-renderer/README.md#what-is-supported).
- The `quick-xml` dependency comes from `oxixml-quickxml-compat`. Version 0.2.0 of the `oxixml` crates is needed.
- PNG, JPEG and font files are read with `oxiarc-png`, `oxiarc-jpeg` and `read-fonts`. The crates `png`, `jpeg-decoder`, `jpeg-encoder`, `image` and `resvg`, and with them `flate2` and `miniz_oxide`, are no longer among the dependencies. `usvg` still is, for SVG images, but without its default features; `ttf-parser` is only with the feature `woff` of `fop-fonts`.
- The READMEs, the package descriptions and the `fop` command no longer present the product as Apache FOP.
- `LICENSE` contained a text that differed from the Apache License, Version 2.0 in several clauses. It is replaced by the official text, which is the licence that the packages have always declared.
- The examples are registered and build again. Those that showed features which do not work are removed.

### What breaks for users of 0.1.3

Version 0.1.3 was released while this version was in development. Several of the errors under "Fixed" are also fixed there, some in another way. These things are different from 0.1.3:

- **The default font** is that of the initial `font-family`, `serif` (Times), and not `sans-serif` (Helvetica). For the look of 0.1.3 write `font-family="sans-serif"` on `fo:root`.
- **`line-height="normal"`** is 1.2 times the font size and not 1.0, so that a page has fewer lines.
- **`--encryption`** is `aes256` if it is not given, and not `rc4`. Without a password or a restriction it is an error and not a warning.
- **Relative addresses of pictures** start from the directory of the document and not from the current directory.
- **Pictures that do not name their resolution** have 72 pixels per inch and not 96: they are a third larger where the document gives no size.
- **Columns** are read from `fo:region-body`, where XSL-FO has them. `column-count` and `column-gap` on `fo:flow` are ignored with a warning. The columns of the last page are filled one after the other and not made equally long.
- **The `extent` of a region** is no longer added to the margins of the region body: the margins alone keep the text free of headers and footers. Static content for a region with a `region-name` of its own is shown.
- **Files of single pages**: PNG has `out.png`, `out-page2.png` and so on, without `out-page1.png`. SVG has one file for each page.
- **Unknown elements** are a warning and no longer end the conversion. An external entity in an XSL-FO document is left out with a warning; it was an error.
- **Characters that the font lacks** come from another font, or are a box, and not `?`. For PDF and PostScript, a font lacks what it has only as a picture or in layers of colours, as most emoji.
- **Rust**: the interfaces of the crates below `fop` are replaced, also those that were new in 0.1.3. `FontSetBuilder` and `Engine` replace `FontConfig::add_font_data`, `FontConfig::registry` and `with_font_registry`; `Conversion::lay_out_in_two_threads` replaces `ParallelRenderer::render_with_fo`; `random_file_id` is gone, because `PdfDocument::encrypt` makes the identifier. The table under [Moving from 0.1.x](#moving-from-01x) has the rest.
- **Python** 3.8 is no longer supported. **WebAssembly** throws `Error` objects and not strings.

### Moving from 0.1.x

A program that converts whole documents needs only the library `fop`, see the [README](README.md#rust). The rest of this section is for those that use the crates below it.

The libraries of 0.1.x laid out a tree into an `AreaTree` that was in memory as a whole, and gave it to a renderer. Now a renderer takes the tree of formatting objects and calls the layout itself, page by page:

```rust
let fo_tree = FoTreeBuilder::new().parse_str(xsl_fo)?;
let pdf = PdfRenderer::new().convert(&fo_tree)?;
```

| 0.1.x | 0.2.0 |
|---|---|
| `FoTreeBuilder::parse(Cursor::new(text))`, `FoArena` | `FoTreeBuilder::parse_str(text)`, `FoTree`; a node has a computed `style` instead of a property list |
| `LayoutEngine::layout`, `PdfRenderer::render` and `render_with_fo` | `PdfRenderer::convert`, or `convert_with` for settings from `PdfRenderer::document` |
| `SvgRenderer::render_to_svg` and `render_to_svg_pages`, `PsRenderer::render_to_ps`, `TextRenderer::render_to_text`, `RasterRenderer::render_to_raster` | `convert` of the same renderer |
| `StreamingLayoutEngine`, `StreamingPdfRenderer` | `stream` of a renderer, with `Conversion::lay_out`; see the example `streaming` |
| `ParallelRenderer` | `Conversion::lay_out_in_two_threads` |
| `FontConfig`, `with_font_config`, `with_system_fonts` | `FontSetBuilder` of `fop-fonts` and an `Engine`; its `Conversion` goes to `for_conversion` or `with_conversion` |
| `AreaTree`, `Area`, `AreaId`, `AreaType` for looking at a layout | a `PageSink` for `DocumentLayout`, which gets each `PageArea`; see the example `layout_demo` |
| `KnuthPlassBreaker`, `PageBreaker`, `TableLayout`, `ColumnWidth`, `ListLayout`, `ListMarkerStyle`, `measure_text_width` and the module `layout` | gone; `DocumentLayout` does the work of all of them |
| `SimpleDocumentBuilder`, `PdfPage`, `PdfGraphics`, `PsDocument`, `SvgGraphics` and other builders of pages by hand | an XSL-FO document; there is no writer for single drawing commands. A finished page of SVG is an `SvgPage` |
| `PdfDocument::to_bytes`, `add_page`, `embed_font` and so on | `PdfDocument` has only the settings of a file: information, bookmarks, version, compression, PDF/A and encryption |
| `ImageInfo`, `ImagePlacement`, `ImageFormat` of `fop-render` | `ImageStore` and `ImageFormat` of `fop-resources` |
| `extract_dc_fields`, `generate_xmp_metadata` | `PdfDocument::info` has the entries of the document; the XMP packet is made from it |
| the modules in `fop_render::pdf`, such as `compliance`, `document`, `security` and `validator` | the names in `fop_render::pdf` |
| `PdfFont`, `FontManager`, `ImageXObject`, `PdfBuiltinFont`, `extract_outline_from_fo_tree` | gone; the renderer writes fonts, pictures and bookmarks by itself |
| `FontMetrics`, `FontRegistry` | `StandardFont` of `fop-types`, and `FontSession` of `fop-fonts` for all other fonts |
| `Expression`, `EvalContext`, `Percentage`, `LengthUnit`, `FontContext`, `Size`, `Rect` of `fop-types`; `PropertyList`, `PropertyId`, `PropertyValue`, `PropertyValidator`, `ShorthandExpander`, `NestingValidator`, `EntityResolver`, `RelativeFontSize` of `fop-core` | gone; `ComputedStyle` has the finished values |
| `fop_core::Namespace` | `fop_core::xml::Namespace` |
| `FopError::XmlErrorWithLocation` | `FopError::XmlError`. Variants that nothing returned are gone, and `FopError::Conformance` and `FontError::MustEmbed` say that a document cannot conform to PDF/A or PDF/UA |
| the modules `image`, `parallel`, `ps`, `raster`, `svg`, `text` of `fop-render` | the names at the root of the crate |
| the modules `error`, `glyph`, `graphics`, `image`, `rasterizer`, `text_extract` of `fop-pdf-renderer` | the names at the root of the crate, and in `content` those that a `DrawCommand` has; `PdfRenderer::extract_text` and `render_page` do the work |

The output changes as well, and pages can break at other places. Besides what is under "Changed" and "Fixed": the height of a line is 1.2 times the font size if the document does not say, words that are too long for a line are broken with a warning, a page without a size is A4, and the text is set in the font that the document asks for, or a similar one, instead of always in Helvetica. A document can give warnings that were not there before: they name what 0.1.x left out silently.

### Fixed

- **Tables with a percentage width in lists** (`width="100%"` above all, as stylesheets for DocBook and DITA write it) take that share of the room of the `fo:list-item-body` or `fo:list-item-label`, and do not stick out by its indent any more. So do block-containers, nested tables and paddings there. The Recommendation says otherwise by the letter (7.15.7).
- **A number in a narrow label**, such as "10." in a list that was made for "9.", stays in one line if the space before the text of the item has room for it.
- **A required property that is missing**, such as `src`, `ref-id` or `master-name`, does not end the conversion any more, for which there was no line. It is the error `fo.missing-property` with its place, and the rest of the document is converted. New warnings: `fo.missing-destination` for a link or bookmark without a destination, and one for `xml:id`, which has no effect. `FopError::MissingAttribute` is gone.
- An error in a document is reported, and stops the conversion with `--abort-on error`, also if there were 1000 warnings before it.
- The warning about colours in CMYK no longer looks at ids, texts and addresses.
- **Links to an object that is on no page** are left out of PDF files; they were annotations that did nothing.
- **Substitute fonts** are of the same kind as the font that lacks a character: with or without serifs, or for typewriters. A word is in one font and not in two: "Łódź" in Helvetica is in Liberation Sans or a similar font as a whole. Letters in `Symbol` or `ZapfDingbats` keep their weight and style.
- **`vertical-align="top"` and `"bottom"`**, `before-edge` and `after-edge` align with the edges of the line and not with the text around.
- **Side floats and automatic columns** are as wide as the `fo:block-container` or the table in them says, and not as the text in it would be without breaks.
- **`text-align` and `text-align-last`**: `left` is `start` and `right` is `end` in every writing mode (7.16.9).
- **`margin="auto"`** beside a table or container with a width puts it in the middle, or at the other side.
- **`reference-orientation`** takes only the seven angles of 7.21.3. Others were rounded in silence, and are invalid values now.
- **`keep-together.within-line="always"`** holds inside of words, such as the number in the label of a list item.
- **Static content for a region body** is shown on pages without a part of the flow, such as "This page intentionally left blank".
- **Arabic text as PDF/A-1a**: long lines of raised and lowered letters no longer lead to numbers that PDF/A-1 forbids. A Thai tone mark over SARA AM is part of the text of tagged files.
- **PNG and JPEG**: the Greek mu (U+03BC) was drawn as a proportional sign.
- **Texts in SVG pictures** can need several fonts, and mix scripts and directions.
- **SVG output** of a line that is one Arabic or Indian word was not well-formed. The output has `xml:lang`, and `fox:alt-text` as the `<title>` of a picture.
- **Plain text** has the parts of a line from right to left in the order of reading, and `fox:alt-text` instead of `[IMAGE]`.
- **Tagged PDF**: `role="TD"` holds for a cell of a header, `role="TH"` in a body is the head of a row, and an SVG picture in the document is described by its `<title>`.
- **Links to an object that does not exist** are text without an annotation, instead of a destination that no reader finds. The problem is reported once.
- A picture that is refused for its number of pixels takes no room any more (`ImageStore::admit`).
- **Windows**: a directory that `--base-uri`, `Context::with_base` or `base_url` names as `C:\pictures`, without a backslash at the end, is the base, and not the directory above it. Stylesheets and entities named by such paths can name others in turn, a document on a network share can be converted (what it names there is not read), and output can go to `NUL`.
- An `fo:block-container` with a border and without margins is not reported as too wide.
- New warnings: colours in CMYK that become RGB (`render.cmyk-as-rgb`, from `FoTree::first_cmyk`), pages that viewers do not show (`render.page-too-large`), pictures that cover what is beside their area, columns of tables that lose width, and alternating writing modes.
- PostScript files name the sizes of their paper (`%%DocumentMedia`).
- **Subtractions with a space before the minus only**, as in `font-size="22pt -2pt"`, are calculated for all properties. Those that cannot be negative were refused.
- **`language`, `script` and `country` on `fo:root`** are the language of the document, as `xml:lang` is, so that `--pdf-ua` accepts what DocBook XSL writes.
- **`rdf:RDF` directly in `fo:declarations`** is the metadata of the PDF file; it was left out.
- The limit `image-pixels` holds for JPEG pictures in PDF files, too.
- The message about a version of PDF that is too low names the configuration file if it comes from there.
- **The hyphen** of a divided word is `-` in fonts whose U+2010 is as wide as a letter, such as those for Chinese and Japanese. A `hyphenation-character` of the document is used as it is. `TextStyle::hyphen` and `Language::hyphenation_character` are `None` without one.
- **Tagged PDF**: poppler lost the text after ligatures, Thai vowels and other places with a replacement text; these are not inside other marked content any more. A second header or footer of a table is a `TBody`. The whole `xml:lang` is written, also with variants.
- **The prefix `fox:` of another namespace** no longer makes an attribute one of Apache FOP.
- A region body that reaches beyond the paper is reported.
- `xml:lang=""` takes back the language of the elements around it, as XML 1.0 says, and
  `xml:lang="inherit"` is no language of its own.
- `--timeout` holds for the pages of `--render-verify`, too.
- The hyphen at a soft hyphen (U+00AD) where a line ends was missing in PDF, SVG, PostScript, PNG and JPEG, although there was room for it.
- **Fonts in PDF files**: the default width of an embedded font is an integer. Some viewers spread out the letters of fonts such as Liberation Mono.
- **Inheritance**: `font-size`, `line-height`, `color`, `font-family`, `font-weight`, `font-style`, `text-align` and all other inherited properties set on `fo:root`, `fo:page-sequence`, `fo:flow`, `fo:wrapper`, tables, lists or blocks reach the text of the blocks and inlines in them.
- **`font-weight="bold"`, `font-style="italic"`** and font names with spaces or quotes select the right font.
- **`fo:wrapper`** no longer hides its content.
- **Column widths of tables** in percent or `proportional-column-width()`, `number-columns-repeated` and `number-rows-spanned` are honoured.
- **`size="landscape"`** turns the page, which is A4 without a size.
- **Components of properties**, such as `line-height.minimum` and `space-before.optimum`, are read; they were ignored. A component that is not given keeps its value, and one can be `inherit`.
- **Percentages** in indents, margins, spaces and the margins and extents of page masters refer to the size that XSL-FO names, and those of `baseline-shift` to the line height of the parent.
- **Columns**: `column-count` and `column-gap` are read from `fo:region-body`, and the columns continue on the next page.
- **`fo:leader`** with a `leader-pattern-width` of zero no longer ends the program.
- **`fo:basic-link` in an inline** or link is laid out.
- **Long expressions** with more than 500 operators in a property value are reported as invalid; they could exhaust the stack.
- **SVG, PNG and JPEG with several pages**: a file such as `out-page2.svg` no longer overwrites the document or stylesheet that it was made from; the conversion ends with an error, like that for `out.svg`.
- **Python**: wheels are not linked to `libpython` any more; with a current `maturin` they could not be built on Linux.
- **WebAssembly**: `validate()` returns valid JSON whatever the error message contains.
- **Text**: `&amp;`, `&#160;` and other references, text after comments and CDATA sections are no longer lost. Entities of the DTD and other encodings than UTF-8 are read.
- **Whole documents are no longer rejected** for `#ccc`, `rgb()`, `fo:title`, `single-page-master-reference`, `text-align="inside"` or an invalid value. Invalid values are reported and ignored.
- **Unspecified backgrounds and borders** are no longer painted: a transparent background used to be a black box. Borders of `fo:table` and `fo:table-cell` and `border-before/after/start/end-*` are painted.
- **`opacity`** takes effect.
- **`line-height`**: blocks honour it, and `0` is accepted.
- **`font-size` in `em` or `%`** refers to the size of the parent; it was ignored.
- **Lists** and **blocks nested in blocks** are laid out.
- **Page breaks**: content that is taller than the page continues on the next one, with headers and footers, `break-before`, `break-after`, keeps, and widows and orphans. So do tables, with their headers and footers. A page is as full as it can be, also before a chapter and beside footnotes.
- **Inline elements** (`fo:inline`, `fo:basic-link`, `fo:page-number` and others) stay in their line; each used to begin a new one.
- **Rows of tables** are as high as their content or their `height`, cell padding has an effect, and captions and the backgrounds of rows are painted.
- **Space**: `space-after`, margins, padding and spaces that meet follow the Recommendation. `line-height="normal"` is 1.2 times the font size.
- **Page numbers** have the format and the first number of their page sequence, with `fo:folio-prefix` and `fo:folio-suffix`. Static content for regions with a name of their own, footnotes, floats, columns and block-containers are where they belong.
- **Text output** reads columns one after the other.
- **Lines** are broken with the Knuth-Plass algorithm; there was no line breaking before.
- **`fo:retrieve-marker`** takes the marker of its page. The content of a marker has the styles of the place that retrieves it.
- **`table-layout="auto"`** measures the cells. Tables directly in `fo:flow` appear.
- **Text in PDF files** is painted in its `color` and in the standard font that `font-family`, `font-weight` and `font-style` select. Latin text outside ASCII, Greek letters and many signs display and extract correctly. A character that no font has is printed as a box, with a warning. `letter-spacing` and `word-spacing` end with their text, `text-align="justify"` reaches the right edge, baselines are where the Recommendation puts them, and dots of leaders are visible.
- **Embedded fonts** show the right glyphs with the right widths, as compressed subsets. OpenType fonts with CFF outlines and faces of collections are supported, and embedding permissions are respected. A file has only the fonts that its pages use.
- **Links and bookmarks** lead to the page and position of their element, accept `url(...)`, and have readable titles outside ASCII.
- **PDF documents** have no made-up title.
- **SVG, PostScript, PNG, JPEG and plain text**: PostScript pages are no longer upside down, PNG and JPEG have text, SVG pages are no longer drawn over each other, and words in plain text are separated and in reading order.
- **Deep nesting, huge lengths and invalid colours** no longer end the program.
- **Metrics**: the bold and italic standard fonts have widths of their own. The widths of all characters are right.

### Security

- **Encryption** covers all text, images, fonts and metadata, and different documents no longer share one key. Before 0.1.3, only page contents were encrypted, and files with AES-256 could not be opened. A user password alone protects the file as well.
- **Encrypted files always have a random file identifier**, also with `rc4` and `SOURCE_DATE_EPOCH`, so that they are different each time. With that variable, two documents that differed only in a picture or a font had the same key for RC4.
- **PDF/UA-1** returns an error instead of a file that falsely claims conformance.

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

[0.2.2]: https://github.com/cool-japan/fop/compare/v0.2.1...0.2.2
[0.2.1]: https://github.com/cool-japan/fop/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/cool-japan/fop/releases/tag/v0.2.0
[0.1.3]: https://github.com/cool-japan/fop/releases/tag/v0.1.3
[0.1.2]: https://github.com/cool-japan/fop/releases/tag/v0.1.2
[0.1.1]: https://github.com/cool-japan/fop/releases/tag/v0.1.1
[0.1.0]: https://github.com/cool-japan/fop/releases/tag/v0.1.0
