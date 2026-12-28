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
| `PdfRenderer` | PDF 1.4 to 1.7 | no images from XSL-FO documents; standard fonts are not embedded |
| `SvgRenderer` | SVG; `render_to_svg_pages` gives one document per page, `render_to_svg` one with the pages below each other | fonts are named, not embedded; the viewer needs them |
| `PsRenderer` | PostScript | fonts other than the standard ones are embedded as outlines (type 3) |
| `RasterRenderer` | PNG, JPEG (feature `raster`, on by default) | the standard fonts are drawn with similar ones of the system |
| `TextRenderer` | plain text | no borders |
| `ParallelRenderer` | PDF with several threads | as `PdfRenderer` |
| `pdf::StreamingPdfRenderer` | PDF, page by page | keeps all pages in memory until the end |

`PdfRenderer::render_with_fo` also writes bookmarks, the document language and XMP
metadata, which are in the formatting object tree; `render` does not.

An `Engine` holds the fonts of a program, and makes a `Conversion` for each document.
The layout engine and the renderer (`PdfRenderer::for_conversion`,
`SvgRenderer::for_conversion`, `PsRenderer::for_conversion` or
`RasterRenderer::with_conversion`) get the same one. Text is then measured with the fonts
that are painted, and every glyph has the same place in each format. Renderers made with
`new` are for layouts with the standard fonts only. `PdfDocument::encrypt` encrypts the whole document with
AES-256, AES-128 or RC4. With `PdfCompliance::PdfA1b`, `to_bytes` fails and lists
the reasons if the document does not conform; the result was not checked with an
independent validator. `PdfValidator` checks the structure of a file, not its
conformance to PDF/A.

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
