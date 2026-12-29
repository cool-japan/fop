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
- PDF output of all other characters from the fonts of the system and those given
  with `--font-file` and `--font-dir`, character by character. Lines are measured
  with the same fonts, which are embedded as subsets, and the text can be searched
  and copied. TrueType and OpenType fonts and collections are supported.
- The Japanese, Chinese or Korean forms of ideographs by `xml:lang` in PDF, if there
  are fonts for them. Without a language they are Japanese.
- Kerning, ligatures, combining marks and joined Arabic letters.
- Lines of Japanese and Chinese text, which end where the rules of the Unicode Standard
  (UAX #14) allow it: not before a closing bracket or a full stop, for example.
- Lines of Thai, Lao, Khmer and Burmese text, which end between words. The words are found
  with the models of ICU4X.
- Hyphenation in 34 languages, which [LIMITATIONS.md](LIMITATIONS.md#text-and-inline-content)
  lists, and in others with files of patterns from TeX or Apache FOP.
- Right-to-left and mixed text in one paragraph, also across several inline elements
  (UAX #9), `fo:bidi-override`, and `writing-mode="rl-tb"`.
- SVG, PostScript, PNG and JPEG output of the same characters from the same
  fonts, at the same places. In SVG, the viewer has to have the font.
- Plain text output of all characters.

## What does not work

| Feature | Present behaviour |
|---|---|
| Characters that neither the system nor the options have a font for | printed as boxes, with a warning; the text can still be searched and copied |
| Fonts of the system in WebAssembly | a web page cannot read them; Japanese, Cyrillic, Arabic and so on are printed as boxes there until the page adds a font |
| Words of Thai, Lao, Khmer and Burmese text in WebAssembly | not known there; a line can end at any letter, except between a vowel or sign and its consonant in Thai and Lao, with a warning |
| Copied Arabic text | the characters are in the file in reading order, but some readers, such as `pdftotext`, swap the letters of a ligature and put vowel signs on lines of their own |
| Vertical text, `writing-mode="tb-rl"` | missing, with a warning; not planned for 0.2.0 |
| Hyphenation (`hyphenate`) in languages whose patterns have an unsuitable licence, such as Dutch, Russian and Swedish | needs a file with patterns (`--hyphenation`), otherwise a warning |

A program that uses the libraries hands over its fonts with a `Context` (`with_font_file`,
`with_font_bytes`); `examples/embed_font.rs` shows the crates below that.
