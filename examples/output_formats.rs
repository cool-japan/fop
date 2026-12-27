//! Renders one area tree as PDF, SVG, PostScript and plain text.
//!
//! `cargo run --example output_formats [DIRECTORY]`; the default is the
//! directory for temporary files.
//!
//! The backends do not support the same features yet; `docs/LIMITATIONS.md`
//! lists the differences.

use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::{PdfRenderer, PsRenderer, SvgRenderer, TextRenderer};
use std::io::Cursor;
use std::path::PathBuf;

const DOCUMENT: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A5" page-width="148mm" page-height="210mm"
                           margin="15mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A5">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="18pt">One document, four formats</fo:block>
      <fo:block font-size="11pt" space-before="8pt" background-color="#eeeeee"
                border="0.5pt solid #336699">
        A block with a background and a border.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directory = std::env::args_os()
        .nth(1)
        .map_or_else(std::env::temp_dir, PathBuf::from);

    let fo_tree = FoTreeBuilder::new().parse(Cursor::new(DOCUMENT))?;
    let area_tree = LayoutEngine::new().layout(&fo_tree)?;

    // An SVG file has one page; `render_to_svg_pages` returns one per page.
    let svg = SvgRenderer::new().render_to_svg_pages(&area_tree)?;
    let outputs = [
        ("pdf", PdfRenderer::new().render(&area_tree)?.to_bytes()?),
        ("svg", svg.concat().into_bytes()),
        (
            "ps",
            PsRenderer::new().render_to_ps(&area_tree)?.into_bytes(),
        ),
        (
            "txt",
            TextRenderer::new().render_to_text(&area_tree)?.into_bytes(),
        ),
    ];
    for (extension, bytes) in outputs {
        let path = directory.join(format!("fop_formats.{extension}"));
        std::fs::write(&path, &bytes)?;
        println!("{:>6} bytes  {}", bytes.len(), path.display());
    }
    Ok(())
}
