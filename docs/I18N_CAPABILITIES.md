# Languages, scripts and fonts

State of version 0.2.0, which is in development. Earlier versions of this page
called multilingual output complete. It never worked in converted documents.

## What works

- Input in any language: the document may be UTF-8, UTF-16 or another encoding
  that its XML declaration names, and character references are resolved.
- PDF output of the characters of the 14 standard fonts, with their right widths:
  Windows-1252 (English, German, French, Spanish, Portuguese, Italian, Dutch, the
  Scandinavian languages, and signs such as `€`, `–` and `“”`), and Greek letters,
  mathematical and other signs from Symbol and ZapfDingbats.
- PDF output of all other characters from fonts in the directory given with
  `--font-dir`, character by character. The fonts are embedded as subsets, and the
  text can be searched and copied. TrueType and OpenType fonts and collections are
  supported.
- PostScript output of the same standard characters and of Central European
  letters, if the printer has fonts with them.
- SVG and plain text output keep all characters. In SVG, the viewer has to
  supply the font; PNG and JPEG use the fonts of the system.

## What does not work

| Feature | Present behaviour |
|---|---|
| Japanese, Chinese, Korean, Cyrillic, Arabic, Hebrew, Thai, Hindi, Central European letters such as `ő`, emoji in PDF without `--font-dir` | printed as boxes, with a warning; the text can still be searched and copied |
| Font names with spaces or quotes, such as `"DejaVu Sans"` | lost before layout; `DejaVuSans` works |
| Fonts of the system | used by the library with `PdfRenderer::with_system_fonts` only, not by the `fop` command |
| Choice among fonts by language | missing; Japanese text can get the Chinese forms of characters if several such fonts are given |
| Measuring of embedded fonts | missing; lines are broken with the widths of the standard fonts, so text can run over the right margin. Full-width East Asian characters are measured correctly |
| Line breaking of text without spaces (Japanese, Chinese, Thai) | missing; the line runs off the page |
| Right-to-left text, bidirectional text, joined Arabic letters, `writing-mode="rl-tb"` | missing; laid out from left to right |
| `fo:bidi-override` | the content is lost |
| Vertical text, `writing-mode="tb-rl"` | missing; not planned for 0.2.0 |
| Hyphenation (`hyphenate`), kerning, ligatures | missing |

The library `fop-render` can also write text in an embedded font at a given
position, see `examples/embed_font.rs`.

Stage 3 of the [plan](../TODO.md) measures text with the font that is painted and
finds the fonts of the system, stage 8 adds line breaking and writing directions.
