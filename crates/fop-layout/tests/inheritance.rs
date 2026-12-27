//! Properties set on any ancestor reach the text of nested blocks and inlines
//! (XSL-FO 1.1 section 5.1.4), from XML to areas

use fop_core::FoTreeBuilder;
use fop_layout::layout::{StreamingLayoutEngine, TextAlign};
use fop_layout::{AreaTree, AreaType, LayoutEngine};
use fop_types::{Color, Length};

/// What the ancestor sets
const SET: &str = r#"font-size="20pt" line-height="30pt" color="red" font-family="Courier" font-weight="bold" font-style="italic" text-align="end""#;

/// The same with values that depend on the place where they are set
const RELATIVE: &str = r#"font-size="2em" line-height="1.5em" color="red" font-family="Courier" font-weight="bolder" font-style="italic" text-align="end""#;

/// A document with two lines of text, one of them in an inline, below `place`,
/// which has the attributes `set`
fn document(place: &str, set: &str) -> String {
    let at = |name: &str| if name == place { set } else { "" };
    let text = "<fo:block><fo:block>nested</fo:block></fo:block><fo:block><fo:block><fo:inline><fo:inline>inline</fo:inline></fo:inline></fo:block></fo:block>";
    let content = match place {
        "table" | "table-body" | "table-row" | "table-cell" => format!(
            r#"<fo:table table-layout="fixed" width="100%" {}><fo:table-body {}><fo:table-row {}><fo:table-cell {}>{text}</fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
            at("table"),
            at("table-body"),
            at("table-row"),
            at("table-cell")
        ),
        "list-block" | "list-item" | "list-item-body" => format!(
            r#"<fo:list-block provisional-distance-between-starts="0pt" provisional-label-separation="0pt" {}><fo:list-item {}><fo:list-item-label end-indent="label-end()"><fo:block/></fo:list-item-label><fo:list-item-body start-indent="body-start()" {}>{text}</fo:list-item-body></fo:list-item></fo:list-block>"#,
            at("list-block"),
            at("list-item"),
            at("list-item-body")
        ),
        "block" | "block-container" | "wrapper" => {
            format!("<fo:{place} {set}>{text}</fo:{place}>")
        }
        _ => text.to_string(),
    };
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" {}><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="400pt" page-height="600pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m" {}><fo:flow flow-name="xsl-region-body" {}>{content}</fo:flow></fo:page-sequence></fo:root>"#,
        at("root"),
        at("page-sequence"),
        at("flow")
    )
}

/// Every object that can have these properties and contain blocks
const PLACES: [&str; 13] = [
    "root",
    "page-sequence",
    "flow",
    "block",
    "block-container",
    "wrapper",
    "table",
    "table-body",
    "table-row",
    "table-cell",
    "list-block",
    "list-item",
    "list-item-body",
];

/// Check the areas of a text: its font and colour, the height of its line, and
/// its alignment.
fn check(tree: &AreaTree, text: &str, place: &str) {
    let mut found = 0;
    for (_, node) in tree.iter() {
        if node.area.text_content() != Some(text) {
            continue;
        }
        found += 1;
        let area = &node.area;
        let traits = &area.traits;
        assert_eq!(area.area_type, AreaType::Text);
        assert_eq!(traits.font_size, Some(Length::from_pt(20.0)), "{place}");
        assert_eq!(traits.line_height, Some(Length::from_pt(30.0)), "{place}");
        assert_eq!(traits.color, Some(Color::RED), "{place}");
        assert_eq!(traits.font_family.as_deref(), Some("Courier"), "{place}");
        assert_eq!(traits.font_weight, Some(700), "{place}");
        let italic = fop_layout::area::FontStyle::Italic;
        assert_eq!(traits.font_style, Some(italic), "{place}");
        assert_eq!(traits.text_align, Some(TextAlign::Right), "{place}");
        // Six letters of Courier are 72pt wide. The engine does not align lines
        // of inlines yet, only text in the block itself.
        if text == "nested" {
            assert_eq!(area.geometry.width, Length::from_pt(72.0), "{place}");
            assert_eq!(right_edge(tree, node), Length::from_pt(400.0), "{place}");
        }
        let block = node.parent.and_then(|id| tree.get(id));
        let line = block.expect("test: a parent").area.geometry.height;
        assert_eq!(line, Length::from_pt(30.0), "{place}");
    }
    assert_eq!(found, 1, "{place}: {text}");
}

