//! Converts an XSL-FO document to PDF.
//!
//! `cargo run --example hello_pdf [OUTPUT]`; the default output is
//! `hello_fop.pdf` in the directory for temporary files.

use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::PdfRenderer;
use std::io::Cursor;
use std::path::PathBuf;

const DOCUMENT: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm"
                           margin="20mm 25mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="24pt">Hello, World!</fo:block>
      <fo:block font-size="12pt" space-before="12pt">
        Parsed from XSL-FO, laid out and written as PDF.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args_os()
        .nth(1)
        .map_or_else(|| std::env::temp_dir().join("hello_fop.pdf"), PathBuf::from);

    // XML -> FO tree -> positioned areas -> PDF
    let fo_tree = FoTreeBuilder::new().parse(Cursor::new(DOCUMENT))?;
    let area_tree = LayoutEngine::new().layout(&fo_tree)?;
    let pdf = PdfRenderer::new().render_with_fo(&area_tree, &fo_tree)?;

    std::fs::write(&output, pdf.to_bytes()?)?;
    println!(
        "{} page(s) written to {}",
        pdf.pages.len(),
        output.display()
    );
    Ok(())
}
