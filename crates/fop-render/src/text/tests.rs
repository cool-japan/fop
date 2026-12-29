//! The text of whole documents, and how it is arranged

use super::*;
use crate::sheet::{pages, picture, placed, words, Sheet};

fn document(content: &str) -> FoTree {
    placed((210.0, 297.0), content)
}

fn block(content: &str) -> String {
    format!("<fo:block>{content}</fo:block>")
}

fn converted(renderer: &TextRenderer, document: &FoTree) -> String {
    renderer.convert(document).expect("test: text")
}

#[test]
fn test_text_renderer_creation() {
    let renderer = TextRenderer::new();
    assert!(renderer.use_form_feed);
}

#[test]
fn test_text_renderer_no_form_feed() {
    let renderer = TextRenderer::with_page_separator(false);
    assert!(!renderer.use_form_feed);
}

#[test]
fn test_text_renderer_default() {
    let renderer = TextRenderer::default();
    assert!(renderer.use_form_feed);
}

#[test]
fn test_simple_text_extraction() {
    let document = document(&block("Hello World"));
    assert_eq!(converted(&TextRenderer::new(), &document), "Hello World\n");
    let extracted = TextRenderer::new().extract(&document);
    assert_eq!(extracted.expect("test: text"), "Hello World\n");
}

#[test]
fn test_multiple_lines() {
    let document = document(&(block("First line") + &block("Second line")));
    let result = converted(&TextRenderer::new(), &document);
    assert_eq!(result, "First line\nSecond line\n");
}

/// Inlines do not change the order of a text or take spaces out of it (XSL-FO 1.1, 6.6.7;
/// UAX #9 orders the display only).
#[test]
fn lines_from_right_to_left_are_in_reading_order() {
    // The standard fonts have no such letters, but the boxes for them have places too.
    let renderer = TextRenderer::new();
    for mode in ["rl-tb", "lr-tb"] {
        let content = format!(
            "<fo:block-container writing-mode='{mode}'>
             <fo:block>\u{5D0}\u{5D7} \u{5E9}\u{5DD} 12 \u{5E8}\u{5D1} \u{5E1}\u{5E3}.</fo:block>
             <fo:block>\u{5D0}\u{5D7} <fo:inline>\u{5E9}\u{5DD}</fo:inline> 12
             <fo:basic-link internal-destination='x'>\u{5E8}\u{5D1}</fo:basic-link>
             <fo:inline font-size='8pt'>\u{5E1}\u{5E3}</fo:inline>.</fo:block>
             <fo:block id='x'>a <fo:inline>b\u{5D0}<fo:inline>\u{5D1} \u{5D2}</fo:inline></fo:inline> c</fo:block>
             </fo:block-container>"
        );
        let document = document(&content);
        let expected = "\u{5D0}\u{5D7} \u{5E9}\u{5DD} 12 \u{5E8}\u{5D1} \u{5E1}\u{5E3}.";
        let text = converted(&renderer, &document);
        let lines: Vec<&str> = text.lines().map(str::trim).collect();
        assert_eq!(
            lines,
            [expected, expected, "a b\u{5D0}\u{5D1} \u{5D2} c"],
            "{mode}"
        );
        let text = renderer.extract(&document).expect("test: text");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(
            lines,
            [expected, expected, "a b\u{5D0}\u{5D1} \u{5D2} c"],
            "{mode}"
        );
    }
}

#[test]
fn test_multipage_form_feed() {
    let size = (210.0, 297.0);
    let document = pages(&[(size, "Page one"), (size, "Page two")]);
    let result = converted(&TextRenderer::new(), &document);
    assert_eq!(result, "Page one\n\x0CPage two\n");
}

#[test]
fn test_three_pages_separators() {
    let size = (210.0, 297.0);
    let document = pages(&[(size, "Alpha"), (size, "Beta"), (size, "Gamma")]);
    let result = converted(&TextRenderer::with_page_separator(false), &document);
    let expected = "Alpha\n\n--- Page 2 ---\n\nBeta\n\n--- Page 3 ---\n\nGamma\n";
    assert_eq!(result, expected);
}

/// A page without text is no output.
#[test]
fn test_empty_document_produces_empty_output() {
    let document = document("");
    assert_eq!(converted(&TextRenderer::new(), &document), "");
}

