//! Font and paragraph properties set on any ancestor reach the output
//! (XSL-FO 1.1 section 5.1.4)

use crate::process_fo_document_format;
use crate::support::pipeline::standard_pdf;
use crate::support::probe::{Probe, Word};

const SET: &str = r##"font-size="20pt" line-height="30pt" color="#336699" font-family="Courier" font-weight="bold" text-align="end""##;

/// A document whose object `place` has the attributes of [`SET`] and contains two
/// blocks, one with an inline
fn document(place: &str) -> String {
    let at = |name: &str| if name == place { SET } else { "" };
    let text = "<fo:block><fo:block>nested</fo:block></fo:block><fo:block><fo:inline>inline</fo:inline></fo:block>";
    let content = match place {
        "table-cell" => format!(
            r#"<fo:table table-layout="fixed" width="100%"><fo:table-body><fo:table-row><fo:table-cell {SET}><fo:block>{text}</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
        ),
        "list-block" => format!(
            r#"<fo:list-block {SET}><fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block/></fo:list-item-label><fo:list-item-body start-indent="body-start()">{text}</fo:list-item-body></fo:list-item></fo:list-block>"#
        ),
        "block" | "wrapper" => format!("<fo:{place} {SET}>{text}</fo:{place}>"),
        _ => text.to_string(),
    };
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" {}><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="400pt" page-height="600pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m" {}><fo:flow flow-name="xsl-region-body" {}>{content}</fo:flow></fo:page-sequence></fo:root>"#,
        at("root"),
        at("page-sequence"),
        at("flow")
    )
}

const PLACES: [&str; 7] = [
    "root",
    "page-sequence",
    "flow",
    "block",
    "wrapper",
    "table-cell",
    "list-block",
];

#[test]
fn inherited_sizes_and_alignment_reach_the_pdf() {
    for place in PLACES {
        let probe = Probe::load(&standard_pdf(&document(place))).expect("test: a PDF file");
        assert_eq!(probe.pages.len(), 1);
        let word = |text: &str| -> &Word {
            let mut words = probe.pages[0].words.iter();
            words
                .find(|word| word.text == text)
                .unwrap_or_else(|| panic!("{place}: no {text}"))
        };
        let (nested, inline) = (word("nested"), word("inline"));
        assert_eq!((nested.size, inline.size), (20.0, 20.0), "{place}");
        // Six letters of Courier, 0.6em wide, end at the right margin.
        assert!((nested.x0 - 328.0).abs() < 0.01, "{place}: {}", nested.x0);
        let distance = inline.baseline - nested.baseline;
        assert!((distance - 30.0).abs() < 0.01, "{place}: {distance}");
    }
}

#[test]
fn inherited_colours_and_fonts_reach_the_svg_output() {
    for place in PLACES {
        let svg = process_fo_document_format(&document(place), "svg").expect("test: SVG");
        let svg = String::from_utf8(svg).expect("test: UTF-8");
        for text in ["nested", "inline"] {
            let line = svg.lines().find(|line| line.contains(text));
            let line = line.unwrap_or_else(|| panic!("{place}: no {text}"));
            for expected in ["#336699", "Courier", "700", "20"] {
                assert!(line.contains(expected), "{place}: {expected} in {line}");
            }
        }
    }
}
