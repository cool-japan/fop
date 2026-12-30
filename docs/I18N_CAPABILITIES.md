# Apache FOP Rust - Internationalization (i18n) Support

**Version:** 0.1.4, in development
**Date:** 2026-12-30

---

## ✅ Current Status

With an embedded font, PDF text can contain every character that the font has. Fonts are embedded with the Rust API. The command line and the WebAssembly and Python bindings cannot embed fonts: they print Western European text and `?` for all other characters.

**What works:**
- ✅ Embedding TrueType fonts and selecting them with `font-family`
- ✅ Subsetting: only the glyphs that are used are in the PDF
- ✅ Searching and copying the text of the PDF
- ✅ Line breaks between the characters of Japanese and Chinese text

**What does not work:**
- ❌ Right-to-left and vertical writing
- ❌ Shaping of Arabic and Indic scripts, ligatures
- ❌ Choosing another font for characters that a font does not have

---

## 📊 Executive Summary

| Text | Without an embedded font | With an embedded font |
|------|--------------------------|-----------------------|
| Western European | ✅ | ✅ |
| Other Latin (Czech, Polish, Turkish, ...), Greek, Cyrillic | `?` | ✅ |
| Japanese (Hiragana, Katakana, Kanji) | `?` | ✅ |
| Chinese (Simplified & Traditional) | `?` | ✅ |
| Korean (Hangul) | `?` | ✅ |
| Symbols | Only those of Western European fonts | ✅ If the font has them |
| Arabic, Hebrew | `?` | ❌ Wrong order, no shaping |
| Indic scripts | `?` | ❌ No shaping |

---

## 🔧 Embedding Fonts

```rust
use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::pdf::FontConfig;
use fop_render::PdfRenderer;
use std::fs;
use std::io::Cursor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // The name is the one that font-family has in the XSL-FO document
    let mut fonts = FontConfig::new();
    fonts.add_font_data("NotoSansJP", fs::read("NotoSansJP-Regular.ttf")?);

    let fo_tree = FoTreeBuilder::new().parse(Cursor::new(fs::read("invoice.fo")?))?;

    // registry() lets the layout measure the text with the widths of the fonts
    let area_tree = LayoutEngine::new()
        .with_font_registry(fonts.registry())
        .layout(&fo_tree)?;

    let pdf = PdfRenderer::new()
        .with_font_config(fonts)
        .render_with_fo(&area_tree, &fo_tree)?;

    fs::write("invoice.pdf", pdf.to_bytes()?)?;
    Ok(())
}
```

**Rules:**
- **Name:** `font-family` must contain exactly the registered name; upper and lower case do not matter. The name must not contain spaces. With a list such as `NotoSansJP, serif` the font is not found, and the text is printed in Helvetica.
- **Bold and italic:** `font-weight` and `font-style` do not select a font. Register the bold font file under a name of its own, such as `NotoSansJPBold`, and use that name in `font-family`.
- **File format:** Use fonts with TrueType outlines (most `.ttf` files). Fonts with CFF outlines (most `.otf` files, Noto Sans CJK) are embedded under the wrong font type; poppler and macOS display them, other viewers may not. Of a font collection (`.ttc`) the first font is used.
- **Fonts by path:** `add_mapping()` and `with_system_fonts()` register font files on disk, but `registry()` does not contain them. The layout measures their text as Helvetica, and lines can run over the margin.

### Low-Level API

Text can also be placed on a page without XSL-FO:

```rust
use fop_render::pdf::document::PdfPage;
use fop_render::PdfDocument;
use fop_types::Length;
use std::fs;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut pdf = PdfDocument::new();
    let font_index = pdf.embed_font(fs::read("NotoSansJP-Regular.ttf")?)?;

    let mut page = PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0));
    page.add_text_with_font_tracked(
        "こんにちは、世界！請求書",
        Length::from_mm(20.0),  // X position
        Length::from_mm(280.0), // Y position, from the bottom of the page
        Length::from_pt(14.0),  // Font size
        font_index,
        &mut pdf.font_manager,
    );
    pdf.add_page(page);

    fs::write("japanese_output.pdf", pdf.to_bytes()?)?;
    Ok(())
}
```

`add_text_with_font` gives the same result without the font manager, provided that the page is added with `add_page`.

---

## 🎯 Japanese PDF Support

**Character Sets:**
- ✅ Hiragana: あいうえお かきくけこ
- ✅ Katakana: アイウエオ カキクケコ
- ✅ Kanji: 日本語 東京 京都 大阪
- ✅ Mixed: こんにちは、世界！

