//! Font and paragraph properties set on any ancestor reach the output
//! (XSL-FO 1.1 section 5.1.4)

use crate::process_fo_document_format;
use crate::support::pipeline::{run, standard_pdf, text_runs};
use crate::support::probe::{Probe, Word};

const SET: &str = r##"font-size="20pt" line-height="30pt" color="#336699" font-family="Courier" font-weight="bold" text-align="end""##;

/// A document whose object `place` has the attributes `set` and contains two
/// blocks, one with an inline
fn document(place: &str, set: &str) -> String {
    let at = |name: &str| if name == place { set } else { "" };
    let text = "<fo:block><fo:block>nested</fo:block></fo:block><fo:block><fo:inline>inline</fo:inline></fo:block>";
    let content = match place {
        "table" | "table-row" | "table-cell" => format!(
            r#"<fo:table table-layout="fixed" width="100%" {}><fo:table-body><fo:table-row {}><fo:table-cell {}><fo:block>{text}</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
            at("table"),
            at("table-row"),
            at("table-cell")
        ),
        "list-block" | "list-item-body" => format!(
            r#"<fo:list-block {}><fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block/></fo:list-item-label><fo:list-item-body start-indent="body-start()" {}>{text}</fo:list-item-body></fo:list-item></fo:list-block>"#,
            at("list-block"),
            at("list-item-body")
        ),
        "block" | "wrapper" => format!("<fo:{place} {set}>{text}</fo:{place}>"),
        _ => text.to_string(),
    };
    page(&content, at("root"), at("page-sequence"), at("flow"))
}

/// A document of one page with the attributes of its outer objects
fn page(content: &str, root: &str, page_sequence: &str, flow: &str) -> String {
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" {root}><fo:layout-master-set><fo:simple-page-master master-name="m" page-width="400pt" page-height="600pt"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m" {page_sequence}><fo:flow flow-name="xsl-region-body" {flow}>{content}</fo:flow></fo:page-sequence></fo:root>"#
    )
}

const PLACES: [&str; 10] = [
    "root",
    "page-sequence",
    "flow",
    "block",
    "wrapper",
    "table",
    "table-row",
    "table-cell",
    "list-block",
    "list-item-body",
];

#[test]
fn inherited_sizes_and_alignment_reach_the_pdf() {
    for place in PLACES {
        let probe = Probe::load(&standard_pdf(&document(place, SET))).expect("test: a PDF file");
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
        let svg = process_fo_document_format(&document(place, SET), "svg").expect("test: SVG");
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

/// Colour, family, weight and style decide the face and the fill colour of the
/// text in the content stream.
#[test]
fn inherited_colours_and_faces_reach_the_pdf() {
    let cases = [
        (r#"font-weight="bold""#, "Courier-Bold"),
        (r#"font-weight="700""#, "Courier-Bold"),
        (r#"font-style="italic""#, "Courier-Oblique"),
        (
            r#"font-weight="bold" font-style="oblique""#,
            "Courier-BoldOblique",
        ),
        ("", "Courier"),
    ];
    // #336699
    let colour = [0.2, 0.4, 0.6];
    for place in PLACES {
        for (face, font) in cases {
            let set = format!(r##"color="#336699" font-family="Courier" {face}"##);
            let runs = text_runs(&standard_pdf(&document(place, &set)));
            for text in ["nested", "inline"] {
                let run = run(&runs, text);
                assert_eq!(run.font, font, "{place} {face}: {text}");
                let near = |(a, b): (f64, f64)| (a - b).abs() < 0.001;
                assert!(
                    run.fill.into_iter().zip(colour).all(near),
                    "{place} {face}: {text} is {:?}",
                    run.fill
                );
            }
        }
    }
}

/// The nearest ancestor wins, property by property.
#[test]
fn nested_settings_are_combined_in_the_pdf() {
    let fo = page(
        r#"<fo:block font-weight="bold">
             <fo:block color="blue">blue</fo:block>
             <fo:block font-style="italic" font-weight="normal">slanted</fo:block>
             <fo:wrapper font-family="Courier"><fo:block>typed</fo:block></fo:wrapper>
             <fo:block>plain</fo:block>
           </fo:block>"#,
        r#"font-family="'Times New Roman', serif""#,
        "",
        r#"color="red""#,
    );
    let runs = text_runs(&standard_pdf(&fo));
    let (red, blue) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
    for (text, font, fill) in [
        ("blue", "Times-Bold", blue),
        ("slanted", "Times-Italic", red),
        ("typed", "Courier-Bold", red),
        ("plain", "Times-Bold", red),
    ] {
        let run = run(&runs, text);
        assert_eq!((run.font.as_str(), run.fill), (font, fill), "{text}");
    }
}

/// Lines are measured with the face that is painted, so text at the end edge
/// ends there. The names are lists, synonyms and names with spaces.
#[test]
fn lines_are_measured_with_the_painted_face() {
    for (family, face, font) in [
        ("Unknown, 'Times New Roman'", "", "Times-Roman"),
        ("Arial", r#"font-weight="bold""#, "Helvetica-Bold"),
        ("'Courier New'", r#"font-style="italic""#, "Courier-Oblique"),
        (
            "serif",
            r#"font-weight="900" font-style="italic""#,
            "Times-BoldItalic",
        ),
    ] {
        let block = r#"<fo:block text-align="end">Wide millimetres</fo:block>"#;
        let root = format!(r#"font-family="{family}" font-size="20pt" {face}"#);
        let runs = text_runs(&standard_pdf(&page(block, &root, "", "")));
        let run = run(&runs, "Wide");
        assert_eq!(run.font, font, "{family}");
        let end = run.glyphs.last().expect("test: glyphs").end.0;
        assert!((end - 400.0).abs() < 0.02, "{family}: {end}");
    }
}
