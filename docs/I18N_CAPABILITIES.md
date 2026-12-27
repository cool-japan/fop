# Languages, scripts and fonts

State of version 0.2.0, which is in development. Earlier versions of this page
called multilingual output complete. It never worked in converted documents.

## What works

- Input in any language: the document may be UTF-8, UTF-16 or another encoding
  that its XML declaration names, and character references are resolved.
- PDF output of the characters of Windows-1252: English, German, French,
  Spanish, Portuguese, Italian, Dutch, the Scandinavian languages, and signs
  such as `€`, `–` and `“”`. Their widths are wrong outside ASCII, and lines are
  broken with the widths of a font that may not be the one that is painted, see
  [LIMITATIONS.md](LIMITATIONS.md). Text can run over the right margin.
- SVG and plain text output keep all characters. In SVG, the viewer has to
  supply the font.

## What does not work

| Feature | Present behaviour |
|---|---|
| Japanese, Chinese, Korean, Greek, Cyrillic, Arabic, Hebrew, Thai, Hindi, Central European letters such as `ő`, emoji in PDF | printed as `?`, with a warning |
| Choice of a font with `font-family` | no effect in PDF, which is always in Helvetica |
| Fonts of the system or from a file | not used; `--font-dir` is an error |
| Fallback to a font that has the character | missing |
| Line breaking of text without spaces (Japanese, Chinese, Thai) | missing; the line runs off the page |
| Right-to-left text, bidirectional text, joined Arabic letters, `writing-mode="rl-tb"` | missing; laid out from left to right |
| `fo:bidi-override` | the content is lost |
| Vertical text, `writing-mode="tb-rl"` | missing; not planned for 0.2.0 |
| Hyphenation (`hyphenate`), kerning, ligatures | missing |

The library `fop-render` can embed a TrueType or OpenType font and write text at
a given position, see `examples/embed_font.rs`. The widths it writes are wrong
for most fonts, and `PdfRenderer::with_font_config` and `with_system_fonts`
produce unreadable text. Do not use them yet.

Stage 3 of the [plan](../TODO.md) adds font selection and fallback, stage 8 line
breaking and writing directions.
