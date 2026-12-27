//! Lays out a document page by page with the streaming engine.
//!
//! `cargo run --example streaming [PARAGRAPHS] [OUTPUT]`
//!
//! The streaming engine is a prototype and not used by the `fop` command. It
//! ignores the page masters (every page is A4 with margins of one inch) and
//! static content. Memory use is not bounded: the FO tree and the finished PDF
//! pages stay in memory until the file is written.

use fop_core::FoTreeBuilder;
use fop_layout::layout::StreamingLayoutEngine;
use fop_render::pdf::streaming::StreamingPdfRenderer;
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
    let engine = StreamingLayoutEngine::new();
    let mut renderer = StreamingPdfRenderer::new();
    for page in engine.layout_streaming(&fo_tree) {
        renderer.add_page(&page?)?;
    }

    let pages = renderer.page_count();
    let mut file = BufWriter::new(File::create(&output)?);
    renderer.write_to(&mut file)?;
    file.flush()?;
    println!("{pages} page(s) written to {}", output.display());
    Ok(())
}
