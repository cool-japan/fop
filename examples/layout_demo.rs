//! Lists the areas of every page of a document.
//!
//! `cargo run --example layout_demo`

use fop_core::FoTreeBuilder;
use fop_layout::area::page::{PageArea, PageNode, PageNodeKind, PageSink};
use fop_layout::area::page_text;
use fop_render::Conversion;

const DOCUMENT: &str = r##"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
            <fo:region-body margin="1in"/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block font-size="16pt" color="blue">
                First block - larger blue text
            </fo:block>
            <fo:block font-size="12pt" color="black">
                Second block - normal text
            </fo:block>
            <fo:block font-size="10pt" color="#808080">
                Third block - smaller gray text
            </fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"##;

/// Gets each page as soon as it is finished.
struct Listing;

impl PageSink for Listing {
    fn page(&mut self, page: PageArea) -> fop_types::Result<()> {
        let (width, height) = page.size;
        println!("Page {}: {} x {} pt", page.index + 1, pt(width), pt(height));
        for node in &page.nodes {
            show(node);
        }
        Ok(())
    }

    /// Lines with references to later pages come when these are known.
    fn late(&mut self, page: u32, _: u32, nodes: Vec<PageNode>) -> fop_types::Result<()> {
        println!("Later for page {}:", page + 1);
        nodes.iter().for_each(show);
        Ok(())
    }
}

fn pt(millipoints: i32) -> f64 {
    f64::from(millipoints) / 1000.0
}

fn show(node: &PageNode) {
    let [x, y, width, height] = node.rect.map(pt);
    let what = match &node.kind {
        PageNodeKind::Viewport { .. } => "Region".to_string(),
        PageNodeKind::Block(_) => "Block".to_string(),
        PageNodeKind::Line { .. } => "Line".to_string(),
        PageNodeKind::Text(run) => {
            let style = &run.style;
            let (size, color) = (style.font.size, style.text.color);
            format!("Text {:?}, {size}, {color}", page_text(&run.line))
        }
        other => format!("{other:?}"),
    };
    println!("  x {x:8.2}  y {y:8.2}  {width:7.2} x {height:6.2}  {what}");
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let fo_tree = FoTreeBuilder::new().parse_str(DOCUMENT)?;
    println!("{} nodes in the FO tree", fo_tree.len());
    Conversion::standard().lay_out(&fo_tree, &mut Listing)?;
    Ok(())
}
