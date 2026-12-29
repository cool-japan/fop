# Limitations

This page describes version 0.2.0, **which is in development**, and is based on
tests and on conversions with the `fop` command. Versions 0.1.0 to 0.1.2 have
the same limits and more: they were described as complete and ready for
production, which was wrong.

XSL-FO input that is not supported gives a warning in many cases, but not in all:
content can be missing without any message. Look at the output before you use it.

## Results of the acceptance corpus

The [corpus](../tests/corpus/README.md) consists of whole documents with facts
that must be true of the PDF file, derived by hand from the XSL-FO 1.1
Recommendation. The table counts them, including four checks that are made for
every document: a readable PDF file, no missing words, no words over each other,
and no words outside the page.

The table is generated from the expectation files with

```bash
FOP_UPDATE_DOCS=1 cargo test --test documentation
```

and `cargo test --test corpus` proves it: a check that is counted as failed must
fail, and all others must pass. `cargo test --test corpus known_failures --
--nocapture` prints the open findings behind the failed checks.

<!-- corpus results: generated, do not edit -->
| Document | Content | Passed | Checks |
|---|---|--:|--:|
| [block/baseline](../tests/corpus/block/baseline.fo) | Position of the baseline in a line area (XSL-FO 1.1, 4.5 and 7.16.4) | 7 | 7 |
| [block/borders-at-breaks](../tests/corpus/block/borders-at-breaks.fo) | Borders and padding of a block at a page break (XSL-FO 1.1, 4.3.1, 7.8.5 and 7.8.31: the initial conditionality is discard) | 25 | 25 |
| [block/empty](../tests/corpus/block/empty.fo) | Blocks without content (XSL-FO 1.1, 4.2.5, rule 3d, and 4.3.1) | 14 | 14 |
| [block/keeps](../tests/corpus/block/keeps.fo) | Keep conditions with strengths and components (XSL-FO 1.1, 4.8 and 7.20.3 to 7.20.5) | 16 | 16 |
| [block/margins](../tests/corpus/block/margins.fo) | Corresponding properties (XSL-FO 1.1, 5.3.2) | 7 | 7 |
| [block/nested-spaces](../tests/corpus/block/nested-spaces.fo) | Spaces of nested blocks (XSL-FO 1.1, 4.2.5 and 4.3.1) | 16 | 16 |
| [block/padding-and-border](../tests/corpus/block/padding-and-border.fo) | Block areas with border and padding (XSL-FO 1.1, 4.2.3 and 7.8) | 11 | 11 |
| [block/space-after](../tests/corpus/block/space-after.fo) | space-after and the resolution of adjacent spaces (XSL-FO 1.1, 4.3.1) | 7 | 7 |
| [block/space-conditionality](../tests/corpus/block/space-conditionality.fo) | Conditional space (XSL-FO 1.1, 4.3.1 and 7.11.5: the initial conditionality is discard) | 9 | 9 |
| [block/svg-figures](../tests/corpus/block/svg-figures.fo) | SVG images in the document and in a data: URI are painted as shapes | 12 | 12 |
| [block/widows-orphans](../tests/corpus/block/widows-orphans.fo) | orphans and widows, which are 2 by default (XSL-FO 1.1, 7.20.6 and 7.20.7) | 16 | 16 |
| [column/breaks-and-tables](../tests/corpus/column/breaks-and-tables.fo) | Breaks and keeps in columns, and a table that goes on from a column to a page with one column (XSL-FO 1.1, 7.20.1 to 7.20.3) | 15 | 15 |
| [column/notes-and-floats](../tests/corpus/column/notes-and-floats.fo) | Before-floats are above all columns of a page and footnotes below them (XSL-FO 1.1, 6.4.14 and 6.12.3) | 15 | 15 |
| [column/sections](../tests/corpus/column/sections.fo) | Sections of equal span: columns of equal height before a heading over both of them (XSL-FO 1.1, 6.4.14 and 7.21.4) | 16 | 16 |
| [container/in-rows](../tests/corpus/container/in-rows.fo) | Containers in the cells of a table, also in a header that is repeated and in a row that is broken | 22 | 22 |
| [container/side-floats](../tests/corpus/container/side-floats.fo) | Text beside floats to the line where they end, with page breaks in between (block-18, inline-v10) | 18 | 18 |
| [container/turned](../tests/corpus/container/turned.fo) | Block-containers with heights, turns, clipping and positions in each other (block-16) | 15 | 15 |
| [container/window-letter](../tests/corpus/container/window-letter.fo) | The address window of an envelope by absolute and fixed position (block-16) | 13 | 13 |
| [dita/topic](../tests/corpus/dita/topic.fo) | a topic as the DITA-OT PDF plug-in writes it | 13 | 13 |
| [docbook/article](../tests/corpus/docbook/article.fo) | an article as the DocBook XSL 1.x stylesheets write it | 21 | 21 |
| [docbook/book](../tests/corpus/docbook/book.fo) | a book with contents, running heads and page number formats | 20 | 20 |
| [inherit/every-level](../tests/corpus/inherit/every-level.fo) | Inheritance through page-sequence, flow, block and inline (XSL-FO 1.1, 5.1.4) | 16 | 16 |
| [inherit/root-properties](../tests/corpus/inherit/root-properties.fo) | Inheritance from fo:root (XSL-FO 1.1, 5.1.4) | 8 | 8 |
| [inline/alignment](../tests/corpus/inline/alignment.fo) | text-align and text-align-last (XSL-FO 1.1, 7.16.9 and 7.16.10) | 9 | 9 |
| [inline/baseline-shift](../tests/corpus/inline/baseline-shift.fo) | Baselines of inlines and the height of their lines (XSL-FO 1.1, 7.14.2, 7.14.3 and 7.16.5) | 17 | 17 |
| [inline/japanese-latin](../tests/corpus/inline/japanese-latin.fo) | Lines of Japanese and Latin text, justified (XSL-FO 1.1, 7.16.9 and 7.16.4) | 12 | 12 |
| [inline/leaders](../tests/corpus/inline/leaders.fo) | Leaders: patterns, lengths and alignment (XSL-FO 1.1, 6.6.9 and 7.22) | 18 | 18 |
| [inline/line-breaking](../tests/corpus/inline/line-breaking.fo) | Line breaking measures the text with the font that is painted | 11 | 11 |
| [inline/link-across-lines](../tests/corpus/inline/link-across-lines.fo) | A link over a line break (XSL-FO 1.1, 6.9.2): every line has a part of it, with its border (4.3.1) | 17 | 17 |
| [inline/long-words](../tests/corpus/inline/long-words.fo) | Words that are wider than their line are broken instead of sticking out | 13 | 13 |
| [inline/mixed-sizes](../tests/corpus/inline/mixed-sizes.fo) | Height and baseline of lines with type of several sizes (XSL-FO 1.1, 4.5 and 7.16.6) | 17 | 17 |
| [inline/mixed-styles](../tests/corpus/inline/mixed-styles.fo) | Inline formatting inside one line | 12 | 12 |
| [invoice/sixty-rows](../tests/corpus/invoice/sixty-rows.fo) | an invoice of four pages | 27 | 27 |
| [labels/three-by-eight](../tests/corpus/labels/three-by-eight.fo) | thirty address labels on two sheets | 16 | 16 |
| [letter/business-letter](../tests/corpus/letter/business-letter.fo) | a letter as mail-merge systems produce it | 21 | 21 |
| [link/bookmarks](../tests/corpus/link/bookmarks.fo) | fo:bookmark-tree (XSL-FO 1.1, 6.11) | 5 | 5 |
| [link/link-targets](../tests/corpus/link/link-targets.fo) | fo:basic-link (XSL-FO 1.1, 6.9.2) with the uri-specification forms of 5.11 | 9 | 9 |
| [list/alternating-pages](../tests/corpus/list/alternating-pages.fo) | An item goes on over pages of different widths, with both of its sides (XSL-FO 1.1, 6.4.10 and 6.8.3) | 15 | 15 |
| [list/labels-and-bodies](../tests/corpus/list/labels-and-bodies.fo) | Labels and bodies of list items stand side by side (XSL-FO 1.1, 6.8, 7.14.6 and 7.30.11 to 7.30.14) | 22 | 22 |
| [list/page-breaks](../tests/corpus/list/page-breaks.fo) | List items are broken across pages, on both sides at the same time (XSL-FO 1.1, 4.8, 6.8.3 and 7.20) | 20 | 20 |
| [notes/before-floats](../tests/corpus/notes/before-floats.fo) | Before-floats stand above the text of their page, or of the next one if there is no room (block-18) | 13 | 13 |
| [notes/footnotes](../tests/corpus/notes/footnotes.fo) | Footnotes stand at the end of the page of their citation, below the separator, and go on on the next page (page-13) | 16 | 16 |
| [page/body-sizes](../tests/corpus/page/body-sizes.fo) | A paragraph on pages with bodies of different sizes (XSL-FO 1.1, 6.4.7 to 6.4.12 and 7.20.7) | 23 | 23 |
| [page/citation-last](../tests/corpus/page/citation-last.fo) | fo:page-number-citation-last and citations across page sequences (XSL-FO 1.1, 6.6.11 and 6.6.12) | 10 | 10 |
| [page/inside-outside](../tests/corpus/page/inside-outside.fo) | text-align inside and outside (XSL-FO 1.1, 7.16.9): the binding edge is the left one on odd pages of an lr-tb document | 8 | 8 |
| [page/markers](../tests/corpus/page/markers.fo) | fo:marker and fo:retrieve-marker (XSL-FO 1.1, 6.13.5 and 6.13.6) | 12 | 12 |
| [page/master-references](../tests/corpus/page/master-references.fo) | fo:single-page-master-reference and fo:repeatable-page-master-reference (XSL-FO 1.1, 6.4.9 and 6.4.10) | 11 | 11 |
| [page/number-formats](../tests/corpus/page/number-formats.fo) | Page numbers and the number of pages (XSL-FO 1.1, 7.26, 7.27.6, 7.27.7 and 6.6.13) | 26 | 26 |
| [page/page-x-of-y](../tests/corpus/page/page-x-of-y.fo) | fo:page-number and fo:page-number-citation inside a sentence (XSL-FO 1.1, 6.6.10 and 6.6.11) | 8 | 8 |
| [page/precedence](../tests/corpus/page/precedence.fo) | Corners, backgrounds and display-align of regions (XSL-FO 1.1, 6.4.5, 6.4.14 to 6.4.18, 7.14.4 and 7.27.16) | 16 | 16 |
| [page/region-geometry](../tests/corpus/page/region-geometry.fo) | Region placement (XSL-FO 1.1, 6.4.14 to 6.4.18) | 8 | 8 |
| [page/title](../tests/corpus/page/title.fo) | fo:title in a page-sequence (XSL-FO 1.1, 6.4.21) | 5 | 5 |
| [report/statistics](../tests/corpus/report/statistics.fo) | columns with spanning blocks, a figure and a rotated page | 17 | 17 |
| [robust/deep-nesting](../tests/corpus/robust/deep-nesting.fo) | Deep nesting must not exhaust the stack | 5 | 5 |
| [robust/huge-length](../tests/corpus/robust/huge-length.fo) | A length that cannot be represented must not overflow | 5 | 5 |
| [robust/invalid-values](../tests/corpus/robust/invalid-values.fo) | A property with an invalid value is treated as if it had not been given; the formatter should warn and continue | 8 | 8 |
| [robust/non-ascii-colour](../tests/corpus/robust/non-ascii-colour.fo) | A colour value with multi-byte characters is invalid, not a reason to crash | 6 | 6 |
| [style/colour-notations](../tests/corpus/style/colour-notations.fo) | Text colour in all common notations (XSL-FO 1.1, 5.9.11 and 5.10.2) | 14 | 14 |
| [style/japanese-without-font](../tests/corpus/style/japanese-without-font.fo) | Japanese text is painted with a fallback font instead of question marks | 6 | 6 |
| [style/letter-spacing](../tests/corpus/style/letter-spacing.fo) | letter-spacing is part of the PDF text state and must be reset (XSL-FO 1.1, 7.17.2) | 6 | 6 |
| [style/standard-fonts](../tests/corpus/style/standard-fonts.fo) | Font selection by family, weight and style (XSL-FO 1.1, 7.9) | 17 | 17 |
| [table/cell-padding](../tests/corpus/table/cell-padding.fo) | Padding of fo:table-cell (XSL-FO 1.1, 6.7.10) | 8 | 8 |
| [table/collapsed-borders](../tests/corpus/table/collapsed-borders.fo) | Collapsed borders, also where a page ends between two rows (XSL-FO 1.1, 7.28.1; CSS 2.1, 17.6.2) | 16 | 16 |
| [table/column-widths](../tests/corpus/table/column-widths.fo) | Column widths and spans (XSL-FO 1.1, 6.7.4 and 5.10.4) | 13 | 13 |
| [table/nested-on-alternating-pages](../tests/corpus/table/nested-on-alternating-pages.fo) | A table in a cell goes on over pages of different widths, with its header (XSL-FO 1.1, 6.4.10, 6.7.6 and 7.28.9) | 10 | 10 |
| [table/page-breaks](../tests/corpus/table/page-breaks.fo) | Table breaking with repeated header (XSL-FO 1.1, 6.7.6 and 7.28.18) | 9 | 9 |
| [table/row-height](../tests/corpus/table/row-height.fo) | Row height follows the content (XSL-FO 1.1, 6.7.9) | 10 | 10 |
| [table/spans](../tests/corpus/table/spans.fo) | Column and row spans, and a row span at a page break (XSL-FO 1.1, 6.7.10, 7.28.12 and 7.28.13) | 14 | 14 |
| [text/cdata-and-comments](../tests/corpus/text/cdata-and-comments.fo) | Text split over several XML events is one run of characters | 6 | 6 |
| [text/character-references](../tests/corpus/text/character-references.fo) | References in text (XML 1.0, 4.4): no character is lost and no line is broken at a reference | 10 | 10 |
| [text/spaces-at-inline-boundaries](../tests/corpus/text/spaces-at-inline-boundaries.fo) | White space at inline boundaries (XSL-FO 1.1, 7.16.8: only space around line ends is removed) | 7 | 7 |
| **Total** | | **936** | **936** |
<!-- end of corpus results -->