/// Rendering shows the areas and adds nothing (XSL-FO 1.1, 4.9), so there is no "[Footnote]".
/// A separator is there only if the document has static content for it (6.10.3).
#[test]
fn test_footnote_area() {
    let note = "<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body>\
                <fo:block>Footnote content</fo:block></fo:footnote-body></fo:footnote>";
    let document = document(&block(&format!("Body text{note}")));
    let result = converted(&TextRenderer::new(), &document);
    assert_eq!(result, "Body text*\n\nFootnote content\n");
}

#[test]
fn test_viewport_image_placeholder() {
    let file = crate::sheet::png(1, &[[0; 3]]);
    let document = document(&picture([10.0, 10.0, 50.0, 50.0], "", &file));
    assert_eq!(converted(&TextRenderer::new(), &document), "[IMAGE]\n");
}

/// `fox:alt-text` is what readers get who do not see the image. An SVG picture in the document
/// has a title of its own (SVG 1.1, 5.4).
#[test]
fn images_have_their_alternative_text() {
    let file = crate::sheet::png(1, &[[0; 3]]);
    let fox = r#"xmlns:fox="http://xmlgraphics.apache.org/fop/extensions" fox:alt-text="A  cat""#;
    let picture = picture([10.0, 10.0, 50.0, 50.0], "", &file);
    let image = document(&picture.replace(
        "<fo:external-graphic",
        &format!("<fo:external-graphic {fox}"),
    ));
    assert_eq!(converted(&TextRenderer::new(), &image), "[A cat]\n");
    let svg = r#"<fo:instream-foreign-object><svg xmlns="http://www.w3.org/2000/svg" width="9" height="9"><title>A dog</title><rect width="5" height="5"/></svg></fo:instream-foreign-object>"#;
    let drawing = document(&block(svg));
    assert_eq!(converted(&TextRenderer::new(), &drawing), "[A dog]\n");
}

/// XSL-FO 1.1, 4.9: rendering shows the areas that there are. Lines of dashes next to the
/// header and the footer, which an earlier version of these tests wanted, are not among them.
#[test]
fn header_and_footer_enclose_the_body() {
    let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
        <fo:layout-master-set>
          <fo:simple-page-master master-name="p" page-width="210pt" page-height="297pt">
            <fo:region-body margin="30pt 0pt"/><fo:region-before extent="20pt"/>
            <fo:region-after extent="20pt"/>
          </fo:simple-page-master>
        </fo:layout-master-set>
        <fo:page-sequence master-reference="p">
          <fo:static-content flow-name="xsl-region-after"><fo:block>My Footer</fo:block></fo:static-content>
          <fo:static-content flow-name="xsl-region-before"><fo:block>My Header</fo:block></fo:static-content>
          <fo:flow flow-name="xsl-region-body"><fo:block>Body</fo:block></fo:flow>
        </fo:page-sequence></fo:root>"#;
    let result = converted(&TextRenderer::new(), &Sheet::of(document).fo);
    assert_eq!(result, "My Header\n\nBody\n\nMy Footer\n");
}

/// x, y, properties, text; font size 10, line height 12
type Piece<'a> = (f64, f64, &'a str, &'a str);

