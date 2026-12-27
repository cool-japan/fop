//! Shows what shorthands set

use fop_core::{FoNodeData, FoTreeBuilder};

fn main() -> fop_types::Result<()> {
    for attributes in [
        r#"padding="10pt""#,
        r#"padding="10pt 20pt""#,
        r#"padding="10pt 20pt 30pt 40pt""#,
        // The property for one side wins over the one for all sides, wherever it
        // stands.
        r#"padding-left="1pt" padding="5pt""#,
        r#"border="2pt solid red""#,
    ] {
        let content = format!("<fo:block {attributes}/>");
        let tree = FoTreeBuilder::new().parse_str(&document(&content))?;
        println!("{attributes}");
        for (_, node) in tree.iter() {
            if node.data != FoNodeData::Block {
                continue;
            }
            let border = &node.style.border;
            let writing_mode = node.style.language.writing_mode;
            let sides = border.sides.physical(writing_mode);
            let padding = border.padding.physical(writing_mode);
            for (name, (side, padding)) in ["top", "right", "bottom", "left"]
                .into_iter()
                .zip(sides.into_iter().zip(padding))
            {
                println!(
                    "  {name}: padding {}, border {} {:?} {}",
                    padding.length.length, side.width.length.length, side.style, side.color
                );
            }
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