The numbers count checks, not features. A document that fails one check may
still be unusable.

## Styles

- Styles are computed as the Recommendation says, with inheritance, expressions
  and compound properties. The layout engine does not use all of them, and does
  not always say so.
- The fonts of the system (`font="caption"`, `system-font()`) are not known (warning).

## Text and inline content

- Each `fo:inline`, `fo:basic-link`, `fo:page-number` and
  `fo:page-number-citation` starts a new line, and so does the text after it.
- The following is lost without a warning: `fo:character`, the content of
  `fo:inline-container`, `fo:bidi-override`, `fo:multi-switch` and
  leaders with `leader-pattern="use-content"`, and
  `fo:page-number-citation-last`. A block inside of an inline is lost with a
  warning.
- Hyphenation and `text-align-last` have no effect, and `text-align` has none on
  inline elements. White space is always collapsed, also with
  `white-space="pre"`.
- `text-transform`, `font-variant="small-caps"` and `visibility` have no effect:
  text that should be hidden is printed.
- A leader takes a line of its own. Rules go over the whole width, whatever
  `leader-length` says.
- Links, bookmarks and page number citations do not find an `id` on `fo:inline`,
  `fo:wrapper`, `fo:table-row` or `fo:table-cell` (warning for links and
  bookmarks).
