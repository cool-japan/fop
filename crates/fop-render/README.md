# fop-render

[![Crates.io](https://img.shields.io/crates/v/fop-render.svg)](https://crates.io/crates/fop-render)
[![Documentation](https://docs.rs/fop-render/badge.svg)](https://docs.rs/fop-render)
[![License](https://img.shields.io/crates/l/fop-render.svg)](LICENSE)

Writes the pages of `fop-layout` as PDF, SVG, PostScript, PNG, JPEG or text.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development; check the output before you use it.** The programming
interface can still change. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md).

## Backends

| Type | Output | Main gaps |
|---|---|---|
| `PdfRenderer` | PDF 1.4 to 1.7 | standard fonts are not embedded; no PDF/X |
| `SvgRenderer` | SVG, as one document per page or one with the pages below each other | fonts are named, not embedded; the viewer needs them |
| `PsRenderer` | PostScript | fonts other than the standard ones are embedded as outlines (type 3) |
| `RasterRenderer` | PNG, JPEG (feature `raster`, on by default) | the standard fonts are drawn with similar ones of the `Engine`, and it is an error if there are none; only a renderer without a `Conversion` takes those of the system |
| `TextRenderer` | plain text | no borders |

Each of them has `convert`, which lays out a document and returns the whole output, and
`stream`, which gives a `PageSink` for `Conversion::lay_out` and writes each page as soon as
it is finished; `finish` ends the output. `OutputFile` gives a file its name when it is
complete.

The library [`fop`](https://github.com/cool-japan/fop) goes from a document to the output in
one call, with stylesheets, limits and events. The command and the bindings use it.

An `Engine` holds the fonts of a program, and makes a `Conversion` for each document.
The layout engine and the renderer (`PdfRenderer::for_conversion`,
`SvgRenderer::for_conversion`, `PsRenderer::for_conversion` or
`RasterRenderer::with_conversion`) get the same one. Text is then measured with the fonts
that are painted, and every glyph has the same place in each format. Renderers made with
`new` have the standard fonts only.

`PdfRenderer::document` returns a `PdfDocument`, the settings of a file with what the
document says about itself; `convert_with` and `stream` take it. It has the title and other
information, the bookmarks, the version and the compression. `PdfDocument::encrypt` encrypts
the whole file with AES-256, AES-128 or RC4. With a level of PDF/A
(`PdfALevel::A2b.into()` for `PdfDocument::set_compliance`), the conversion fails and lists the
reasons if the document cannot conform. PDF/A-1 has no transparency:
`TransparentImages::Flatten` mixes pictures with white, and the default refuses them.
`PdfValidator` checks the structure of a file, and after `with_pdfa` also the rules of ISO 19005
for what this crate can write.

`PdfDocument::accessible` writes tagged PDF, and so do `PdfCompliance::PdfUA1` and the levels A
of PDF/A. `PdfValidator` compares the structure of such a file with its pages, `with_pdfua` adds
the rules of ISO 14289-1, and `PdfValidator::structure` returns the elements with their texts.

The files are written to these rules, but were not checked with
an independent validator.

## Example

```rust
use fop_core::FoTreeBuilder;
use fop_render::PdfRenderer;

fn convert(xsl_fo: &str) -> Result<Vec<u8>, fop_render::FopError> {
    let fo_tree = FoTreeBuilder::new().parse_str(xsl_fo)?;
    PdfRenderer::new().convert(&fo_tree)
}
```

The [examples](https://github.com/cool-japan/fop/tree/master/examples) show the
other formats, output page by page, encryption, and a font from a file.

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
