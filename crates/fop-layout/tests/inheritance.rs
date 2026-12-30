//! Properties set on any ancestor reach the text of nested blocks and inlines
//! (XSL-FO 1.1 section 5.1.4), from XML to areas

mod support;

use fop_core::{FoTree, FoTreeBuilder};
use fop_types::{Color, Length};
use support::{Job, Pages};

/// What the ancestor sets
const SET: &str = r#"font-size="20pt" line-height="30pt" color="red" font-family="Courier" font-weight="bold" font-style="italic" text-align="end""#;

/// The same with values that depend on the place where they are set
const RELATIVE: &str = r#"font-size="2em - 4pt" line-height="1.5em" color="red" font-family="Courier" font-weight="bolder" font-style="italic" text-align="end""#;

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

fn parsed(document: &str) -> FoTree {
    let tree = FoTreeBuilder::new().parse_str(document);
    tree.expect("test: a document")
}

/// Check a text: its font and colour, the height of its line, and its alignment.
fn check(pages: &Pages, text: &str, place: &str) {
    let text = pages.text(text);
    let font = &text.style.font;
    assert_eq!(font.size, Length::from_pt(20.0), "{place}");
    assert_eq!(font.family[0].as_str(), "Courier", "{place}");
    let italic = fop_core::style::FontStyle::Italic;
    assert_eq!((font.weight, font.style), (700, italic), "{place}");
    assert_eq!(text.style.text.color, Color::RED, "{place}");
    assert_eq!(text.line[1], 30_000, "{place}");
    // Six letters of Courier are 72pt wide, and end at the right edge of the page.
    assert_eq!((text.x, text.width()), (328_000, 72_000), "{place}");
}

#[test]
fn properties_of_every_ancestor_reach_the_text() {
    for place in PLACES {
        for set in [SET, RELATIVE] {
            // `bolder` than normal is bold, and the initial font size is 12pt.
            let fo_tree = parsed(&document(place, set));
            assert!(fo_tree.diagnostics.is_empty(), "{:?}", fo_tree.diagnostics);
            let pages = Job::standard().layout(&fo_tree);
            assert_eq!(pages.pages.len(), 1);
            check(&pages, "nested", place);
            check(&pages, "inline", place);
        }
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
    let pages = Job::standard().layout(&parsed(&document));
    let found = |text: &str| {
        let style = pages.text(text).style;
        let family = style.font.family[0].as_str().to_string();
        (
            style.text.color,
            style.font.size.to_pt(),
            style.font.weight,
            family,
        )
    };
    let courier = || "Courier".to_string();
    assert_eq!(found("nested"), (Color::BLUE, 10.0, 700, courier()));
    // `green` is #008000, and 150% refer to the size of the flow.
    let green = Color::rgb(0, 128, 0);
    assert_eq!(found("inline"), (green, 15.0, 400, courier()));
}