- Languages and fonts: see [I18N_CAPABILITIES.md](I18N_CAPABILITIES.md).

## Blocks and pages

- Margins above and below, padding and `space-after` have no effect on the
  position of the content. `space-before` is kept at the top of a page, where it should be
  discarded.
- `fo:block-container` is laid out like a block: its position, size and
  rotation are ignored, and its background and border enclose the laid out
  content instead of the specified area.
- `fo:float` is laid out like a block: nothing flows around it. A float inside of
  a block is lost, and so is one with `float="before"` or `float="none"`.
- Page numbers are always 1, 2, 3 and so on: `format`, `initial-page-number` and
  `force-page-count` have no effect.
- The content of a retrieved marker takes a line of its own.
- Headers, footers and side regions with a `region-name` of their own (such as
  `xsl-region-after-odd`) stay empty, without a warning. Only the standard names
  work, except for the body.
- The extents of the other regions are added to the margins of
  `fo:region-body`, so the body is smaller than specified.
- Backgrounds and borders of regions, `display-align` and `overflow` have no
  effect.
- Footnotes appear at the bottom of the page, but the text above does not make
  room for them and may be painted over them.
- A `master-reference` to a page master that does not exist gives an A4 page and
  a warning.

## Tables

- A table does not break across pages. It moves to the next page as a whole,
  which can leave an empty page, and the rows that do not fit there either are
  lost beyond its end. Headers are not repeated.