/// The distance of the right edge of an area from the left of the page
fn right_edge(tree: &AreaTree, node: &fop_layout::area::AreaNode) -> Length {
    let mut edge = node.area.geometry.x + node.area.geometry.width;
    let mut parent = node.parent;
    while let Some(node) = parent.and_then(|id| tree.get(id)) {
        edge += node.area.geometry.x;
        parent = node.parent;
    }
    edge
}

#[test]
fn properties_of_every_ancestor_reach_the_text() {
    for place in PLACES {
        for set in [SET, RELATIVE] {
            // `bolder` than normal is bold, and the initial font size is 12pt.
            let document = document(place, set).replace(r#""2em""#, r#""20pt""#);
            let fo_tree = FoTreeBuilder::new()
                .parse_str(&document)
                .expect("test: a document");
            assert!(fo_tree.diagnostics.is_empty(), "{:?}", fo_tree.diagnostics);
            let tree = LayoutEngine::new().layout(&fo_tree).expect("test: layout");
            check(&tree, "nested", place);
            check(&tree, "inline", place);
        }
    }
}

/// The streaming engine has the same inputs. Text in inlines, tables and most
/// containers is not laid out by it.
#[test]
fn properties_reach_the_text_of_the_streaming_engine() {
    for place in ["root", "page-sequence", "flow", "block", "wrapper"] {
        let fo_tree = FoTreeBuilder::new()
            .parse_str(&document(place, SET))
            .expect("test: a document");
        let pages: Vec<AreaTree> = StreamingLayoutEngine::new()
            .layout_streaming(&fo_tree)
            .collect::<fop_types::Result<_>>()
            .expect("test: layout");
        assert_eq!(pages.len(), 1);
        let nested = pages[0]
            .iter()
            .find(|(_, node)| node.area.text_content() == Some("nested"));
        let (_, nested) = nested.unwrap_or_else(|| panic!("{place}: no text"));
        let traits = &nested.area.traits;
        assert_eq!(traits.font_size, Some(Length::from_pt(20.0)), "{place}");
        assert_eq!(traits.color, Some(Color::RED), "{place}");
        assert_eq!(traits.font_family.as_deref(), Some("Courier"), "{place}");
        assert_eq!(traits.font_weight, Some(700), "{place}");
        assert_eq!(traits.text_align, Some(TextAlign::Right), "{place}");
        assert_eq!(traits.line_height, Some(Length::from_pt(30.0)), "{place}");
    }
}

/// The nearest ancestor that sets a property counts, whatever is between.
#[test]
fn the_nearest_ancestor_counts() {
    let document = document("root", SET)
        .replace(
            "<fo:flow ",
            r#"<fo:flow color="blue" font-size="10pt" text-align="center" "#,
        )
        .replace(
            "<fo:inline><fo:inline>",
            r#"<fo:inline color="green" font-size="150%" font-weight="normal"><fo:inline>"#,
        );
    let fo_tree = FoTreeBuilder::new()
        .parse_str(&document)
        .expect("test: a document");
    let tree = LayoutEngine::new().layout(&fo_tree).expect("test: layout");
    let traits = |text: &str| {
        let area = tree
            .iter()
            .map(|(_, node)| &node.area)
            .find(|area| area.text_content() == Some(text))
            .expect("test: the text");
        let traits = &area.traits;
        (
            traits.color,
            traits.font_size.map(Length::to_pt),
            traits.font_weight,
            traits.font_family.clone(),
        )
    };
    let courier = Some("Courier".to_string());
    let nested = (Some(Color::BLUE), Some(10.0), Some(700), courier.clone());
    assert_eq!(traits("nested"), nested);
    // `green` is #008000, and 150% refer to the size of the flow.
    let green = Some(Color::rgb(0, 128, 0));
    assert_eq!(traits("inline"), (green, Some(15.0), Some(400), courier));
}
