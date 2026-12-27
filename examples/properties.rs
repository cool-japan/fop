//! Shows computed values

use fop_core::{FoNodeData, FoTreeBuilder};

fn main() -> fop_types::Result<()> {
    let content = r#"<fo:block font-size="10pt" color="navy" line-height="1.5">
      <fo:block font-size="1.2em + 2pt" margin-left="5mm" width="50% - 1cm"/>
    </fo:block>"#;
    let tree = FoTreeBuilder::new().parse_str(&document(content))?;
    let blocks = tree
        .iter()
        .filter(|(_, node)| node.data == FoNodeData::Block);
    for (_, block) in blocks {
        println!("fo:block at {}", block.location);
        println!("  font-size:    {}", block.style.font.size);
        println!("  color:        {}", block.style.text.color);
        println!("  line-height:  {:?}", block.style.text.line_height);
        println!("  start-indent: {:?}", block.style.stacking.start_indent);
    }
    for diagnostic in tree.diagnostics.iter() {
        println!("{diagnostic}");
    }
    Ok(())
}

/// A document with this content in its flow
fn document(content: &str) -> String {
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="page">
    <fo:flow flow-name="xsl-region-body">{content}</fo:flow>
  </fo:page-sequence>
</fo:root>"#
    )
}
