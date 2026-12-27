# fop-render

[![Crates.io](https://img.shields.io/crates/v/fop-render.svg)](https://crates.io/crates/fop-render)
[![Documentation](https://docs.rs/fop-render/badge.svg)](https://docs.rs/fop-render)
[![License](https://img.shields.io/crates/l/fop-render.svg)](LICENSE)

Writes the areas of `fop-layout` as PDF, SVG, PostScript, PNG, JPEG or text.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development and not ready for real documents.** The
programming interface will change. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md).

## Backends

| Type | Output | Main gaps |
|---|---|---|
| `PdfRenderer` | PDF 1.4 | all text is black Helvetica; no images; no compression; links inside the document are dead |
| `SvgRenderer` | SVG | `render_to_svg` draws all pages over each other; `render_to_svg_pages` gives one file per page |
| `PsRenderer` | PostScript | the page is upside down |
| `RasterRenderer` | PNG, JPEG (feature `raster`, on by default) | text is missing |
| `TextRenderer` | plain text | inline elements run together |
| `ParallelRenderer` | PDF, one thread per page | as `PdfRenderer` |
| `pdf::StreamingPdfRenderer` | PDF, page by page | keeps all pages in memory until the end |

`PdfRenderer::render_with_fo` also writes bookmarks, the document language and XMP
metadata, which are in the formatting object tree; `render` does not.

Not ready for use:

- `with_font_config` and `with_system_fonts` of `PdfRenderer` produce unreadable
  text. `PdfDocument::embed_font` works on its own, with wrong character widths.
- `PdfSecurity` encrypts page contents only. Files with AES-256 cannot be opened.
- `PdfCompliance::PdfA1b` writes metadata, but the file does not conform to PDF/A.
- `PdfValidator` gives warnings for correct files.

## Example

```rust
use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::PdfRenderer;

fn convert(xsl_fo: &str) -> Result<Vec<u8>, fop_render::FopError> {
    let fo_tree = FoTreeBuilder::new().parse_str(xsl_fo)?;
    let area_tree = LayoutEngine::new().layout(&fo_tree)?;
    let pdf = PdfRenderer::new().render_with_fo(&area_tree, &fo_tree)?;
    pdf.to_bytes()
}
```

The [examples](https://github.com/cool-japan/fop/tree/master/examples) show the
other formats, encryption and an embedded font.

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
