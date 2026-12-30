# fop-render

[![Crates.io](https://img.shields.io/crates/v/fop-render.svg)](https://crates.io/crates/fop-render)
[![Documentation](https://docs.rs/fop-render/badge.svg)](https://docs.rs/fop-render)
[![License](https://img.shields.io/crates/l/fop-render.svg)](../../LICENSE)

Multi-format rendering backends for the COOLJAPAN FOP ecosystem. Transforms the area tree produced by `fop-layout` into **6 output formats** — PDF, SVG, PostScript, plain text, PNG, and JPEG. A page-by-page and a parallel PDF renderer are included.

**Version:** 0.1.4, in development — **Last Release:** 0.1.3, 2026-12-30

New in 0.1.3:

- Text in embedded fonts is written as glyph IDs, so viewers show it and it can be copied; fonts are subset, and `FontConfig::add_font_data` takes a font from memory.
- AES-256 files open in other PDF readers. Encryption covers all strings and streams of the file.
- `render_with_fo` writes bookmarks and links that lead to the right page, the document language, and XMP metadata; `ParallelRenderer` has it too.
- PDF/UA-1 is refused with an error, because tagged PDF is not implemented.
- PNG images of every kind are drawn. An image in another format than PNG or JPEG is left out with a warning.
- PostScript pages contain the images, and Western European text beyond ASCII is correct.
- API changes: `PdfFont` and `PdfDocument` have new public fields.

## Installation

Add to your `Cargo.toml`:

```toml
[dependencies]
fop-render = "0.1.4"
```

To include PNG/JPEG raster output (enabled by default):

```toml
[dependencies]
fop-render = { version = "0.1.4", features = ["raster"] }
```

To disable raster and keep only vector/text formats:

```toml
[dependencies]
fop-render = { version = "0.1.4", default-features = false }
```

## Supported Output Formats

| Format | Renderer | Feature | Description |
|--------|----------|---------|-------------|
| **PDF 1.4** (1.7 with AES-256) | `PdfRenderer` | always | Embedded fonts, images, links, bookmarks, encryption. The text color is always black |
| **PDF streaming** | `pdf::StreamingPdfRenderer` | always | PDF built from one area tree per page; the PDF itself is held in memory |
| **Parallel PDF** | `ParallelRenderer` | always | Multi-threaded PDF rendering |
| **SVG** | `SvgRenderer` | always | One SVG per page (`render_to_svg_pages`); `render_to_svg` draws all pages on top of each other |
| **PostScript** | `PsRenderer` | always | PS-Adobe-3.0 output; text in the Helvetica family, Western European characters only |
| **Plain Text** | `TextRenderer` | always | The text of the document, with a separator between pages |
| **PNG** (raster) | `RasterRenderer` + `RasterFormat::Png` | `raster` | Page images via SVG→resvg pipeline; text is not drawn |
| **JPEG** (raster) | `RasterRenderer` + `RasterFormat::Jpeg` | `raster` | Page images via SVG→resvg pipeline; text is not drawn |

## Usage Examples

### PDF Output

```rust
use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::PdfRenderer;
use std::io::Cursor;

fn render_pdf() -> Result<(), Box<dyn std::error::Error>> {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4"
            page-width="210mm" page-height="297mm">
            <fo:region-body margin="1in"/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block font-size="14pt">Hello, PDF!</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let fo_tree = FoTreeBuilder::new().parse(Cursor::new(xml))?;
    let area_tree = LayoutEngine::new().layout(&fo_tree)?;

    // `render(&area_tree)` leaves out bookmarks, language and XMP metadata
    let renderer = PdfRenderer::new();
    let pdf_doc = renderer.render_with_fo(&area_tree, &fo_tree)?;
    let bytes = pdf_doc.to_bytes()?;

    std::fs::write("output.pdf", &bytes)?;
    Ok(())
}
```

### SVG Output

```rust
use fop_render::SvgRenderer;

fn render_svg(area_tree: &fop_layout::AreaTree) -> Result<(), Box<dyn std::error::Error>> {
    let renderer = SvgRenderer::new();
    let svg = renderer.render_to_svg(area_tree)?;

    std::fs::write("output.svg", svg)?;
    Ok(())
}
```

### PostScript Output

```rust
use fop_render::PsRenderer;

fn render_ps(area_tree: &fop_layout::AreaTree) -> Result<(), Box<dyn std::error::Error>> {
    let renderer = PsRenderer::new();
    let ps = renderer.render_to_ps(area_tree)?;

    std::fs::write("output.ps", ps)?;
    Ok(())
}
```

### Plain Text Output

```rust
use fop_render::TextRenderer;

fn render_text(area_tree: &fop_layout::AreaTree) -> Result<(), Box<dyn std::error::Error>> {
    let renderer = TextRenderer::new();
    let text = renderer.render_to_text(area_tree)?;

    std::fs::write("output.txt", text)?;
    Ok(())
}
```

### Streaming PDF (Large Documents)

```rust
use fop_layout::layout::StreamingLayoutEngine;
use fop_render::pdf::StreamingPdfRenderer;
use std::fs::File;

fn render_streaming(fo_tree: &fop_core::FoArena) -> Result<(), Box<dyn std::error::Error>> {
    let mut renderer = StreamingPdfRenderer::new();
    for page in StreamingLayoutEngine::new().layout_streaming(fo_tree) {
        renderer.add_page(&page?)?;
    }
    renderer.write_to(&mut File::create("large_output.pdf")?)?;
    Ok(())
}
```

`StreamingLayoutEngine` takes the page size from its `StreamingConfig` (default A4), not from `fo:simple-page-master`. `StreamingPdfRenderer` writes no embedded fonts, links, or bookmarks.

### Raster Output (PNG / JPEG)

Requires the `raster` feature (enabled by default).

```rust
use fop_render::{RasterRenderer, RasterFormat};

fn render_png(area_tree: &fop_layout::AreaTree) -> Result<(), Box<dyn std::error::Error>> {
    let renderer = RasterRenderer::new(150); // resolution in DPI
    let pages = renderer.render_to_raster(area_tree, RasterFormat::Png)?;

    for (i, page_bytes) in pages.iter().enumerate() {
        std::fs::write(format!("page_{}.png", i + 1), page_bytes)?;
    }
    Ok(())
}
```

## Feature Flags

| Feature | Default | Description |
|---------|---------|-------------|
| `raster` | **yes** | PNG/JPEG raster output — enables `resvg`, `usvg`, `tiny-skia`, `jpeg-encoder` |

## Architecture

**Total: 19,068 lines across 28 files**

| File | Lines | Description |
|------|------:|-------------|
| `pdf/document/mod.rs` | 1,610 | `PdfDocument` core object model |
| `svg/mod.rs` | 1,379 | SVG renderer |
| `pdf/graphics.rs` | 1,248 | PDF content stream operations |
| `ps/mod.rs` | 1,586 | PostScript renderer |
| `pdf/security.rs` | 1,341 | RC4/AES encryption |
| `pdf/validator.rs` | 1,059 | PDF structural validation |
| `pdf/writer.rs` | 1,063 | `PdfRenderer` — area tree → PDF conversion |
| `pdf/font.rs` | 1,328 | Font embedding & subsetting |
| `pdf/image.rs` | 564 | PDF image XObject |
| `pdf/streaming.rs` | 706 | Streaming PDF renderer |
| `text/mod.rs` | 593 | Plain text renderer |
| `pdf/document/page.rs` | 751 | PDF page helpers |
| `pdf/outline.rs` | 498 | Bookmarks / outlines |
| `raster/mod.rs` | 509 | PNG/JPEG raster via SVG→resvg |
| `pdf/compliance.rs` | 659 | PDF/A compliance, XMP metadata |
| `image.rs` | 481 | Image format detection |
| `pdf/font_config.rs` | 414 | System font discovery |
| `pdf/cidfont.rs` | 360 | CIDFont for CJK/Unicode |
| `lib.rs` | 298 | Public API surface |
| `parallel.rs` | 423 | Multi-threaded PDF rendering |
| `pdf/document/gradient.rs` | 205 | Gradient support |
| `pdf/document/types.rs` | 188 | Type definitions |
| `pdf/document/outline.rs` | 180 | Outline serialization |
| `pdf/document/encrypt.rs` | 336 | Encryption of strings and streams |
| `pdf/font_subset.rs` | 251 | Font subsetting with `subsetter` |
| `pdf/simple.rs` | 859 | `SimpleDocumentBuilder` for documents without an area tree |
| `pdf/win_ansi.rs` | 147 | WinAnsi encoding of text in the standard fonts |
| `pdf/mod.rs` | 32 | Module re-exports |

## Public API

### Renderers

| Struct | Purpose |
|--------|---------|
| `PdfRenderer` | Full-featured PDF 1.4 generation |
| `SvgRenderer` | SVG vector output |
| `PsRenderer` | PostScript (PS-Adobe-3.0) output |
| `TextRenderer` | Plain text extraction |
| `RasterRenderer` | PNG/JPEG raster output (behind `raster` feature) |
| `pdf::StreamingPdfRenderer` | PDF from one area tree per page |
| `ParallelRenderer` | Multi-threaded PDF rendering |

### Document Types

`PdfDocument`, `SvgDocument`, `SvgGraphics`, `PsDocument`, `PdfGraphics`, `RasterFormat`

### PDF Features

`PdfSecurity`, `PdfPermissions`, `EncryptionAlgorithm`, `EncryptionDict`, `PdfCompliance`, `PdfValidator`, `ValidationResult`, `FontConfig`

To encrypt a document, create a file ID with `pdf::security::random_file_id()`, pass it to `PdfSecurity::compute_encryption_dict`, and give both to `PdfDocument::set_encryption`. `PdfSecurity::new` selects RC4-128, `PdfSecurity::new_aes256` selects AES-256.

`PdfCompliance::PdfA1b` writes the PDF/A identification and an sRGB output intent. It cannot be combined with encryption, and it does not embed the standard fonts, which PDF/A requires.

### Image Support

PNG (all color types and bit depths; transparent parts become white) and JPEG: `ImageFormat`, `ImageInfo`, `ImagePlacement`

## Generated PDF Structure

```
%PDF-1.4
1 0 obj  << /Type /Catalog /Pages 2 0 R >>
2 0 obj  << /Type /Pages /Kids [...] /Count N >>
3 0 obj  << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>
4 0 obj  << /Type /Page /Parent 2 0 R /Contents 5 0 R >>
5 0 obj  << /Length ... >> stream ... endstream
...
xref
trailer
%%EOF
```

## Tests

553 tests covering:

- PDF document structure (catalog, page tree)
- PDF serialization and cross-reference table
- Text rendering with font selection
- Graphics operations (lines, rectangles, colors)
- Image format detection (PNG, JPEG)
- Image dimension extraction from file headers
- Aspect ratio calculation and placement
- SVG, PostScript, plain text output
- Encryption (RC4, AES)
- PDF structural validation

## Dependencies

### Required

| Crate | Version | Purpose |
|-------|---------|---------|
| `fop-types` | workspace | FO type definitions |
| `fop-layout` | workspace | Area tree input |
| `fop-core` | workspace | Core parsing / tree building |
| `thiserror` | 2.0 | Error derive macro |
| `log` | 0.4 | Logging facade |
| `oxiarc-png` | 0.4.2 | PNG decoding and encoding (used under the name `png`) |
| `jpeg-decoder` | 0.3 | JPEG decoding |
| `oxiarc-deflate` | 0.4.2 | Deflate compression |
| `ttf-parser` | 0.25 | TrueType/OpenType font parsing |
| `subsetter` | 0.2.6 | Font subsetting |
| `aes` | 0.9 | AES encryption |
| `cbc` | 0.2 | CBC block cipher mode |
| `sha2` | 0.11 | SHA-256/384/512 hashing (AES-256 key) |
| `md-5` | 0.11 | MD5 hashing (PDF encryption) |
| `getrandom` | 0.4 | Random keys, passwords, and file IDs |

### Optional (raster feature)

| Crate | Version | Purpose |
|-------|---------|---------|
| `resvg` | 0.51 | SVG rendering to raster |
| `usvg` | 0.51 | SVG tree simplification |
| `tiny-skia` | 0.12 | 2D rasterization backend |
| `jpeg-encoder` | 0.7 | JPEG encoding |

## Related Crates

| Crate | Description |
|-------|-------------|
| [`fop-types`](https://crates.io/crates/fop-types) | Core types (lengths, colors, geometry, font metrics) |
| [`fop-core`](https://crates.io/crates/fop-core) | XML parsing and FO tree construction |
| [`fop-layout`](https://crates.io/crates/fop-layout) | Layout engine — FO tree → area tree |
| [`fop-cli`](https://crates.io/crates/fop-cli) | Command-line interface |
| [`fop-pdf-renderer`](https://crates.io/crates/fop-pdf-renderer) | PDF reader: page images and text extraction |

## License

Apache-2.0

## Author

COOLJAPAN OU (Team KitaSan)

Copyright 2024-2026 COOLJAPAN OU