- `fo:table-and-caption` is lost with its table, without a warning. So are rows
  without `fo:table-row` (`starts-row`, `ends-row`).
- The background of a row is not painted.
- Every row is 30pt high, whatever it contains.
- The blocks of a cell are painted over each other, and cell padding has no
  effect.

## Graphics

- `fo:external-graphic`, `fo:instream-foreign-object` and `background-image` are
  not shown. The `fop` command and the bindings load the pictures of `fo:external-graphic`
  to report those that are missing or not allowed, and warn that the pictures of the
  first two are not in the output.

## Output formats

| Format | Limits |
|---|---|
| PDF | The standard fonts are not embedded, except for PDF/A; all others are, but no WOFF, Type 1 or CFF2 fonts. Partly transparent text is opaque. A character without a font is printed as a box. The starting state, colour and style of bookmarks are ignored. Tagged PDF, PDF/UA, PDF/X, forms and PDF 2.0 are missing |
| PDF/A | `--pdfa` writes PDF/A-1b, or fails with a list of what stands in the way. All text has to be in embedded TrueType fonts. The files were **not checked with an independent validator** such as veraPDF |
| Encryption | Passwords on the command line can be seen by other users of the computer; in a configuration file they are plain text. Encrypted files cannot be checked with `--render-verify` |
| SVG | Fonts are named, not embedded. Without them, a viewer shows other letters, but in the right places; Arabic and Indian words have one place each. Links inside the document are missing |
| PostScript | The standard fonts have to be in the printer. Other fonts are embedded as outlines (type 3), which printers do not hint. A character without a font is printed as a box. Transparent colours are mixed with white, not with what lies beneath. No EPS, duplex or tray options |
| PNG, JPEG | The standard fonts are drawn with similar ones of the system, such as Liberation; without any, the conversion of such a text fails. Characters that only a coloured font of the system has, such as many emoji, are shown, but with the warning `fonts.glyph-missing`; glyphs of the font table `SVG ` have one colour |
| Plain text | Borders are not drawn, and there are no options for the encoding or the pitch |

