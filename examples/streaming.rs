//! Writes a PDF file page by page while the document is laid out.
//!
//! `cargo run --example streaming [PARAGRAPHS] [OUTPUT]`
//!
//! A page is written and forgotten as soon as it is finished, so only the FO tree, the
//! fonts and a few numbers per page stay in memory.

use fop_core::FoTreeBuilder;
use fop_render::{Conversion, PdfRenderer};
use std::fs::File;
use std::io::{BufWriter, Cursor, Write};
use std::path::PathBuf;

fn document(paragraphs: usize) -> String {
    let blocks: String = (1..=paragraphs)
        .map(|n| format!("<fo:block space-before=\"6pt\">Paragraph {n}</fo:block>\n"))
        .collect();
    format!(
        r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
      <fo:region-body margin="1in"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">{blocks}</fo:flow>
  </fo:page-sequence>
</fo:root>"##
    )
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let paragraphs = match arguments.next() {
        Some(count) => count.to_string_lossy().parse()?,
        None => 200,
    };
    let output = arguments.next().map_or_else(
        || std::env::temp_dir().join("fop_streaming.pdf"),
        PathBuf::from,
    );

    let xml = document(paragraphs);
    let fo_tree = FoTreeBuilder::new().parse(Cursor::new(&xml))?;
    let conversion = Conversion::standard();
    let renderer = PdfRenderer::for_conversion(&conversion);
    let file = BufWriter::new(File::create(&output)?);
    let mut sink = renderer.stream(renderer.document(&fo_tree), &fo_tree, file)?;
    conversion.lay_out(&fo_tree, &mut sink)?;
    sink.finish()?.flush()?;
    println!("{paragraphs} paragraph(s) written to {}", output.display());
    Ok(())
}