**Example Japanese Invoice**, for the program above:
```xml
<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="NotoSansJP" xml:lang="ja">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-height="297mm" page-width="210mm">
      <fo:region-body margin="25mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="18pt" text-align="center">
        請求書
      </fo:block>

      <fo:block font-size="11pt" space-before="10pt">
        株式会社サンプル御中
      </fo:block>

      <fo:block font-size="11pt">
        商品名: ソフトウェアライセンス
      </fo:block>

      <fo:block font-size="11pt">
        合計金額: ¥500,000
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
```

---

## 🌏 CJK (Chinese, Japanese, Korean) Support

- **Characters:** One glyph per character, as the font has it. For Simplified and Traditional Chinese, Japanese and Korean use a font for that language; `xml:lang` does not change the glyphs.
- **Japanese and Chinese:** A line can break between two characters, but not before closing punctuation, closing brackets, small kana or `ー`, and not after opening brackets or currency signs.
- **Korean:** Lines break only at spaces.
- **Spacing:** There is no extra space between CJK and Latin text, and no ruby (furigana).

---

## 🌐 Other Language Support

### Arabic and Hebrew
❌ Not supported. `writing-mode="rl-tb"` and `direction="rtl"` have no effect: the characters are printed from left to right in the order of the input, and Arabic letters are not joined. The text must be converted before it goes into the XSL-FO document, see [LIMITATIONS.md](LIMITATIONS.md).

### European Languages
✅ Without an embedded font:
- German: Ä Ö Ü ß
- French: é è ê ë ç œ
- Spanish: ñ á í ó ú ¿ ¡
- Portuguese: ã õ ç
- Italian: à è ì ò ù
- Danish, Norwegian, Swedish, Icelandic: å æ ø ð þ

⚠️ With an embedded font only:
- Czech: č ě ř (š and ž work without)
- Polish: ą ę ł ń (ó works without)
- Greek: α β γ δ ε ζ η θ ι κ λ μ ν ξ ο π ρ σ τ υ φ χ ψ ω
- Cyrillic: Русский

### Scripts Without Spaces Between Words
⚠️ Thai, Lao, Khmer and similar scripts have no automatic line breaks. A zero-width space (`&#x200B;`) allows a break.

---

## 🎨 Unicode Symbol Support

✅ Without an embedded font: € £ ¥ $ ± × ÷ © ® ™ § ¶ † ‡ • … ‰

⚠️ With an embedded font that has them:
- Currency: ₹ ₽ ₩ ₪
- Mathematics: ∑ ∏ √ ∞ ≈ ≠ ≤ ≥
- Arrows: ← → ↑ ↓ ↔ ↕ ⇐ ⇒ ⇔
- Primes: ′ ″

❌ Color emoji fonts are not drawn. An emoji appears only if the font has a normal outline for it.

---

## 🏗️ Technical Implementation

### Character Encoding
- **Input:** UTF-8 only, with or without a byte order mark. The encoding in the XML declaration is not used: a file in ISO-8859-1 with accented letters is refused
- **Bookmarks and Metadata:** UTF-16BE if they contain characters beyond ASCII

### Font Support
- **Structure:** Type 0 font → CIDFontType2 → TrueType, 6 objects per font
- **Encoding:** Identity-H. The text consists of 2-byte glyph IDs, not of Unicode values
- **Subsetting:** The embedded font contains only the glyphs that are used; `CIDToGIDMap` leads to them
- **ToUnicode CMap:** Gives the Unicode value of each glyph, for search and copy
- **Character Range:** All of Unicode, including supplementary planes such as 𠮷

### Layout Engine
- **Line Breaking:** Knuth-Plass, with the rules for Japanese and Chinese described above
- **Combining Characters:** Printed as separate glyphs, without placement on the base letter; use precomposed characters
- **Kerning, ligatures, hyphenation:** Not implemented

---

## 📊 Test Coverage

### i18n Test Suite (8 tests)

Each test converts one document without an embedded font and checks that the PDF has a page. The tests do not check the text or the glyphs.

- **test_japanese_hiragana_katakana_kanji** - The Japanese scripts, and Japanese mixed with English
- **test_chinese_simplified_traditional** - Both Chinese variants
- **test_korean_hangul** - Korean phrases and city names
- **test_mixed_cjk_document** - Japanese, Chinese and Korean in one document
- **test_arabic_rtl_text** - Arabic text with `writing-mode="rl-tb"`
- **test_unicode_symbols_and_emoji** - Currency, mathematics, arrows, special characters, emoji
- **test_european_languages_diacritics** - German, French, Spanish, Portuguese, Italian, Czech, Polish
- **test_realistic_japanese_business_document** - A Japanese invoice