/// A page 400 wide with these pieces from (50, 50) on, arranged and in one piece
fn both(pieces: &[Piece<'_>]) -> [String; 2] {
    let pieces = pieces.iter().map(|(x, y, properties, text)| {
        let properties = format!(r#"font="10pt Courier" {properties}"#);
        words([50.0 + x, 50.0 + y], &properties, text)
    });
    let document = placed((400.0, 200.0), &pieces.collect::<String>());
    let renderer = TextRenderer::new();
    let extracted = renderer.extract(&document).expect("test: text");
    [converted(&renderer, &document), extracted]
}

#[test]
fn lines_are_separated_and_sorted_by_position() {
    let found = both(&[
        (0.0, 36.0, "", "after a gap"),
        (0.0, 0.0, "", "one two"),
        (0.0, 12.0, "", "three"),
    ]);
    let expected = [
        "one two\nthree\n\nafter a gap\n",
        "one two\nthree\nafter a gap\n",
    ];
    assert_eq!(found, expected);
}

/// "f" + "oo" is one word in two styles, then a space of 3pt; the superscript is 4pt higher.
#[test]
fn parts_of_a_word_stay_together() {
    let found = both(&[
        (0.0, 0.0, "", "f"),
        (6.0, 0.0, r#"font-style="italic""#, "oo"),
        (21.0, 0.0, "", "bar"),
        (39.0, -4.0, "", "2"),
    ]);
    assert_eq!(found, ["foo bar2\n"; 2]);
}

/// One character stands for half an em, 5pt; 100pt are 20 characters.
#[test]
fn cells_of_a_table_are_aligned() {
    let found = both(&[
        (0.0, 0.0, "", "Item"),
        (0.0, 12.0, "", "Long name"),
        (0.0, 24.0, "", "wraps"),
        (100.0, 0.0, "", "Price"),
        (100.0, 12.0, "", "9.99"),
    ]);
    let expected = [
        "Item                Price\nLong name           9.99\nwraps\n",
        "Item Price\nLong name 9.99\nwraps\n",
    ];
    assert_eq!(found, expected);
}

/// Letters of 2.22pt: 30 of them are less than 100pt wide, but more than 20 characters.
#[test]
fn narrow_letters_do_not_run_into_the_next_column() {
    let narrow = (0.0, 0.0, r#"font-family="Helvetica""#);
    let [output, _] = both(&[
        (
            narrow.0,
            narrow.1,
            narrow.2,
            "illlllllllilllllllllilllllllll",
        ),
        (100.0, 0.0, "", "x"),
        (100.0, 12.0, "", "y"),
    ]);
    let columns: Vec<Option<usize>> = output.lines().map(|l| l.find(['x', 'y'])).collect();
    assert!(columns[0] > Some(30), "{output}");
    // The region begins at the "i", so the "y" is below the "x".
    assert_eq!(columns[0], columns[1], "{output}");
}

/// Two lines have room in a column. What is over all columns is read before or after them, and
/// the static content above them does not come between.
#[test]
fn columns_are_read_one_after_the_other() {
    let blocks = |text: &str| text.split(' ').map(block).collect::<String>();
    let heading = r#"<fo:block span="all">heading</fo:block>"#;
    let document = |content: &str| {
        let source = format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
            <fo:layout-master-set>
              <fo:simple-page-master master-name="p" page-width="200pt" page-height="48pt">
                <fo:region-body column-count="2" column-gap="20pt"/>
              </fo:simple-page-master>
            </fo:layout-master-set>
            <fo:page-sequence master-reference="p">
              <fo:flow flow-name="xsl-region-body" font="10pt Courier" line-height="12pt">{content}</fo:flow>
            </fo:page-sequence></fo:root>"#
        );
        Sheet::of(&source).fo
    };
    let both = |document: &FoTree| {
        let extracted = TextRenderer::new().extract(document).expect("test: text");
        (converted(&TextRenderer::new(), document), extracted)
    };
    let (arranged, extracted) = both(&document(&blocks("a1 a2 a3 a4 b1 b2")));
    assert_eq!(extracted, "a1\na2\na3\na4\nb1\nb2\n");
    assert_eq!(arranged, "a1\na2\na3\na4\n\nb1\nb2\n");
    // The columns before the heading have equal heights.
    let content = blocks("a1 a2") + heading + &blocks("c1 c2 d1");
    let (arranged, extracted) = both(&document(&content));
    assert_eq!(extracted, "a1\na2\nheading\nc1\nc2\nd1\n");
    assert_eq!(arranged, "a1\n\na2\n\nheading\n\nc1\nc2\n\nd1\n");
}

#[test]
fn empty_pages_count() {
    let document = pages(&[((100.0, 100.0), "x"), ((100.0, 100.0), "")]);
    assert_eq!(converted(&TextRenderer::new(), &document), "x\n\x0C");
    let document = pages(&[
        ((100.0, 100.0), "x"),
        ((100.0, 100.0), ""),
        ((100.0, 100.0), "y"),
    ]);
    assert_eq!(converted(&TextRenderer::new(), &document), "x\n\x0C\x0Cy\n");
}
