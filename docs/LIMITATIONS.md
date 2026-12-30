# Apache FOP Rust - Known Limitations

**Version:** 0.1.4, in development
**Last Updated:** 2026-12-30

## Overview

This document describes known limitations, missing features, and differences from the Apache FOP Java implementation. The Rust implementation covers a part of the XSL-FO 1.1 specification. Most of the limits below cause no error message, so compare the output with what you expect.

---

## Missing XSL-FO 1.1 Features

### Missing or Incomplete

#### Text Inside a Line
- **Inline elements** - Each `fo:inline`, `fo:basic-link`, `fo:page-number`, `fo:page-number-citation`, `fo:leader`, `fo:footnote` and `fo:external-graphic` in a block is printed on a line of its own. `Page <fo:page-number/> of 7` takes three lines.
- **Long inline text** - Text in `fo:inline` and `fo:basic-link` is not broken into lines and can run off the page.
- **Nested inline elements** - Several elements in one `fo:inline` overlap; a page number or a link in an `fo:inline` is dropped.
- **Dropped with their text** - `fo:wrapper`, `fo:bidi-override`, `fo:inline-container`, `fo:character` and `fo:instream-foreign-object`.
- **`fo:leader`** - A rule always fills the whole line; dots appear only in text output.
- **White space** - Spaces next to an inline element are removed. `white-space="pre"` and `linefeed-treatment="preserve"` have no effect.

**Workaround:** Use one block per piece of text, or the cells of a table for text side by side.

#### Floats and Footnotes
- **`fo:float`** - Left and right floats (also `start`, `end`, `inside`, `outside`) work as direct children of a single-column `fo:flow`, and so does `clear`. `float="before"`, floats in a block and floats in a multi-column flow are dropped with their text.
- **`fo:footnote`**, **`fo:footnote-body`** - The footnote is printed at the bottom of the page, below a separator line. The text of the page does not make room for it: on a full page the two overlap. If the block with the footnote moves to the next page, the footnote stays on the page before.

**Workaround:** Use a table for content side by side; print footnotes as normal text at the end of a section.

#### Page Masters and Regions
- **Regions** - Static content for `region-before`, `region-after`, `region-start` and `region-end` is printed on every page of the page sequence, even if the page master of a page does not have the region. A first page without a header is not possible.
- **Region names** - Static content for a region with a `region-name` of its own is not printed. Use the standard names (`xsl-region-before`, ...).
- **Region size** - The `extent` of a region is added to the margins of `fo:region-body`. In XSL-FO the extent lies inside these margins, so `fo:region-body` is smaller than in Java FOP.
- **Region backgrounds** - Not drawn.
- **`fo:repeatable-page-master-alternatives`** - `page-position`, `odd-or-even` and `blank-or-not-blank` select the page master of each page. All pages are filled as if they had the `fo:region-body` of the first page, and a page master for the last page is used only if its `fo:region-body` has the same size.
- **`fo:single-page-master-reference`**, **`fo:repeatable-page-master-reference`** - Not supported; the document is refused with an error.

**Workaround:** Give all page masters of a page sequence a `fo:region-body` of the same size.

#### Page Numbers
- `fo:page-number` and `fo:page-number-citation` work. `format`, `initial-page-number` and `force-page-count` have no effect: the pages of the document are numbered 1, 2, 3, ...
- `fo:page-number-citation-last` prints nothing.

#### Advanced Typography
- **Widow/orphan control** - Works: `widows` and `orphans` (2 lines by default) are respected when a paragraph is split between pages.
- **Hyphenation** - Not implemented; `hyphenate="true"` has no effect. A word that is longer than the line runs over the margin.
- **Justified text** - The spaces are not stretched, and lines can run slightly over the right margin. Use `text-align="start"`.
- **Ligatures and kerning** - Not applied.

**Workaround:** A zero-width space (`&#x200B;`) allows a line break inside a long word.

#### Writing Modes
- **Right-to-left (RTL) text** - Not implemented; `writing-mode="rl-tb"` and `direction="rtl"` have no effect.
- **Vertical text** - Not implemented; `writing-mode="tb-rl"` has no effect.
- **Bidirectional text (BiDi)** - Not implemented; characters are printed from left to right in the order of the input, and letters are not joined.

**Impact:** Arabic and Hebrew text comes out in the wrong order; Arabic and Indic letters are not shaped.
**Workaround:** Convert the text before it goes into the XSL-FO document: visual order from left to right, and presentation forms (U+FE70-U+FEFF) for Arabic. Write each line as a block of its own with `text-align="right"`; if a block breaks into several lines, they come out in the wrong order.

---

## Partial Implementations

