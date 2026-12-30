//! Shows how objects in the wrong place are reported

use fop_core::FoTreeBuilder;

fn main() -> fop_types::Result<()> {
    for content in [
        "<fo:block>text <fo:inline>and more</fo:inline></fo:block>",
        "<fo:inline>not in a block</fo:inline>",
        "<fo:table><fo:table-row/></fo:table>",
        "<fo:list-block><fo:block>an item is missing</fo:block></fo:list-block>",
    ] {
        println!("{content}");
        let tree = FoTreeBuilder::new().parse_str(&document(content))?;
        for diagnostic in tree.diagnostics.iter() {
            println!("  {diagnostic}");
        }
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
