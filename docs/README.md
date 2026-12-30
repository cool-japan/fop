# Apache FOP Rust - Documentation

Welcome to the Apache FOP Rust documentation! This directory contains the guides for using the FOP processor.

---

## 📚 Documentation Index

### User Guides

#### [I18N_CAPABILITIES.md](I18N_CAPABILITIES.md)
**Internationalization and Unicode Support**
- Which languages can be printed and which fonts they need
- Japanese, Chinese, Korean (CJK) support
- Embedding fonts with the Rust API
- Usage examples and best practices

#### [LIMITATIONS.md](LIMITATIONS.md)
**Current Limitations and Migration Guide**
- Known limitations compared to Java FOP
- Missing XSL-FO 1.1 features
- Partial implementations
- Migration guide from Java FOP
- Platform-specific notes
- Open items

---

## 🎯 Quick Reference

### Internationalization Support

With an embedded font, which needs the Rust API, PDFs can contain:
- ✅ **Japanese** - Hiragana, Katakana, Kanji
- ✅ **Chinese** - Simplified & Traditional
- ✅ **Korean** - Hangul
- ✅ **European Languages** - Latin scripts with diacritics, Greek, Cyrillic
- ✅ **Unicode Symbols** - Math, currency, arrows, if the font has them
- ❌ **Arabic, Hebrew, Indic scripts** - No right-to-left order, no shaping

Without an embedded font, as on the command line, only Western European text can be printed.

**See:** [I18N_CAPABILITIES.md](I18N_CAPABILITIES.md) for details

### Current Limitations

Not all XSL-FO 1.1 features are implemented. The most visible limits:
- ❌ Text in PDF is always black and regular: no color, bold or italic
- ❌ Text is missing in PNG and JPEG output
- ❌ Inline elements (`fo:inline`, `fo:basic-link`, `fo:page-number`) start a new line
- ⚠️ Floats (`fo:float`) and footnotes (`fo:footnote`) work only in part
- ⚠️ PDF/A: `--pdfa` writes the metadata, but the result is not valid PDF/A yet

**See:** [LIMITATIONS.md](LIMITATIONS.md) for complete list

---

## 📖 Additional Resources

### In Project Root

- **[README.md](../README.md)** - Project overview and quick start
- **[TODO.md](../TODO.md)** - Development roadmap and progress

### Test Documentation

- **Integration Tests:** `tests/integration/`
  - 392 tests of whole documents
  - Real-world document examples
  - i18n test suite (8 tests)
  - Text flow tests (widow/orphan control)
  - Error handling tests

### Examples

- **[examples/](../examples/)** - Sample code and usage examples
  - Simple documents
  - Tables and lists
  - SVG and PostScript output
  - CLI usage

---

## 🚀 Getting Started

The crates need Rust 1.89 or later.

### Basic Usage

```rust
use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::PdfRenderer;
use std::io::Cursor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Parse XSL-FO document
    let fo_xml = r#"<?xml version="1.0" encoding="UTF-8"?>
        <fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="Helvetica">
            <fo:layout-master-set>
                <fo:simple-page-master master-name="A4"
                                       page-height="297mm" page-width="210mm">
                    <fo:region-body margin="20mm"/>
                </fo:simple-page-master>
            </fo:layout-master-set>
            <fo:page-sequence master-reference="A4">
                <fo:flow flow-name="xsl-region-body">
                    <fo:block>Hello, FOP!</fo:block>
                </fo:flow>
            </fo:page-sequence>
        </fo:root>"#;

    let builder = FoTreeBuilder::new();
    let fo_tree = builder.parse(Cursor::new(fo_xml))?;

    // Layout
    let engine = LayoutEngine::new();
    let area_tree = engine.layout(&fo_tree)?;

    // Render to PDF, with bookmarks, language and metadata
    let renderer = PdfRenderer::new();
    let pdf = renderer.render_with_fo(&area_tree, &fo_tree)?;
    let bytes = pdf.to_bytes()?;

    std::fs::write("output.pdf", bytes)?;
    Ok(())
}
```

### Japanese PDF Example

The font must be registered as `NotoSansJP` with the Rust API, see [I18N_CAPABILITIES.md](I18N_CAPABILITIES.md). The command line cannot embed fonts and prints `?` for these characters.

```xml
<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="NotoSansJP">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
                           page-height="297mm" page-width="210mm">
      <fo:region-body margin="20mm"/>
    </fo:simple-page-master>
  </fo:layout-master-set>

  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="18pt">
        請求書
      </fo:block>
      <fo:block>
        こんにちは、世界！
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>
```

**See:** [I18N_CAPABILITIES.md](I18N_CAPABILITIES.md) for more examples

---

## 📊 Feature Overview

### Supported Features ✅

Many of these have limits, see [LIMITATIONS.md](LIMITATIONS.md).

**Layout:**
- Blocks and inline elements
- Tables (auto & fixed layout)
- Lists
- Multi-column layout
- Headers and footers
- Page breaks and pagination
- Widow/orphan control
- Keep constraints

**Typography:**
- Font embedding (TrueType, with the Rust API)
- Font subsetting
- Multiple languages (CJK, European)
- Text alignment (left, center, right) and indentation
- Line breaking

**Graphics:**
- Background colors
- Borders (solid, dashed, dotted)
- Images (PNG, JPEG)
- Rules (`fo:leader`)

**Output:**
- PDF 1.4 (1.7 with AES-256), SVG, PostScript, plain text
- PNG and JPEG, without text
- Links (internal & external)
- Bookmarks
- Metadata
- Encryption (RC4-128, AES-256)

### Performance

The [root README](../README.md#performance) compares time and memory with Apache FOP 2.12.

---

## 🔧 Development

### Running Tests

```bash
# All tests
cargo test

# Integration tests only
cargo test --test integration

# i18n tests
cargo test i18n_tests

# With output
cargo test -- --nocapture
```

### Building Documentation

```bash
# API documentation
cargo doc --no-deps --open

# This user documentation is in markdown
# View with any markdown reader or on GitHub
```

---

## 📝 Contributing

When adding new features, please update:
1. This documentation (especially LIMITATIONS.md if removing a limitation)
2. Add tests in `tests/integration/`
3. Update TODO.md with progress
4. Add examples if applicable

---

## 📞 Support

For issues, questions, or contributions:
- [GitHub Issues](https://github.com/cool-japan/fop/issues): Report bugs or request features
- Tests: See `tests/integration/` for usage examples
- Documentation: This directory

---

## ✅ Status

**Current Version:** 0.1.4, in development
**i18n Support:** Left-to-right scripts, with an embedded font
**Tests:** 3,315, of which 392 are integration tests
**Quality:** Zero warnings maintained

---

**Last Updated:** 2026-12-30