## Command line, XSLT and bindings

- Options that are not implemented are errors; see
  [USAGE.md](../crates/fop-cli/USAGE.md#not-supported-yet). Among them are
  the accessibility options.
- Of the configuration file (`fop.xconf`), only the settings in
  [USAGE.md](../crates/fop-cli/USAGE.md#configuration-file) have an effect; all others
  are reported. `strict-configuration` and `strict-validation` are off unless the file
  turns them on, and `source-resolution` has no visible effect as long as the layout
  shows no pictures.
- XSLT (`-xml` and `-xsl`) is that of the library `oxixml-xslt`: 1.0
  completely, and the essentials of 2.0 and 3.0, but no streaming, packages,
  `xsl:merge`, `xsl:evaluate` and schemas. `xsl:result-document` with an address writes nothing.
  Parameters are strings. A transformation needs about 3 KB of memory for each element of
  its result, and there is no limit for that, only for its time and its steps. A
  stylesheet can build a tree with ten thousands of levels step by step, or with `parse-xml()`; copying it ends the program, because the library
  calls itself for every level.
- Limits for pages, areas and the size of the output are checked when these are
  complete: they prevent the output file, but not the work. Only PNG and JPEG output
  stops at the page that is too much for the size. The time limit works at
  any moment, except while the document is parsed.
- `--validate-only` calls a document valid if it can be read. Elements that are
  not allowed where they are give a warning only.
- Python and WebAssembly have no options for PNG, JPEG and PostScript output,
  encryption, PDF/A, or the title and other document information.

## Memory and speed

- The whole document, its areas and the whole output file are kept in memory. Of PNG
  and JPEG output, there is only one page at a time.
  There is a streaming engine in `fop-layout`, but it is a prototype with more
  limits (it ignores page masters and headers), the `fop` command does not use
  it, and it does not bound the memory either.
- No comparison with the speed or memory use of Apache FOP exists. The figures
  in earlier versions of the documentation had no basis.

## If you come from Apache FOP

The command line is compatible for the options that are implemented, but the
output is not. Do not replace Apache FOP with this version. Extensions
(`fox:`), the intermediate format, the area tree as XML, and the formats PCL,
AFP, RTF and TIFF are missing. A line is exactly as high as the font size by
default, where Apache FOP takes 1.2 times the size, and a page without a size is
A4. A migration guide will follow when the output can be compared.

## Reporting problems

Please use <https://github.com/cool-japan/fop/issues> and include the output of
`fop --version`, a small XSL-FO document, and what you expected.
