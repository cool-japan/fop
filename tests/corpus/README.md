# Acceptance corpus

Whole FO documents, each with a list of facts that must be true of the PDF file
FOP makes from them. The facts come from the XSL-FO 1.1 Recommendation and the
document, not from FOP.

```
tests/corpus/<family>/<name>.fo            the document
tests/corpus/<family>/<name>.expect.toml   the expectations
tests/corpus/<family>/ORIGIN               source, licence and kind of every document
```

```bash
cargo test --test corpus                                       # everything
cargo test --test corpus table::                               # one family
cargo test --test corpus known_failures -- --nocapture         # open findings and where they show
FOP_REQUIRE_POPPLER=1 cargo test --test corpus poppler         # fail if pdftotext is missing
```

## Rules

1. **Never copy an expected value from FOP's output.** Work it out by hand and
   say how in `derivation`, which every check must have. If FOP disagrees,
   check the derivation against the Recommendation, not against the output.
2. A check that fails because of a known defect gets
   `known_failure = ["finding-id"]`. It must then fail: when it passes, the run
   fails until the mark is removed. Remove the mark in the commit with the fix.
3. Do not loosen a check or widen a tolerance to make it pass.
4. Every document is listed in `main.rs` and in the `ORIGIN` of its family.
   `kind` is `real` (found in use), `generated` (written by a stylesheet or
   program), `reconstructed` (written by hand after such a document) or
   `written` (made up for the corpus). Do not add text whose licence does not
   allow it.
5. At most 300 KB per document and 5 MB in all. Images go into `data:` URIs.

## Results

Each document is converted in a process of its own, so a crash, a stack overflow
or an endless loop fails that document only. A check has one of these results:

- passed
- failed
- known failure: failed, and marked so; a PDF file that cannot be read is never
  excused by a mark
- unexpected pass: passed although marked; fails the run
- blocked: FOP produced no readable PDF file, so the check could not be judged

The conversion uses the standard engine, not the streaming one.
It has the 14 standard fonts. A document with ideographs or kana also gets a font
that the test makes: it has just these characters, all 1 em wide.

## The new layout engine

`fop_layout::flow` will replace the standard engine. Until then a document can be
converted by both:

```toml
summary = "What the document shows."
new_engine = true

[[check]]
kind = "page-count"
expect = 2
derivation = "Two sequences."
known_failure_new = ["S4-P1"]
```

- `new_engine = true` stands below the summary. Without it only the standard engine
  runs. A document gets it when the new engine can lay out most of it.
- `known_failure` is about the standard engine, `known_failure_new` about the new one.
  Neither excuses the other. The rules are the same: a marked check must fail, and
  when it passes, the run fails until the mark is removed.
- `known_failure_new` names findings, or the units of work that the check waits for,
  such as `S4-P1`.
- The results of the new engine are marked "(new engine)" in the output, and
  `known_failures` lists them after the others. `docs/LIMITATIONS.md` counts the
  standard engine only.

## Implicit checks

These run for every document. A section of the same name marks a known failure
or, together with a `derivation`, changes the limit.

| Section | Passes if | Key |
|---|---|---|
| `[output]` | FOP writes a PDF file that can be read | `or_error = true`: a regular error is also accepted |
| `[recall]` | the words of the source are painted | `minimum`, 0.999 by default |
| `[overprint]` | no word is painted over another | `maximum`, 0 by default |
| `[on-page]` | every word lies within its page | |

## Explicit checks

```toml
summary = "What the document shows."

[[check]]
kind = "anchor"
word = "Total"
left = 72
baseline = 108.56
derivation = "Body top 100. Helvetica 10pt in a 12pt line: (12 + 5.11) / 2 = 8.56."
known_failure = ["block-09"]
```

| `kind` | Keys | Passes if |
|---|---|---|
| `page-count` | `expect` | the number of pages is right |
| `page-size` | `width`, `height`, `page` | the page, or every page, has this size |
| `words` | `expect`, `within` | the page, or the area of it, holds exactly these words in reading order |
| `same-line` | `expect`, `begins` | a line consists of exactly these words; with `begins = true` more may follow |
| `anchor` | `word`, `nth`, and `left`, `right`, `centre` or `baseline` | the word is there |
| `offset` | `from`, `from_nth`, `to`, `to_nth`, `to_page`, and `dx` or `dy` | the distance between the left ends and the baselines of two words is right |
| `style` | `word`, `nth`, and `font`, `size` or `colour` | the first letter of the word is painted so |
| `link` | `word`, `nth`, and `uri` or `to_page` | the word lies in a link that leads there |
| `bookmarks` | `expect` | the outline is this list of `"level title @page"` |
| `fill` | `colour`, `area` | the fills of this colour cover exactly this area, in one piece or several |
| `rule` | `orientation`, `at`, `from`, `to`, `width`, `ends_tolerance`, `colour` | there is a line with its centre at `at` |
| `image` | `area` | an image covers this area |
| `absent` | `word` | the word is nowhere in the document |
| `inside` | `left`, `right` | no word reaches beyond these edges |

`page` is 1 unless given. A word that is painted several times on the page
needs `nth`, counted from 1. Areas are `[left, top, right, bottom]`. Positions
take a `tolerance` in points. Leader dots do not count as words. Words that are
clipped away, painted invisibly or hidden below a later opaque fill count as not
painted.

## Working out positions

All positions are in points from the **top left** corner of the page; that of a
word is its left end and its baseline.

The baseline of a line of one font lies below the top of the line by

```
(line-height + (ascender - descender) x size) / 2
```

with the ascender and the depth of the descender from the AFM files:

| Family | Ascender | Descender | Difference |
|---|---|---|---|
| Helvetica | 0.718 | 0.207 | 0.511 |
| Times | 0.683 | 0.217 | 0.466 |
| Courier | 0.629 | 0.157 | 0.472 |

Bold and slanted faces differ by less than 0.01 em. In a line that also holds an
image or larger type, `line-stacking-strategy` is `max-height` (7.16.6): the line
is the rectangle around its content, plus the half-leading of the block on both
sides (4.5).

Set `line-height` in every document: the value of `normal` is up to the
formatter. The harness has its own table of advance widths, taken from fonts
that are metric-compatible with the standard 14, for the right end and the centre
of a word.

## Can the harness be trusted?

`harness_tests.rs` reads PDF files written by hand with known answers, then
changes one thing at a time, for example moves or drops a word, and expects the
matching check to fail. `new_engine.rs` does the same for the marks of the new
engine, and compares a page made by hand with the PDF file it becomes.
`poppler.rs` compares the position of every word with `pdftotext -bbox`; it prints
`SKIPPED` if that program is not installed.