**All 8 tests: ✅ PASSING**

Embedded fonts are tested in `crates/fop-render/tests/embedded_font_text.rs`: Czech and Cyrillic text is read back from the PDF, and only its glyphs are embedded.

---

## 🚀 Performance

There is no benchmark with CJK text or embedded fonts. The renderer parses the embedded fonts again for every document, and CJK font files are large.

---

## 📝 Usage Examples

The font names in these documents must be registered as shown in [Embedding Fonts](#-embedding-fonts).

### Japanese Business Letter
```xml
<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="NotoSansJP">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="letter" page-height="297mm" page-width="210mm">
      <fo:region-body margin="25mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="letter">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>拝啓</fo:block>
      <fo:block>貴社益々ご清栄のこととお慶び申し上げます。</fo:block>
      <fo:block text-align="right">敬具</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
```

### Chinese Report
```xml
<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="NotoSansSC">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="report" page-height="297mm" page-width="210mm">
      <fo:region-body margin="25mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="report">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="16pt">年度报告</fo:block>
      <fo:block>本报告总结了公司的业绩。</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
```

### Korean Form
```xml
<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="NotoSansKR">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="form" page-height="297mm" page-width="210mm">
      <fo:region-body margin="25mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="form">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>이름: _______________</fo:block>
      <fo:block>주소: _______________</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
```

---

## 🎯 Best Practices

### Font Selection
1. **Set font-family** on `fo:root` and on every block that needs another font
2. **Use one name** without spaces, not a list of alternatives
3. **Check the output** for `?` and empty boxes: `?` means that no embedded font was found, an empty box that the font does not have the character
4. **Set `font-family="Helvetica"`** for Western European text without an embedded font, see [LIMITATIONS.md](LIMITATIONS.md)

### Encoding
1. **Always use UTF-8** encoding
2. **Use character references** if needed: `&#x4E2D;` (中). Named entities other than the five of XML must be declared in the document

### Layout
1. **Set the language** with `xml:lang="ja"` on `fo:root`; it is written into the PDF and does not change the layout
2. **Test line breaking** with long CJK text

### Testing
1. **Use real content** not just "hello world"
2. **Verify special characters** render correctly
3. **Check mixed-language** documents: each language needs a block with its own `font-family`, or a font that has all characters

---

## ⚠️ Known Limitations

### Complex Script Shaping
- **Arabic, Indic scripts:** Not implemented; the letters are printed one by one, without joining and reordering

### Vertical Text
- **Japanese vertical:** Not implemented; `writing-mode="tb-rl"` has no effect

### Font Fallback
- **Automatic fallback:** Not implemented; characters that the font does not have are printed as empty boxes
- **Workaround:** Set `font-family` on the block that contains them

See [LIMITATIONS.md](LIMITATIONS.md) for the limits that do not depend on the language.

---

## 🔧 Configuration

### Western European Text
No fonts have to be registered. This is what the command line does:
```rust
let fo_tree = FoTreeBuilder::new().parse(utf8_input)?;
let area_tree = LayoutEngine::new().layout(&fo_tree)?;
let pdf = PdfRenderer::new().render_with_fo(&area_tree, &fo_tree)?;
```

### All Other Text
See [Embedding Fonts](#-embedding-fonts).

---

## 📊 Statistics

| Feature | Support Level | Tests |
|---------|---------------|-------|
| Japanese (Hiragana) | With an embedded font | 2 |
| Japanese (Katakana) | With an embedded font | 2 |
| Japanese (Kanji) | With an embedded font | 2 |
| Chinese (Simplified) | With an embedded font | 1 |
| Chinese (Traditional) | With an embedded font | 1 |
| Korean (Hangul) | With an embedded font | 1 |
| Arabic (RTL) | ❌ Not supported | 1 |
| European + Diacritics | Western: ✅ Full, others: with an embedded font | 1 |
| Unicode Symbols | If the font has them | 1 |
| Emoji | ❌ No color emoji | 1 |
| Mixed Languages | One font per block | 1 |

**Total i18n Tests:** 8
**Pass Rate:** 100%

---

## 📚 Related Documentation

- Limits of all features: [LIMITATIONS.md](LIMITATIONS.md)
- Unicode Fixture: `tests/integration/fixtures/unicode.fo`
- i18n Tests: `tests/integration/i18n_tests.rs`
- Integration Tests: 52 total (8 for i18n)
- Unit Tests: 383 across all crates
