# Limitations

This page describes version 0.2.0 and is based on tests and on conversions with the
`fop` command. Versions 0.1.x have the same limits and more: up to 0.1.2 they were
described as complete and ready for production, which was wrong.

XSL-FO input that is not supported gives a warning, except for a few properties named under
[Styles](#styles), and so does content that does not fit where it should be. Read the
warnings, and look at the output before you use it.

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
| [bilingual/annual-report](../tests/corpus/bilingual/annual-report.fo) | A report in Japanese and English side by side, with a table of figures and a footnote | 28 | 28 |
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
| [catalogue/garden](../tests/corpus/catalogue/garden.fo) | A catalogue with a picture for each product in two columns, and headings over both of them | 22 | 22 |
| [certificate/sailing-course](../tests/corpus/certificate/sailing-course.fo) | A certificate in landscape with frames, centred lines, a seal, and text that runs up at the edge | 23 | 23 |
| [column/breaks-and-tables](../tests/corpus/column/breaks-and-tables.fo) | Breaks and keeps in columns, and a table that goes on from a column to a page with one column (XSL-FO 1.1, 7.20.1 to 7.20.3) | 15 | 15 |
| [column/notes-and-floats](../tests/corpus/column/notes-and-floats.fo) | Before-floats are above all columns of a page and footnotes below them (XSL-FO 1.1, 6.4.14 and 6.12.3) | 15 | 15 |
| [column/sections](../tests/corpus/column/sections.fo) | Sections of equal span: columns of equal height before a heading over both of them (XSL-FO 1.1, 6.4.14 and 7.21.4) | 16 | 16 |
| [container/in-rows](../tests/corpus/container/in-rows.fo) | Containers in the cells of a table, also in a header that is repeated and in a row that is broken | 22 | 22 |
| [container/side-floats](../tests/corpus/container/side-floats.fo) | Text beside floats to the line where they end, with page breaks in between (block-18, inline-v10) | 18 | 18 |
| [container/turned](../tests/corpus/container/turned.fo) | Block-containers with heights, turns, clipping and positions in each other (block-16) | 15 | 15 |
| [container/window-letter](../tests/corpus/container/window-letter.fo) | The address window of an envelope by absolute and fixed position (block-16) | 13 | 13 |
| [contract/service-agreement](../tests/corpus/contract/service-agreement.fo) | A contract with numbered clauses in nested lists, a footnote, and places for signatures | 31 | 31 |
| [dita/task](../tests/corpus/dita/task.fo) | A task as the DITA-OT PDF plug-in writes it: steps with notes, tables and substeps | 12 | 12 |
| [dita/topic](../tests/corpus/dita/topic.fo) | a topic as the DITA-OT PDF plug-in writes it | 13 | 13 |
| [docbook/article](../tests/corpus/docbook/article.fo) | an article as the DocBook XSL 1.x stylesheets write it | 21 | 21 |
| [docbook/book](../tests/corpus/docbook/book.fo) | a book with contents, running heads and page number formats | 20 | 20 |
| [docbook/procedure](../tests/corpus/docbook/procedure.fo) | Nested steps with tables, notes and a listing in them, as DocBook XSL writes them | 13 | 13 |
| [docbook/reference](../tests/corpus/docbook/reference.fo) | Lists and tables in cells and in each other, and numbers of four levels | 14 | 14 |
| [inherit/every-level](../tests/corpus/inherit/every-level.fo) | Inheritance through page-sequence, flow, block and inline (XSL-FO 1.1, 5.1.4) | 16 | 16 |
| [inherit/root-properties](../tests/corpus/inherit/root-properties.fo) | Inheritance from fo:root (XSL-FO 1.1, 5.1.4) | 8 | 8 |
| [inline/alignment](../tests/corpus/inline/alignment.fo) | text-align and text-align-last (XSL-FO 1.1, 7.16.9 and 7.16.10) | 9 | 9 |
| [inline/baseline-shift](../tests/corpus/inline/baseline-shift.fo) | Baselines of inlines and the height of their lines (XSL-FO 1.1, 7.14.2, 7.14.3 and 7.16.5) | 17 | 17 |
| [inline/first-line](../tests/corpus/inline/first-line.fo) | First lines with properties of their own, and the lines after them (XSL-FO 1.1, 6.6.4) | 15 | 15 |
| [inline/japanese-latin](../tests/corpus/inline/japanese-latin.fo) | Lines of Japanese and Latin text, justified (XSL-FO 1.1, 7.16.9 and 7.16.4) | 12 | 12 |
| [inline/leaders](../tests/corpus/inline/leaders.fo) | Leaders: patterns, lengths and alignment (XSL-FO 1.1, 6.6.9 and 7.22) | 18 | 18 |
| [inline/line-breaking](../tests/corpus/inline/line-breaking.fo) | Line breaking measures the text with the font that is painted | 11 | 11 |
| [inline/link-across-lines](../tests/corpus/inline/link-across-lines.fo) | A link over a line break (XSL-FO 1.1, 6.9.2): every line has a part of it, with its border (4.3.1) | 17 | 17 |
| [inline/long-words](../tests/corpus/inline/long-words.fo) | Words that are wider than their line are broken instead of sticking out | 13 | 13 |
| [inline/mixed-sizes](../tests/corpus/inline/mixed-sizes.fo) | Height and baseline of lines with type of several sizes (XSL-FO 1.1, 4.5 and 7.16.6) | 17 | 17 |
| [inline/mixed-styles](../tests/corpus/inline/mixed-styles.fo) | Inline formatting inside one line | 12 | 12 |
| [invoice/carried-forward](../tests/corpus/invoice/carried-forward.fo) | An invoice of three pages with the sum carried forward in the header and in the footer of its table (XSL-FO 1.1, 6.13.7) | 21 | 21 |
| [invoice/sixty-rows](../tests/corpus/invoice/sixty-rows.fo) | an invoice of four pages | 27 | 27 |
| [labels/three-by-eight](../tests/corpus/labels/three-by-eight.fo) | thirty address labels on two sheets | 16 | 16 |
| [letter/business-letter](../tests/corpus/letter/business-letter.fo) | a letter as mail-merge systems produce it | 21 | 21 |
| [link/bookmarks](../tests/corpus/link/bookmarks.fo) | fo:bookmark-tree (XSL-FO 1.1, 6.11) | 5 | 5 |
| [link/link-targets](../tests/corpus/link/link-targets.fo) | fo:basic-link (XSL-FO 1.1, 6.9.2) with the uri-specification forms of 5.11 | 9 | 9 |
| [list/alternating-pages](../tests/corpus/list/alternating-pages.fo) | An item goes on over pages of different widths, with both of its sides (XSL-FO 1.1, 6.4.10 and 6.8.3) | 15 | 15 |
| [list/labels-and-bodies](../tests/corpus/list/labels-and-bodies.fo) | Labels and bodies of list items stand side by side (XSL-FO 1.1, 6.8, 7.14.6 and 7.30.11 to 7.30.14) | 22 | 22 |
| [list/page-breaks](../tests/corpus/list/page-breaks.fo) | List items are broken across pages, on both sides at the same time (XSL-FO 1.1, 4.8, 6.8.3 and 7.20) | 20 | 20 |
| [manual/pump](../tests/corpus/manual/pump.fo) | The manual of a machine in A5: contents, warnings in boxes with a sign, pictures, steps and a table of faults | 42 | 42 |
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
| [statement/bank-account](../tests/corpus/statement/bank-account.fo) | A statement of account over three pages, with boxes in its header and totals at the end | 33 | 33 |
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
| [text/hyphenation-limits](../tests/corpus/text/hyphenation-limits.fo) | hyphenation-ladder-count, hyphenation-push-character-count, hyphenation-character and hyphenate (XSL-FO 1.1, 7.10 and 7.16.1) | 9 | 9 |
| [text/hyphenation](../tests/corpus/text/hyphenation.fo) | Words are divided where the dictionaries of their language divide them, and the hyphen counts for the width of justified lines (XSL-FO 1.1, 7.10 and 7.16.9) | 14 | 14 |
| [text/spaces-at-inline-boundaries](../tests/corpus/text/spaces-at-inline-boundaries.fo) | White space at inline boundaries (XSL-FO 1.1, 7.16.8: only space around line ends is removed) | 7 | 7 |
| **Total** | | **1213** | **1213** |
<!-- end of corpus results -->

The numbers count checks, not features. A document that fails one check may
still be unusable.

## Styles

- Styles are computed as the Recommendation says, with inheritance, expressions
  and compound properties. These have no effect yet, and give a warning if they would have
  one: `font-size-adjust`, `score-spaces`, `text-shadow`, `relative-position`,
  `text-decoration="blink"`, `glyph-orientation-horizontal`, `scaling-method`,
  `allowed-width-scale`, `allowed-height-scale`, `rendering-intent`, `media-usage`,
  `source-document`, `indicate-destination`, `destination-placement-offset`
  and the `target-` properties of links.
- The aural properties, such as `speak` and `volume`, have no effect (warning).
- Properties that only serve something without an effect have no warning of their own, such
  as those for indexes and change bars. `content-type` has
  none either: the type of a picture is seen from its content. The
  [table at the end](#all-objects-and-properties) has every property.
- `fo:color-profile` has no effect (warning): `rgb-icc()` shows the sRGB values in it.
- Colours in CMYK (`cmyk()`, `rgb-icc(…, #CMYK, …)`) are written as RGB in all formats. For PDF
  and PostScript, whose printers could use them, there is a warning (`render.cmyk-as-rgb`). It
  is about the properties of colours, borders and backgrounds, not those in SVG pictures.
- The fonts and colours of the system (`font="caption"`, `system-font()`, `system-color()`) are
  not known (warning).
- `xml:id` has no effect (one warning). XSL-FO defines `id` for the targets of references.
- If a property that XSL-FO requires is missing or empty, there is an error with its place
  (`fo.missing-property`), and the conversion goes on:

  | Object | Without | Then |
  |---|---|---|
  | `fo:page-sequence` | `master-reference` | its pages are A4, because its text would be lost otherwise |
  | `fo:flow` | `flow-name` | it is laid out in the region body, for the same reason |
  | `fo:simple-page-master`, `fo:page-sequence-master` | `master-name` | left out: nothing can refer to it |
  | `fo:single-page-master-reference` and the two like it | `master-reference` | left out, as with a name that does not exist |
  | `fo:static-content` | `flow-name` | left out: no region is known for it |
  | `fo:external-graphic` | `src` | left out, as a picture that is missing |
  | `fo:page-number-citation`, `fo:page-number-citation-last`, `fo:scaling-value-citation` | `ref-id` | left out: there is no number to show |
  | `fo:marker`; `fo:retrieve-marker`, `fo:retrieve-table-marker` | `marker-class-name`; `retrieve-class-name` | left out: they never meet |
  | `fo:character` | `character` | left out |

  A document in which no page is left ends with an error, as before. `--abort-on error` and
  `strict-validation` end the conversion at the first of them. An `fo:basic-link` or
  `fo:bookmark` should have a destination; without one its text is there, with a
  warning (`fo.missing-destination`). For objects that have no effect here, such as
  `fo:color-profile`, `fo:multi-case` and those for indexes, only that is reported.

## Text and inline content

- With `hyphenate="true"`, words are divided in these languages: Albanian, Assamese,
  Belarusian, Bengali, Bulgarian, Croatian, Czech, Danish, English, Estonian, Finnish,
  French, Galician, German (reformed spelling), Gujarati, Hindi, Italian, Kannada, Latin,
  Lithuanian, Malayalam, Marathi, Mongolian, Norwegian, Oriya, Panjabi, Polish, Portuguese,
  Sanskrit, Slovenian, Spanish, Tamil, Telugu and Turkmen. English is always divided as in
  America (reported for other countries).
- The licences of the patterns for these languages do not allow them to be part of the
  program: Afrikaans, Catalan, Dutch, Georgian, Greek, Hungarian, Icelandic, Kurdish,
  Russian, Serbian, Slovak, Swedish, Turkish and Ukrainian. Give a file with them with
  `--hyphenation` or in `fop.xconf`. Without one, text in a language that has no patterns is
  not hyphenated (one warning for each language). The WebAssembly package can be built with
  patterns, but has none by default.
- Patterns do not know every word. The lists of exceptions that belong to the patterns for
  Norwegian, Polish and Portuguese are not used, and that for English is. Divisions that
  change the spelling (`Zuk-ker`) are not made; those in a file of the user are left out
  with a warning.
- The patterns of a language say how many letters stay together at the ends of a word, such as
  3 at the end in English. Smaller values of `hyphenation-push-character-count` and
  `hyphenation-remain-character-count` have no effect.
- Words with digits, addresses and the like are not hyphenated, and a word with a soft hyphen
  (U+00AD) is divided only there. Soft hyphens work without `hyphenate="true"`, too.
- An added hyphen is shown in every script, also in those of India. In a PDF file its text is
  a soft hyphen. Some readers nevertheless copy a hyphen or the end of the line. It is the
  character U+2010, or `-` in fonts that have no U+2010 or a much wider one, as fonts for
  Chinese and Japanese do. A `hyphenation-character` in the document is used as it is.
- `hyphenation-keep` and `hyphenation-ladder-count` give way, with a warning, if there is no
  other way to set the text.
- The number in the label of a list item may reach into the `provisional-label-separation` (warning
  `layout.content-overflow`). If that is not enough, it is broken like other words.
- A word that is wider than its line, and cannot be hyphenated so that it fits, is broken at
  any letter, with a warning. With `keep-together.within-line="always"` it sticks out instead
  (warning `layout.content-overflow`), unless the keep also counts for columns and pages, as that
  of the shorthand `keep-together="always"` does, which is meant for these.
- A tab is a space like any other, also in text whose white space is preserved: XSL-FO has no tab
  stops. Listings need spaces for their indentation.
- The lines of `text-decoration` follow the baseline and the size of each piece of text, so
  that there is a step where the text is raised or smaller.
- `fo:scaling-value-citation`, `fo:title` and the elements for indexes and change bars have
  no effect (warning).
- `fo:initial-property-set` has no effect if its block begins with another block (warning).
  Where the first line ends is chosen as if all lines of the block had its properties.
- A string for `text-align` counts as an invalid value (warning).
- Thai, Lao, Khmer and Burmese text is divided into words by statistical models, which are
  wrong now and then. The WebAssembly package does not have them, unless it is built with the
  feature `segment-icu`: there such text is broken at any letter, with a warning.
- Languages and fonts: see [I18N_CAPABILITIES.md](I18N_CAPABILITIES.md).

## Blocks and pages

- A page sequence has one `fo:flow`, and a page one `fo:region-body`. Further ones, and
  flow maps, are left out with a warning.
- A `writing-mode` whose direction changes from line to line (`lr-alternating-rl-tb`,
  `lr-inverting-rl-tb` and those with `bt`) is set as `lr` in all lines (warning).
- With a vertical writing mode, lines stay horizontal (warning), but the properties that depend
  on the writing mode are taken as in vertical text: the `width` of such a container is its
  `block-progression-dimension`, which here is its height. `reference-orientation` works.
- `overflow="repeat"` of a container, and `clip` of a region with a rectangle, have no
  effect (warning).
- The columns before a block with `span="all"` are balanced, and those at the end of a flow
  are not: the first ones are filled. The Recommendation asks for neither.
- A flow is on every page of its sequence. If the `fo:region-body` of a page has another name
  than the `flow-name`, it is nevertheless laid out there, with a warning. The page is not left empty;
  static content with the name of such a region is shown on pages without a part of the flow.
- A page whose region body has no width or height ends the conversion with an error. One that
  reaches beyond the paper gives a warning (`layout.content-overflow`).
- `page-width="indefinite"` has no effect if the height is not `indefinite` too (warning).
- On a page with very many columns, or with columns that are very narrow, not every way to
  divide the text is tried (warning `layout.many-columns`, once for each such page).
- `span="all"` counts for the children of `fo:flow` only (warning).

## Tables

- The `height` of `fo:table` is the least one, as in CSS 2.1 (17.5.3): if the rows need less,
  the last one that is not in the header or footer grows, but not beyond a page. A table with a
  height but without rows, or with a row that is higher than a page, has no height (warnings).
  A maximum (`max-height`, `block-progression-dimension.maximum`) cannot make rows lower; a table
  that is higher has a warning.
- **Deviation in lists**: a percentage as the width of a table refers to the closest area around
  it that a block-level object has made (7.15.7). An `fo:list-item-body` and an
  `fo:list-item-label` make no area (6.8.4), so by the letter a table with `width="100%"` in
  one would be as wide as the whole list item and stick out. Stylesheets for DocBook and DITA mean
  the room of the body or label, between its indents, and so does this program. It is the same
  for everything directly in the body or label whose percentages refer to that area:
  `fo:block-container`, tables and lists in it, and `space-start`, `space-end` and paddings.
  Pictures and leaders are in a block, which makes an area, and follow the same room.
  - A table that has a `start-indent` or `margin-left` of its own keeps its width and is moved, in a
    list as elsewhere, so that `width="100%"` sticks out by the margin (warning `layout.table-too-wide`).
  - Percentages of `start-indent`, `end-indent` and margins are those of the reference area, such as
    the column, the cell or the `fo:block-container`, everywhere (7.11.7).
  - Percentages of `provisional-distance-between-starts` and `provisional-label-separation` are those of the
    reference area too. That is a deviation in lists that are in an indented block or another list: by
    7.30.11 and 7.30.12 they refer to the closest block-area around.
- In a table with a width, columns with `proportional-column-width()` or without a width get
  nothing if the others fill the table. To be seen at all, they are as wide as the others on average,
  and all columns are narrower (warning `layout.table-too-wide`).
- Where a cell has a page or column break in it, the row ends there: what the other cells have
  below that place goes on on the next page, too, even if there was room for it.
- A `writing-mode` of a table that is not that around it has no effect (warning).
- Rows and columns with `visibility="collapse"` are left out. What the cells of such a row, or
  the cells that are only in such a column, contain does not count for widths and heights, and
  cells that span it are not clipped. A column without a fixed width leaves its share to the
  others.
- A second `fo:table-header` or `fo:table-footer` is an error in the document (warning). It is
  set as a part of the body where it stands, and is one in tagged PDF.
- A caption beside its table (`caption-side="start"` or `"end"` and the like) is put before or
  after it (warning).
- A header or footer with an `fo:retrieve-table-marker` has the same height on all pages where
  its table goes on: that for the marker with the most rows or the most text. On a page where
  it needs less, its last row is higher. One that needs more reaches over the rows beside it
  (warning `layout.content-overflow`).
- Footnotes and before-floats that a header or footer retrieves in this way stand where they
  are retrieved (warning `layout.misplaced-note`). A header or footer that is as high as a page
  is not repeated and retrieves nothing (warning `layout.header-not-repeated`).

## Graphics

- Pictures are PNG, JPEG, BMP, GIF, TIFF and SVG; in WebAssembly, GIF and TIFF only if the
  package is built with the features of these names, as it is on npm. What an output format cannot show of an
  SVG picture is reported. Text on a path, vertical text and text with a `textLength` in it is
  shown in one font (warning if letters are missing in it). WebP, WMF, EMF, EPS and PDF are not supported. A picture that cannot be
  shown is reported as an error and left out; the rest of the document is converted. It has no
  room then, unless the document gives it a size.
- Mistakes in an SVG picture, such as a path that ends too early or a reference to something that
  is not there, are reported (warning `render.svg-simplified`, at most 20 for each picture), and
  the parts are left out. Those in style sheets of the picture are found only in part: a
  reference that goes round in a circle there is not reported. Rules in `@media` are left out
  (the same warning), also those for print.
- Nothing is loaded from the network.
- A gradient as `background-image`, an extension, is not painted, and
  `background-attachment="fixed"` counts as `scroll` (warnings).
- Rounded corners (`fox:border-radius`, `fox:border-before-start-radius` and so on, with one
  or two lengths, as in Apache FOP) need borders that are solid or double. Each corner is
  judged by itself: the two borders that meet there have to be alike in style and colour, or
  one or both are missing; it is square otherwise (warning). The content is not cut off by
  round corners; backgrounds are, with their pictures.
- The filters of an SVG picture have an allowance of work, about two seconds of a usual
  computer. Beyond it they are calculated with fewer pixels, and those that are still too much
  are left out (warnings): what they apply to is painted without them.

## Output formats

| Format | Limits |
|---|---|
| PDF | The standard fonts are not embedded; all others are, but no Type 1 or CFF2 fonts, and WOFF only in WebAssembly. A character without a font is printed as a box (warning `fonts.glyph-missing`), and so is one that fonts have only as a picture or in layers of colours, as most emoji. `show-destination="new"` opens a new window only for PDF files on the same computer (warning otherwise). Of `pdf:catalog`, only the entries in [USAGE.md](../crates/fop-cli/USAGE.md#what-a-document-can-say-about-its-pdf-file) have an effect. Links can lead to embedded files, bookmarks cannot (warning). A page of more than 14400pt gets a warning (`render.page-too-large`), because usual viewers do not show it. PDF/X, forms and PDF 2.0 are missing |
| Tagged PDF, PDF/UA | `-a` writes the structure of the document, and `--pdf-ua` writes PDF/UA-1 or fails with a list of what stands in the way. The structure was compared with the documents by the validator of this program for the whole acceptance corpus and for random documents, and looked at with `pdfinfo` of poppler for some of them. **No independent validator** such as veraPDF or PAC was run, and no screen reader was tried. An SVG picture in the document is described by its `<title>` or `<desc>`, one in a file of its own only by `fox:alt-text`. What only people can judge is not checked: whether a text describes its picture, whether headings are marked with `role` (an `fo:block` is a paragraph otherwise), whether tables are used for tables, and contrast. PDF/UA leaves out links in headers and footers (warning). A `role` with a URI has no effect (warning). `keep-empty-tags` of the configuration file has none either: of the objects without content only cells of tables get a tag. An `xml:lang` that is not a language tag is left out (warning `render.language-ignored`). With `-a` alone, roles that do not fit into each other are written as they are; `--validate --strict` finds them, and `--pdf-ua` refuses them. The tree is in memory until the end of the file, unlike the pages |
| PDF/A | `--pdfa` writes PDF/A-1a, 1b, 2a, 2b, 2u, 3a, 3b and 3u, or fails with a list of what stands in the way. The files are written to the rules of ISO 19005-1, -2 and -3, and checked by the validator of this program only, **not with an independent validator** such as veraPDF. All text has to be in embedded fonts. The place of the standard ones take those of the system with the same names, as macOS has them, or else fonts with the same widths, such as Liberation, or else Arial, Times New Roman and Courier New on Windows and macOS, in which `¯`, `±`, `µ`, `·` and `÷` have other widths. Level A has the structure of tagged PDF, with the limits above; in PDF/A-1a, the groups of rows of a table have no elements, because PDF 1.4 has none. Colours in CMYK are refused, because the output intent is sRGB. PDF/A-1 refuses transparency; that of pictures can be mixed with white. It also refuses pictures with 16 bits per component and leaves out ICC profiles of version 4 (warning). In a packet of XMP metadata, unknown properties without an extension schema and values of the wrong type are refused; the properties for TIFF and EXIF are not checked. PDF/A-2 refuses embedded files, even those that are PDF/A |
| Encryption | Passwords on the command line can be seen by other users of the computer; in a configuration file they are plain text. Encrypted files cannot be checked with `--render-verify` |
| SVG | Fonts are named, not embedded. Without them, a viewer shows other letters, but in the right places; Arabic and Indian words have one place each. Links to other pages are left out (warning). There is no `<title>` for the document |
| PostScript | The standard fonts have to be in the printer. Other fonts are embedded as outlines (type 3), which printers do not hint. A character without a font is printed as a box, as in PDF. Transparent colours are mixed with white, not with what lies beneath. No EPS, duplex or tray options, and no title or date in the comments of the file |
| PNG, JPEG | The standard fonts are drawn with similar ones, such as Liberation, or else Arial, Times New Roman and Courier New on Windows and macOS, of the files given or of the system. Without any, or if there is none in the files given and `--no-system-fonts` forbids those of the system, the conversion of such a text fails; symbols such as ● come from the fonts Symbol and Zapf Dingbats of the system, as macOS has them, or else from any font that has them. Characters that only a coloured font of the system has, such as many emoji, are shown, but with the warning `fonts.glyph-missing`; glyphs of the font table `SVG ` have one colour |
| Plain text | Borders are not drawn, and there are no options for the encoding or the pitch |

## Command line, XSLT and bindings

- Options that are not implemented are errors; see
  [USAGE.md](../crates/fop-cli/USAGE.md#not-supported-yet).
- Of the configuration file (`fop.xconf`), only the settings in
  [USAGE.md](../crates/fop-cli/USAGE.md#configuration-file) have an effect; all others
  are reported. `strict-configuration` and `strict-validation` are off unless the file
  turns them on.
- `--render-verify` shows the colours of pictures with a colour profile as if they had none, and
  reports it as a part that is not checked, so that it fails for them with `--strict`. The same
  holds with `--no-system-fonts` for text in a standard font, also for symbols such as ● in it: it
  is not in the file, and `--font-file` gives it to PNG and JPEG but not to this check. The other
  gaps of its reader, which matter for files of other programs, are in the
  [README of fop-pdf-renderer](../crates/fop-pdf-renderer/README.md#what-is-supported).
- XSLT (`-xml` and `-xsl`) is that of the library `oxixml-xslt`: 1.0
  completely, and the essentials of 2.0 and 3.0, but no streaming, packages,
  `xsl:merge`, `xsl:evaluate` and schemas. `xsl:result-document` with an address writes nothing.
  Parameters are given as text. The result and the variables of a stylesheet are limited by
  the number of nodes, and its strings, sequences and parsed texts by `stylesheet-memory`
  (`--limit`). That limit is an estimate: the process can need about four times as much for a
  moment. It does not count the files that a stylesheet loads, except for a file that it loads
  again under another name; XML takes many times its size in memory. Run stylesheets of
  strangers in a process with a limit of its own.
- XInclude is not supported: `xi:include` in the document of `-xml` has no effect (warning
  `xslt.xinclude-not-read`). External entities of that document are refused without `--allow`
  or a catalog, and a document type definition is then left out (warning
  `xslt.dtd-not-read`), with its entities and default values. The same holds for a text that
  the stylesheet gives to `parse-xml()`, or to `transform()` as `stylesheet-text`.
- What a stylesheet loads with `document()`, `doc()` or `unparsed-text()` is subject to `--allow`
  only, also if the address comes from the data; see
  [FOP as a service](README.md#documents-of-strangers).
- The time limit and Ctrl-C work at any moment, except while the document is parsed and while
  one filter of an SVG picture is calculated. A filter does not begin if the time that is left
  is not enough for it. While `--validate` checks the PDF, Ctrl-C works, but the time limit only
  after it.
- A run that is ended by force (SIGKILL, or a loss of power) leaves its temporary files; see
  [USAGE.md](../crates/fop-cli/USAGE.md#output-files-and-failures).
- `--validate-only` and the functions `check` read a document and look up what it refers to: page
  masters, regions, and the ids of citations, links and bookmarks. What is wrong has the same names
  as in a conversion, and does not make the exit code other than 0 without `--strict` or
  `strict-validation`. What only layout or the output can find is not found: pictures and fonts
  that are missing, objects on no page, text that does not fit. With `strict-validation`, a
  conversion can therefore refuse a document that passes the check: a reference to an object on no page
  is of the same kind (`layout.unresolved-reference`) as one to an id that does not exist.
  The other way round, page number citations in parts that are not laid out (an `fo:marker` that is never retrieved, an
  `fo:multi-case` that is hidden, static content without a region) are reported by the check only.
- Of more than 1000 problems that are found while a document is read, only the first of each further
  kind is reported. The event `fo.problems-omitted` says how many more there are.
- A link to an object that is in the document but on no page (such as static content that is not
  shown) is left out of a PDF file, with the warning of the reference. A reference that leads
  nowhere is reported once for each id.
- In WebAssembly, everything that a document, a stylesheet or the configuration names has to
  be handed over by name; there are no XML catalogs. The standard fonts are not in the
  module, so PDF/A, PDF/UA, PNG and JPEG need an added font. A conversion occupies its
  thread, and only `setTimeout` or a function for events that returns `false` ends it.
- A program for WebAssembly that is built with the target feature `simd128` does not compile with
  Rust 1.95 at the optimization level 3: the compiler ends in `oxiarc-jpeg` with "Cannot select".
  Rust 1.100 has no problem there. With 1.95, write `opt-level = "s"` under
  `[profile.release.package.oxiarc-jpeg]` in the `Cargo.toml` of the program. The npm package is
  built without this feature.
- After a defect of the program (error `internal`), the WebAssembly module works on, but the
  memory of that call is lost until the module is loaded again. If the stack of the engine is
  used up, which happens to a caller that has nearly used it up itself, the module refuses
  all later work.
- No interface can select single pages of a document.
- In Python, a conversion runs in a thread of its own, and Ctrl+C and a `CancelToken` end it
  within a moment, except while a document is parsed. `cancel` and the time limit cannot
  interrupt a function of the program, such as `resolver`.

## Memory and speed

- The document is kept in memory, but its pages are written and forgotten one by one. A PDF
  file of 2000 pages full of text, from 14 MB of XSL-FO, needed 56 MB.
- One paragraph is in the memory as a whole while its lines are broken, with about 170 times the
  size of its text: a paragraph of 7.5 MB needed 1.3 GB. The same text in many paragraphs needed
  33 MB. `--strict-limits` has no limit for one paragraph other than the size of the document.
- A page that cites the number of a later page, as in "page 3 of 12", waits for it. A PDF
  file has room for the number, so that the page itself is written at once. All other
  formats keep the page until then: with such a footer on every page, the memory grows
  with the number of pages. 1000 pages of 6000 letters as PostScript or SVG needed 239 MB,
  which is about 220 KB for each page.
- `convert` and `convert_pages` in Python and the functions in WebAssembly return the whole
  output, unlike `write` in Python, and SVG for standard output
  is made as a whole too. The memory of WebAssembly never shrinks, and ends at 4 GB.
- No comparison of this version with the speed or memory use of Apache FOP exists.
  The one in the README of 0.1.3 was measured with that version, and the figures
  before it had no basis.

## If you come from Apache FOP

The command line is compatible for the options that are implemented, but the
output is not. Do not replace Apache FOP with this version. Most extensions
(`fox:`; those that work are the rounded corners, `fox:destination`, `fox:alt-text`,
`fox:abbreviation` and `fox:header`), the intermediate format, the area tree as XML, and the
formats PCL, AFP, RTF and TIFF are missing. The guide
[Moving from Apache FOP](README.md#moving-from-apache-fop) goes through options, configuration,
interfaces, extensions and differences of the output. The output was not compared with that of
Apache FOP.

## All objects and properties

What every formatting object and property of XSL-FO 1.1 does in this version. A test sets
each property on the objects that it applies to and compares the PDF files, so "yes" says
that the property changes the output, not that it does all that the Recommendation asks for;
the sections above say what is missing. "Warning" means that the program says so when it reads
a document. The tables are generated with

```bash
FOP_UPDATE_DOCS=1 cargo test --test properties
```

and that test fails if one of them is wrong, or if something has no effect without a warning
or a reason here.

<!-- objects and properties: generated, do not edit -->
| Object | Effect |
|---|---|
| `fo:basic-link` | yes |
| `fo:bidi-override` | yes |
| `fo:block` | yes |
| `fo:block-container` | yes |
| `fo:bookmark` | yes |
| `fo:bookmark-title` | yes |
| `fo:bookmark-tree` | yes |
| `fo:change-bar-begin` | none (warning) |
| `fo:change-bar-end` | none, like `fo:change-bar-begin` |
| `fo:character` | yes |
| `fo:color-profile` | none (warning) |
| `fo:conditional-page-master-reference` | yes |
| `fo:declarations` | yes |
| `fo:external-graphic` | yes |
| `fo:float` | yes |
| `fo:flow` | yes |
| `fo:flow-assignment` | none (warning) |
| `fo:flow-map` | none (warning) |
| `fo:flow-name-specifier` | none (warning) |
| `fo:flow-source-list` | none (warning) |
| `fo:flow-target-list` | none (warning) |
| `fo:folio-prefix` | yes |
| `fo:folio-suffix` | yes |
| `fo:footnote` | yes |
| `fo:footnote-body` | yes |
| `fo:index-key-reference` | none (warning) |
| `fo:index-page-citation-list` | none (warning) |
| `fo:index-page-citation-list-separator` | none (warning) |
| `fo:index-page-citation-range-separator` | none (warning) |
| `fo:index-page-number-prefix` | none (warning) |
| `fo:index-page-number-suffix` | none (warning) |
| `fo:index-range-begin` | none (warning) |
| `fo:index-range-end` | none (warning) |
| `fo:initial-property-set` | yes |
| `fo:inline` | yes |
| `fo:inline-container` | yes |
| `fo:instream-foreign-object` | yes |
| `fo:layout-master-set` | yes |
| `fo:leader` | yes |
| `fo:list-block` | yes |
| `fo:list-item` | yes |
| `fo:list-item-body` | yes |
| `fo:list-item-label` | yes |
| `fo:marker` | yes |
| `fo:multi-case` | yes |
| `fo:multi-properties` | yes |
| `fo:multi-property-set` | none: a page has no interaction |
| `fo:multi-switch` | yes |
| `fo:multi-toggle` | yes |
| `fo:page-number` | yes |
| `fo:page-number-citation` | yes |
| `fo:page-number-citation-last` | yes |
| `fo:page-sequence` | yes |
| `fo:page-sequence-master` | yes |
| `fo:page-sequence-wrapper` | yes |
| `fo:region-after` | yes |
| `fo:region-before` | yes |
| `fo:region-body` | yes |
| `fo:region-end` | yes |
| `fo:region-name-specifier` | none (warning) |
| `fo:region-start` | yes |
| `fo:repeatable-page-master-alternatives` | yes |
| `fo:repeatable-page-master-reference` | yes |
| `fo:retrieve-marker` | yes |
| `fo:retrieve-table-marker` | yes |
| `fo:root` | yes |
| `fo:scaling-value-citation` | none (warning) |
| `fo:simple-page-master` | yes |
| `fo:single-page-master-reference` | yes |
| `fo:static-content` | yes |
| `fo:table` | yes |
| `fo:table-and-caption` | yes |
| `fo:table-body` | yes |
| `fo:table-caption` | yes |
| `fo:table-cell` | yes |
| `fo:table-column` | yes |
| `fo:table-footer` | yes |
| `fo:table-header` | yes |
| `fo:table-row` | yes |
| `fo:title` | none (warning) |
| `fo:wrapper` | yes |

| Property | Effect | Values without an effect (warning) |
|---|---|---|
| `absolute-position` | yes |  |
| `active-state` | none: a page has no interaction |  |
| `alignment-adjust` | yes |  |
| `alignment-baseline` | yes |  |
| `allowed-height-scale` | none (warning) |  |
| `allowed-width-scale` | none (warning) |  |
| `auto-restore` | none: a page has no interaction |  |
| `azimuth` | none (warning) |  |
| `background` | yes |  |
| `background-attachment` | none (warning) |  |
| `background-color` | yes |  |
| `background-image` | yes |  |
| `background-position` | yes |  |
| `background-position-horizontal` | yes |  |
| `background-position-vertical` | yes |  |
| `background-repeat` | yes |  |
| `baseline-shift` | yes |  |
| `blank-or-not-blank` | yes |  |
| `block-progression-dimension` | yes |  |
| `border` | yes |  |
| `border-after-color` | yes |  |
| `border-after-precedence` | yes |  |
| `border-after-style` | yes |  |
| `border-after-width` | yes |  |
| `border-before-color` | yes |  |
| `border-before-precedence` | yes |  |
| `border-before-style` | yes |  |
| `border-before-width` | yes |  |
| `border-bottom` | yes |  |
| `border-bottom-color` | yes |  |
| `border-bottom-style` | yes |  |
| `border-bottom-width` | yes |  |
| `border-collapse` | yes |  |
| `border-color` | yes |  |
| `border-end-color` | yes |  |
| `border-end-precedence` | yes |  |
| `border-end-style` | yes |  |
| `border-end-width` | yes |  |
| `border-left` | yes |  |
| `border-left-color` | yes |  |
| `border-left-style` | yes |  |
| `border-left-width` | yes |  |
| `border-right` | yes |  |
| `border-right-color` | yes |  |
| `border-right-style` | yes |  |
| `border-right-width` | yes |  |
| `border-separation` | yes |  |
| `border-spacing` | yes |  |
| `border-start-color` | yes |  |
| `border-start-precedence` | yes |  |
| `border-start-style` | yes |  |
| `border-start-width` | yes |  |
| `border-style` | yes |  |
| `border-top` | yes |  |
| `border-top-color` | yes |  |
| `border-top-style` | yes |  |
| `border-top-width` | yes |  |
| `border-width` | yes |  |
| `bottom` | yes |  |
| `break-after` | yes |  |
| `break-before` | yes |  |
| `caption-side` | yes |  |
| `case-name` | none: a page has no interaction |  |
| `case-title` | none: a page has no interaction |  |
| `change-bar-class` | none, like `fo:change-bar-begin` |  |
| `change-bar-color` | none, like the objects that it belongs to |  |
| `change-bar-offset` | none, like the objects that it belongs to |  |
| `change-bar-placement` | none, like the objects that it belongs to |  |
| `change-bar-style` | none, like the objects that it belongs to |  |
| `change-bar-width` | none, like the objects that it belongs to |  |
| `character` | yes |  |
| `clear` | yes |  |
| `clip` | yes |  |
| `color` | yes |  |
| `color-profile-name` | none, like the objects that it belongs to |  |
| `column-count` | yes |  |
| `column-gap` | yes |  |
| `column-number` | yes |  |
| `column-width` | yes |  |
| `content-height` | yes |  |
| `content-type` | none: the type of a picture is seen from its content |  |
| `content-width` | yes |  |
| `country` | yes |  |
| `cue` | none (warning) |  |
| `cue-after` | none (warning) |  |
| `cue-before` | none (warning) |  |
| `destination-placement-offset` | none (warning) |  |
| `direction` | yes |  |
| `display-align` | yes |  |
| `dominant-baseline` | yes |  |
| `elevation` | none (warning) |  |
| `empty-cells` | yes |  |
| `end-indent` | yes |  |
| `ends-row` | yes |  |
| `extent` | yes |  |
| `external-destination` | yes |  |
| `float` | yes |  |
| `flow-map-name` | none, like the objects that it belongs to |  |
| `flow-map-reference` | none, like `fo:flow-map` |  |
| `flow-name` | yes |  |
| `flow-name-reference` | none, like the objects that it belongs to |  |
| `font` | yes | `caption`, `icon`, `menu`, `message-box`, `small-caption`, `status-bar` |
| `font-family` | yes |  |
| `font-selection-strategy` | none: a font is always chosen for each character |  |
| `font-size` | yes |  |
| `font-size-adjust` | none (warning) |  |
| `font-stretch` | yes |  |
| `font-style` | yes |  |
| `font-variant` | yes |  |
| `font-weight` | yes |  |
| `force-page-count` | yes |  |
| `format` | yes |  |
| `glyph-orientation-horizontal` | none (warning) |  |
| `glyph-orientation-vertical` | none, because lines are always horizontal |  |
| `grouping-separator` | yes |  |
| `grouping-size` | yes |  |
| `height` | yes |  |
| `hyphenate` | yes |  |
| `hyphenation-character` | yes |  |
| `hyphenation-keep` | yes |  |
| `hyphenation-ladder-count` | yes |  |
| `hyphenation-push-character-count` | yes |  |
| `hyphenation-remain-character-count` | yes |  |
| `id` | yes |  |
| `index-class` | none, like the objects for indexes |  |
| `index-key` | none, like the objects for indexes |  |
| `indicate-destination` | none (warning) |  |
| `initial-page-number` | yes |  |
| `inline-progression-dimension` | yes |  |
| `internal-destination` | yes |  |
| `intrinsic-scale-value` | none, like the objects that it belongs to |  |
| `intrusion-displace` | yes |  |
| `keep-together` | yes |  |
| `keep-with-next` | yes |  |
| `keep-with-previous` | yes |  |
| `language` | yes |  |
| `last-line-end-indent` | yes |  |
| `leader-alignment` | yes |  |
| `leader-length` | yes |  |
| `leader-pattern` | yes |  |
| `leader-pattern-width` | yes |  |
| `left` | yes |  |
| `letter-spacing` | yes |  |
| `letter-value` | yes |  |
| `line-height` | yes |  |
| `line-height-shift-adjustment` | yes |  |
| `line-stacking-strategy` | yes |  |
| `linefeed-treatment` | yes |  |
| `margin` | yes |  |
| `margin-bottom` | yes |  |
| `margin-left` | yes |  |
| `margin-right` | yes |  |
| `margin-top` | yes |  |
| `marker-class-name` | yes |  |
| `master-name` | yes |  |
| `master-reference` | yes |  |
| `max-height` | yes |  |
| `max-width` | yes |  |
| `maximum-repeats` | yes |  |
| `media-usage` | none (warning) |  |
| `merge-pages-across-index-key-references` | none, like the objects that it belongs to |  |
| `merge-ranges-across-index-key-references` | none, like the objects that it belongs to |  |
| `merge-sequential-page-numbers` | none, like the objects that it belongs to |  |
| `min-height` | yes |  |
| `min-width` | yes |  |
| `number-columns-repeated` | yes |  |
| `number-columns-spanned` | yes |  |
| `number-rows-spanned` | yes |  |
| `odd-or-even` | yes |  |
| `orphans` | yes |  |
| `overflow` | yes | `repeat` |
| `padding` | yes |  |
| `padding-after` | yes |  |
| `padding-before` | yes |  |
| `padding-bottom` | yes |  |
| `padding-end` | yes |  |
| `padding-left` | yes |  |
| `padding-right` | yes |  |
| `padding-start` | yes |  |
| `padding-top` | yes |  |
| `page-break-after` | yes |  |
| `page-break-before` | yes |  |
| `page-break-inside` | yes |  |
| `page-citation-strategy` | yes |  |
| `page-height` | yes |  |
| `page-number-treatment` | none, like the objects that it belongs to |  |
| `page-position` | yes |  |
| `page-width` | yes |  |
| `pause` | none (warning) |  |
| `pause-after` | none (warning) |  |
| `pause-before` | none (warning) |  |
| `pitch` | none (warning) |  |
| `pitch-range` | none (warning) |  |
| `play-during` | none (warning) |  |
| `position` | yes |  |
| `precedence` | yes |  |
| `provisional-distance-between-starts` | yes |  |
| `provisional-label-separation` | yes |  |
| `ref-id` | yes |  |
| `ref-index-key` | none, like the objects that it belongs to |  |
| `reference-orientation` | yes |  |
| `region-name` | yes |  |
| `region-name-reference` | none, like the objects that it belongs to |  |
| `relative-align` | yes |  |
| `relative-position` | none (warning) |  |
| `rendering-intent` | none (warning) |  |
| `retrieve-boundary` | yes |  |
| `retrieve-boundary-within-table` | yes |  |
| `retrieve-class-name` | yes |  |
| `retrieve-position` | yes |  |
| `retrieve-position-within-table` | yes |  |
| `richness` | none (warning) |  |
| `right` | yes |  |
| `role` | yes |  |
| `rule-style` | yes |  |
| `rule-thickness` | yes |  |
| `scale-option` | none, like the objects that it belongs to |  |
| `scaling` | yes |  |
| `scaling-method` | none (warning) |  |
| `score-spaces` | none (warning) |  |
| `script` | yes |  |
| `show-destination` | none (warning) |  |
| `size` | yes |  |
| `source-document` | none (warning) |  |
| `space-after` | yes |  |
| `space-before` | yes |  |
| `space-end` | yes |  |
| `space-start` | yes |  |
| `span` | yes |  |
| `speak` | none (warning) |  |
| `speak-header` | none (warning) |  |
| `speak-numeral` | none (warning) |  |
| `speak-punctuation` | none (warning) |  |
| `speech-rate` | none (warning) |  |
| `src` | yes |  |
| `start-indent` | yes |  |
| `starting-state` | yes |  |
| `starts-row` | yes |  |
| `stress` | none (warning) |  |
| `suppress-at-line-break` | yes |  |
| `switch-to` | none: a page has no interaction |  |
| `table-layout` | yes |  |
| `table-omit-footer-at-break` | yes |  |
| `table-omit-header-at-break` | yes |  |
| `target-presentation-context` | none (warning) |  |
| `target-processing-context` | none (warning) |  |
| `target-stylesheet` | none (warning) |  |
| `text-align` | yes |  |
| `text-align-last` | yes |  |
| `text-altitude` | yes |  |
| `text-decoration` | yes | `blink` |
| `text-depth` | yes |  |
| `text-indent` | yes |  |
| `text-shadow` | none (warning) |  |
| `text-transform` | yes |  |
| `top` | yes |  |
| `treat-as-word-space` | yes |  |
| `unicode-bidi` | yes |  |
| `vertical-align` | yes |  |
| `visibility` | yes |  |
| `voice-family` | none (warning) |  |
| `volume` | none (warning) |  |
| `white-space` | yes |  |
| `white-space-collapse` | yes |  |
| `white-space-treatment` | yes |  |
| `widows` | yes |  |
| `width` | yes |  |
| `word-spacing` | yes |  |
| `wrap-option` | yes |  |
| `writing-mode` | yes | `tb-rl`, `tb-lr`, `bt-lr`, `bt-rl`, `lr-alternating-rl-bt`, `lr-alternating-rl-tb`, `lr-inverting-rl-bt`, `lr-inverting-rl-tb`, `tb-lr-in-lr-pairs`, `tb` |
| `xml:lang` | yes |  |
| `z-index` | yes |  |
<!-- end of objects and properties -->

## Reporting problems

Please use <https://github.com/cool-japan/fop/issues> and include the output of
`fop --version`, a small XSL-FO document, and what you expected.