### Property Support

#### Names and Values
- Names with a dot, such as `keep-together.within-page` or `space-before.optimum`, are ignored. Use `keep-together` and `space-before`.
- Percentages and `em` work for `font-size`, percentages also for `line-height`. They are ignored for indents, spaces, column widths and image sizes; use lengths such as `10pt` or `5mm`.
- Colors can be written as `#RRGGBB` or with a basic name (`red`, `navy`, `orange`, ...). `#RGB`, `rgb(...)` and other names are ignored.

#### Shorthand Properties
- ✅ `margin`, `padding` → the four sides
- ✅ `border`, `border-top/right/bottom/left`, `border-width`, `border-color`, `border-style`
- ✅ `font` → style, variant, weight, size, line height and family
- ⚠️ `background` → only the color is used; `background-image` is not drawn
- ❌ `border-before`, `border-after`, `border-start`, `border-end` → ignored; the single properties, such as `border-before-width`, work

#### Initial Values
- See `crates/fop-core/src/properties/initial_values.rs`
- The initial `font-family` is `sans-serif`, as in Apache FOP; see [Fonts](#fonts) for what PDF shows
- `line-height="normal"` is the font size; set for example `line-height="1.2"` on `fo:root` for more space

### Layout Features

#### Blocks
- `margin-*` and `padding-*` have no effect on blocks. Use `start-indent`, `end-indent`, `space-before` and `space-after`; in table cells padding works.
- `space-after` and the `space-before` that follows are added; XSL-FO uses the larger of the two.
- `fo:block-container` is laid out like a normal block: `width`, `height`, `absolute-position`, `reference-orientation` and `overflow` have no effect.

#### Keep Constraints
- ✅ `keep-together`, `keep-with-next` and `keep-with-previous`; every value except `auto` means `always`
- ⚠️ A `keep-together` block that moves to the next page takes the block before it along

#### Break Properties
- ✅ `break-before` and `break-after` with `page`, `odd-page` and `even-page`, on direct children of `fo:flow`
- ✅ `break-before="column"` in a multi-column flow
- ❌ Breaks on blocks inside other blocks, `page-break-before` and `page-break-after` are ignored

#### Columns
- ⚠️ `column-count` and `column-gap` are read from `fo:flow`; on `fo:region-body`, where XSL-FO has them, they are ignored
- ⚠️ A paragraph is not split between columns; if it is longer than a column, it runs off the page
- ❌ `span="all"` is ignored

#### Tables
- ✅ Fixed and automatic layout, cells that span columns or rows, nested tables, a header that is repeated on every page
- ⚠️ `column-width` must be a length. With percentages or `proportional-column-width()` and `table-layout="fixed"`, cells are lost. Give every column a width such as `30mm`
- ⚠️ `number-columns-repeated` is ignored; write one `fo:table-column` per column
- ⚠️ A row is not split between pages. A row that is taller than a page is cut off, and the rows after it are lost
- ⚠️ The footer is printed only at the end of the table; `width` and margins of the table have no effect
- ❌ `fo:table-and-caption` is dropped with its table; use `fo:table`

#### Markers
- ⚠️ The content of `fo:marker` must be in an `fo:block`; plain text is not printed
- ⚠️ By default `fo:retrieve-marker` prints nothing on a page without a marker; use `retrieve-position="first-including-carryover"`

---

## Output Format Limitations

### PDF Generation

#### Supported (PDF 1.4)
- ✅ Text in embedded TrueType fonts, with only the glyphs that are used
- ✅ Images (PNG, JPEG)
- ✅ Background colors and borders (`solid`, `dashed`, `dotted`; the other styles are drawn solid)
- ✅ Bookmarks and internal links to an `id` on a block, a block container, a list, a list item or a page sequence. An `id` on another element, such as `fo:inline`, `fo:table` or `fo:external-graphic`, is not found, and the link leads nowhere
- ✅ External links that start with `http:`, `https:` or `mailto:`, with or without `url(...)`
- ✅ Document metadata (XMP in `fo:declarations`) and language (`xml:lang` on `fo:root`)
- ✅ Encryption with user password, owner password and permissions (`--noprint`, `--nocopy`, `--noedit`, `--noannotations`). The default is RC4-128, which only old readers need; use `--encryption aes256`, which writes PDF 1.7. Without a password or a permission option the file is not encrypted
- ⚠️ PDF/A-1b: `--pdfa` writes the PDF/A-1b metadata and an sRGB output intent and refuses encryption, but the result is not valid PDF/A yet: the file has no ID, and text without an embedded font and transparency are not refused

#### Not Supported
- ❌ Text styling: text is always black and regular. `color`, bold, italic, `text-decoration`, `text-transform` and small caps have no effect. With the Rust API a bold or italic font file can be registered under a name of its own, see [I18N_CAPABILITIES.md](I18N_CAPABILITIES.md)
- ❌ `letter-spacing` and `word-spacing` for one block only: they also change the text after it on the same page
- ❌ PDF/UA and tagged PDF (accessibility): `--pdfua` ends with an error
- ❌ PDF/X compliance (print production)
- ❌ PDF forms (AcroForms)
- ❌ Compression of page content and fonts (images are compressed)
- ❌ Type 1 PostScript fonts
- ❌ PDF layers (optional content)

**Workaround:** Post-process PDFs with external tools for valid PDF/A, tagging or compression.

#### Fonts
- Fonts can be embedded only with the Rust API. The command line and the WebAssembly and Python bindings have no way to do it.
- Text without an embedded font is printed in Helvetica, whatever `font-family` says. Lines are still measured with the font that is named there: text in `serif` or `Times` can run over the right margin, text in `monospace` or `Courier` ends too early. Name Helvetica or no font at all.
- In Helvetica and the other standard fonts, letters with accents and signs such as `€` are measured with an average width, so that a right-aligned line can miss the margin by one or two points.
- Without an embedded font only Western European characters can be printed; others become `?`, with a warning in the log.

#### Images
- PNG: all kinds; transparent parts are printed white. JPEG: CMYK images have wrong colors.
- Images in other formats (GIF, TIFF, BMP, SVG) and missing files are left out, with a warning in the log.
- `src` takes a file name, `url(...)` or a `data:` URI. Images are not loaded from the network.
- `content-width` and `content-height` take lengths and `scale-to-fit`, `scale-down-to-fit` and `scale-up-to-fit`, which need a length for `width` or `height`. Percentages are ignored.
- An image is a line of its own in its block. Directly in `fo:flow`, where XSL-FO does not allow it, it is dropped.

### SVG Output
- ✅ Text with its color and font family, boxes, images
- ⚠️ All pages are drawn in one file on top of each other; use it for documents with one page
- ⚠️ Borders are always solid

### PostScript Output
- ✅ PostScript Level 2 with text, boxes and images
- ⚠️ Only the Helvetica family and Western European characters; others become `?`, with a warning
- ⚠️ Borders are always solid

### PNG and JPEG Output
- ✅ One file per page; several pages give `name-page1.png`, `name-page2.png`, ...
- ❌ Text is missing: only boxes, borders and images are drawn

**Workaround:** Write a PDF and convert it to images with another tool.

### Text Output
- ✅ The text of all pages, with headers and footers
- ⚠️ The layout is not kept, for example each table cell is on a line of its own
- ⚠️ Where a line of a paragraph ends, two words are joined without a space

### Other Formats
- ❌ PCL and area tree: `--pcl` and `--at` write a PDF file, and so does an unknown file extension

### Reading PDF Files (`fop-pdf-renderer`)
- ❌ Encrypted PDF files cannot be read: their text comes out empty, without an error

---

## Performance Characteristics

### Known Performance Bottlenecks

1. **Large Tables** - Time and memory grow with the number of rows; a table with 1000 rows needs more memory than 100 pages of text

2. **Font Loading** - The renderer parses the embedded fonts again for every document

3. **Many blocks in one flow** - The time for parsing grows faster than the number of blocks: 8 ms for 1,000 blocks, 370 ms for 10,000

4. **Complex Property Inheritance** - Deep nesting can impact performance
   - Current: O(depth) worst case; a value that was looked up is cached

### Memory Usage

For plain text about 0.4 MB per page: 4 MB for a document of one page, 35 MB for 75 pages, 291 MB for 741 pages. See [Performance](../README.md#performance).

**Streaming:** The library has `StreamingLayoutEngine` and `StreamingPdfRenderer`. They ignore page masters, headers, footers and embedded fonts, and the finished PDF is still built in memory. The command line does not use them.

---

## Differences from Java FOP

### Architectural Differences

1. **Memory Model** - The FO tree and the area tree are arenas: nodes are stored in a list and refer to each other by index.

2. **Extension Mechanisms** - There is no plug-in mechanism. `fox:` elements and properties are ignored.

3. **Configuration** - No configuration file is read.

### Behavioral Differences

1. **Error Handling**
   - An unknown `fo:` element and some invalid values, such as `text-align="middle"`, end the conversion with an error.
   - An empty file, or one that is not XML, gives a PDF without pages and no error.
   - Unknown property names, other invalid values and wrong nesting are accepted without a message. For an unknown page master an A4 page is used.

2. **Default Fonts**
   - Java FOP: The 14 standard PDF fonts, others through its configuration
   - Rust FOP: Helvetica only, others through the Rust API; see [Fonts](#fonts)

3. **Numeric Precision**
   - Lengths are 32-bit integers in thousandths of a point.

4. **Image Handling**
   - Java FOP: Also GIF, SVG and others
   - Rust FOP: PNG and JPEG only

---

## Platform-Specific Notes

### Linux, Windows, macOS
- The library uses the same code on all three. Only the directories that are searched for installed fonts differ (`FontConfig::with_system_fonts()`).

### WebAssembly (WASM)
- ✅ `crates/fop-wasm`, on npm as `@cooljapan/fop`, converts XSL-FO to PDF, SVG and text
- ⚠️ There is no file access: images must be `data:` URIs
- ❌ Fonts cannot be embedded, so only Western European text can be printed in PDF

---

## Known Issues

### Edge Cases

1. **Empty Elements**
   - An empty `fo:block` is one line high; in XSL-FO it takes no space
   - Workaround: `line-height="0"` on the empty block

2. **Table Auto-layout**
   - Automatic column widths can differ from those of Java FOP
   - Workaround: Use fixed column widths for precise control

3. **Unicode Edge Cases**
   - Combining characters are not placed on their base letter in every font
   - Workaround: Use precomposed characters where available

### PDF Viewers

There are no automated tests with PDF viewers. The PDF files for this document were opened in poppler and in macOS PDFKit.

---

## Migration from Java FOP

### Breaking Changes

If migrating from Java FOP, be aware:

1. **Stylesheets**
   - Names with a dot (`keep-together.within-page`, `space-before.optimum`) are ignored, see [Names and Values](#names-and-values)
   - `column-count` belongs on `fo:flow`, see [Columns](#columns)
   - Entities work if the document itself declares them, as text without markup. A DTD in another file is not read; a reference to an entity from there, such as `&nbsp;`, is an error
   - Documents must be in UTF-8

2. **Font Configuration**
   - Font files are registered with the Rust API, not in an XML configuration
   - `font-family` works only with a name without spaces and without a list of alternatives, such as `NotoSansJP`

3. **Extension Properties**
   - `fox:border-radius` is written `x-border-radius`, without a prefix
   - All other `fox:` extensions are ignored

4. **CLI Arguments**
   - `fop input.fo output.pdf`, or long options with two dashes: `fop --fo input.fo --pdf output.pdf`. The options of Java FOP with one dash (`-fo`, `-pdf`, `-xml`, `-xsl`) are refused
   - `--xml` and `--xsl` need the program `xsltproc`
   - See `fop --help` for syntax. It marks the options that are accepted but have no effect yet, such as `--font-dir`, `--title`, `--compress` and `--config`

### Compatibility Tips

1. **Test First** - Run your documents through both implementations
2. **Compare Output** - Use PDF diff tools to verify rendering
3. **Start Simple** - Test basic features before complex documents

---

## Reporting Issues

If you encounter issues not listed here:

1. **Check the document** - `fop --validate-only input.fo` finds unknown elements and some invalid values, but not wrong nesting or misspelled property names
2. **Minimal Reproduction** - Create smallest possible failing example
3. **Report at:** https://github.com/cool-japan/fop/issues
4. **Include:**
   - FOP version (`fop --version`)
   - Sample XSL-FO input
   - Expected vs actual output
   - Platform (OS, architecture)

---

## Roadmap

Open items, in no particular order and without a date:

- [ ] Inline elements inside a line
- [ ] Color, bold, italic and justified text in PDF
- [ ] Text in PNG and JPEG output
- [ ] Fonts for the command line and the bindings
- [ ] Property names with a dot (`.within-page`, `.optimum`)
- [ ] Reflow of the last page when its page master has a different `fo:region-body`
- [ ] Right-to-left and vertical writing, shaping of complex scripts
- [ ] Hyphenation, ligatures, kerning
- [ ] Tagged PDF (PDF/UA)

---

## Summary

**Works:**
- Text in blocks, lists, tables with fixed column widths
- Page breaks, headers and footers, bookmarks and links
- PNG and JPEG images
- Encryption

**Limited:**
- Floats and footnotes
- Page master sequences and multi-column flows
- Text that is not Western European (needs an embedded font through the Rust API)

**Not supported:**
- Styled text in PDF, text in PNG and JPEG
- Right-to-left and vertical writing
- Valid PDF/A, PDF/UA, PDF/X, PDF forms
- Type 1 fonts

---

**Last Updated:** 2026-12-30
**Version:** 0.1.4, in development
