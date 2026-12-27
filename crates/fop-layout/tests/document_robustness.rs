//! Documents that used to abort, panic or lose content, from XML to areas

use fop_core::FoTreeBuilder;
use fop_layout::layout::StreamingLayoutEngine;
use fop_layout::{Area, AreaTree, AreaType, LayoutEngine};

const PLAIN: &str = r#"<fo:simple-page-master master-name="m" page-width="300pt" page-height="200pt"><fo:region-body/></fo:simple-page-master>"#;

/// Lay out `flow` in a page sequence that refers to the master `m`.
fn layout(masters: &str, flow: &str) -> AreaTree {
    let sequence = format!(
        r#"<fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body">{flow}</fo:flow></fo:page-sequence>"#
    );
    layout_root(masters, &sequence)
}

fn layout_root(masters: &str, content: &str) -> AreaTree {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{masters}</fo:layout-master-set>{content}</fo:root>"#
    );
    let fo_tree = FoTreeBuilder::new()
        .parse(document.as_bytes())
        .expect("test: document is not aborted");
    LayoutEngine::new().layout(&fo_tree).expect("test: layout")
}

fn areas(tree: &AreaTree) -> impl Iterator<Item = &Area> {
    tree.iter().map(|(_, node)| &node.area)
}

/// Text and vertical position, relative to the parent area, of each text area.
fn texts(tree: &AreaTree) -> Vec<(String, f64)> {
    areas(tree)
        .filter_map(|area| {
            let text = area.text_content()?;
            Some((text.to_string(), area.geometry.y.to_pt()))
        })
        .collect()
}

fn page_widths(tree: &AreaTree) -> Vec<f64> {
    areas(tree)
        .filter(|area| area.area_type == AreaType::Page)
        .map(|area| area.geometry.width.to_pt())
        .collect()
}

/// Page masters of the given widths, named `w<width>`, and a sequence master.
fn sequence_master(widths: &[u32], specifiers: &str) -> String {
    let masters: String = widths
        .iter()
        .map(|w| {
            // The body box is the same on all of them, as layout requires.
            let margin = w - 100;
            format!(
                r#"<fo:simple-page-master master-name="w{w}" page-width="{w}pt" page-height="200pt" margin-right="{margin}pt"><fo:region-body/></fo:simple-page-master>"#
            )
        })
        .collect();
    format!(
        r#"{masters}<fo:page-sequence-master master-name="m">{specifiers}</fo:page-sequence-master>"#
    )
}

fn pages(count: usize) -> String {
    (0..count)
        .map(|page| format!(r#"<fo:block break-after="page">{page}</fo:block>"#))
        .collect::<String>()
        .replacen(r#" break-after="page""#, "", usize::from(count == 1))
}

#[test]
fn a_paragraph_with_references_is_one_line() {
    let tree = layout(
        PLAIN,
        "<fo:block>\n   Tom &amp; Jerry <!-- x -->&lt;3\n   </fo:block>",
    );
    assert_eq!(texts(&tree), [("Tom & Jerry <3".to_string(), 0.0)]);
}

#[test]
fn white_space_in_inlines_takes_no_line() {
    let lines = |flow: &str| -> Vec<(String, f64)> { texts(&layout(PLAIN, flow)) };
    let compact = lines(
        r#"<fo:block line-height="12pt"><fo:inline/><fo:basic-link internal-destination="i"/><fo:inline>a</fo:inline><fo:inline>b</fo:inline></fo:block>"#,
    );
    let spaced = lines(
        r#"<fo:block line-height="12pt"> <fo:inline> </fo:inline> <fo:basic-link internal-destination="i"> </fo:basic-link> <fo:inline>
             a
           </fo:inline> <fo:inline> b </fo:inline> </fo:block>"#,
    );
    assert_eq!(spaced, compact);
    assert_eq!(spaced, [("a".to_string(), 0.0), ("b".to_string(), 12.0)]);
}

#[test]
fn single_and_repeatable_page_masters_are_used_in_order() {
    // XSL-FO 1.1 section 6.4.8
    let masters = sequence_master(
        &[110, 120, 130],
        r#"<fo:single-page-master-reference master-reference="w110"/>
           <fo:repeatable-page-master-reference master-reference="w120" maximum-repeats="2"/>
           <fo:repeatable-page-master-reference master-reference="w130" maximum-repeats="0"/>
           <fo:repeatable-page-master-reference master-reference="w130"/>"#,
    );
    let widths = page_widths(&layout(&masters, &pages(5)));
    assert_eq!(widths[..5], [110.0, 120.0, 120.0, 130.0, 130.0]);
}

#[test]
fn a_repeated_page_master_uses_up_its_pages() {
    // Pages 1 and 2 belong to the first specifier, so page 3 is the single one.
    let masters = sequence_master(
        &[110, 120, 130],
        r#"<fo:repeatable-page-master-reference master-reference="w120" maximum-repeats="2"/>
           <fo:single-page-master-reference master-reference="w110"/>
           <fo:repeatable-page-master-reference master-reference="w130"/>"#,
    );
    let widths = page_widths(&layout(&masters, &pages(5)));
    assert_eq!(widths[..5], [120.0, 120.0, 110.0, 130.0, 130.0]);
}

#[test]
fn alternatives_are_limited_by_maximum_repeats() {
    let masters = sequence_master(
        &[110, 120],
        r#"<fo:repeatable-page-master-alternatives maximum-repeats="2">
             <fo:conditional-page-master-reference master-reference="w110"/>
           </fo:repeatable-page-master-alternatives>
           <fo:single-page-master-reference master-reference="w120"/>"#,
    );
    let widths = page_widths(&layout(&masters, &pages(4)));
    // The last specifier is used again when all are used up.
    assert_eq!(widths[..4], [110.0, 110.0, 120.0, 120.0]);
}

#[test]
fn page_position_only_needs_a_single_page() {
    let masters = sequence_master(
        &[110, 120],
        r#"<fo:repeatable-page-master-alternatives>
             <fo:conditional-page-master-reference master-reference="w110" page-position="only"/>
             <fo:conditional-page-master-reference master-reference="w120"/>
           </fo:repeatable-page-master-alternatives>"#,
    );
    assert_eq!(page_widths(&layout(&masters, &pages(1))), [110.0]);
    let two = page_widths(&layout(&masters, &pages(2)));
    assert!(two.len() >= 2 && two.iter().all(|w| *w == 120.0), "{two:?}");
}

#[test]
fn page_sequences_in_a_wrapper_are_laid_out() {
    let tree = layout_root(
        PLAIN,
        r#"<fo:page-sequence-wrapper><fo:page-sequence master-reference="m"><fo:title>T</fo:title><fo:flow flow-name="xsl-region-body"><fo:block>wrapped</fo:block></fo:flow></fo:page-sequence></fo:page-sequence-wrapper>"#,
    );
    assert_eq!(texts(&tree), [("wrapped".to_string(), 0.0)]);
}

#[test]
fn page_sequences_in_a_wrapper_are_streamed() {
    let sequence = |text: &str| {
        format!(
            r#"<fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body"><fo:block>{text}</fo:block></fo:flow></fo:page-sequence>"#
        )
    };
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{PLAIN}</fo:layout-master-set>{}<fo:page-sequence-wrapper>{}<fo:page-sequence-wrapper>{}</fo:page-sequence-wrapper></fo:page-sequence-wrapper>{}</fo:root>"#,
        sequence("1"),
        sequence("2"),
        sequence("3"),
        sequence("4")
    );
    let fo_tree = FoTreeBuilder::new()
        .parse(document.as_bytes())
        .expect("test: document is not aborted");
    let streamed: Vec<String> = StreamingLayoutEngine::new()
        .layout_streaming(&fo_tree)
        .flat_map(|page| texts(&page.expect("test: page")))
        .map(|(text, _)| text)
        .collect();
    assert_eq!(streamed, ["1", "2", "3", "4"]);
}

#[test]
fn source_indentation_does_not_widen_table_columns() {
    let second_column = |first_cell: &str| {
        let tree = layout(
            PLAIN,
            &format!(
                r#"<fo:table table-layout="auto"><fo:table-body><fo:table-row><fo:table-cell><fo:block>{first_cell}</fo:block></fo:table-cell><fo:table-cell><fo:block>second cell</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
            ),
        );
        // The cell is the area around the block that holds the text.
        let (_, text) = tree
            .iter()
            .find(|(_, node)| node.area.text_content() == Some("second cell"))
            .expect("test: text of the second cell");
        let mut x = 0.0;
        let mut ancestor = text.parent;
        while let Some(node) = ancestor.and_then(|id| tree.get(id)) {
            x += node.area.geometry.x.to_pt();
            ancestor = node.parent;
        }
        x
    };
    assert!(second_column("first cell") > 20.0);
    assert_eq!(
        second_column("\n          first\n          cell\n        "),
        second_column("first cell")
    );
}

#[test]
fn page_margins_without_a_unit() {
    // XSL-FO 1.1 section 7.11: the initial value is 0pt, percentages refer to
    // the width.
    for (margin, expected) in [
        ("0", 0.0),
        ("0pt", 0.0),
        ("10%", 30.0),
        ("2em", 24.0),
        ("auto", 0.0),
    ] {
        let masters = format!(
            r#"<fo:simple-page-master master-name="m" page-width="300pt" page-height="200pt" margin="{margin}"><fo:region-body/></fo:simple-page-master>"#
        );
        let tree = layout(&masters, "<fo:block>x</fo:block>");
        let body = areas(&tree)
            .find(|area| area.area_type == AreaType::Region)
            .expect("test: region body");
        let origin = (body.geometry.x.to_pt(), body.geometry.y.to_pt());
        assert_eq!(origin, (expected, expected), "{margin}");
    }
}

#[test]
fn text_align_outside_is_on_the_right() {
    let x = |align: &str| {
        let tree = layout(
            PLAIN,
            &format!(r#"<fo:block text-align="{align}">x</fo:block>"#),
        );
        let area = areas(&tree).find(|area| area.text_content().is_some());
        area.expect("test: text").geometry.x
    };
    assert_eq!(x("inside"), x("left"));
    assert_eq!(x("outside"), x("right"));
    assert!(x("outside") > x("inside"));
}

#[test]
fn extreme_lengths_do_not_overflow() {
    // The largest representable length is about 2.1 million points.
    for value in [
        "2000000pt",
        "-2000000pt",
        "700000mm",
        "1e300pt",
        "-1e300pt",
        "0",
    ] {
        for property in [
            "margin",
            "padding",
            "space-before",
            "space-after",
            "start-indent",
            "end-indent",
            "text-indent",
            "font-size",
            "line-height",
            "border-width",
            "width",
            "height",
        ] {
            let flow = format!(
                r#"<fo:block {property}="{value}">x<fo:block {property}="{value}">y</fo:block></fo:block>
                   <fo:table {property}="{value}"><fo:table-body><fo:table-row><fo:table-cell {property}="{value}" number-columns-spanned="1e30"><fo:block>z</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
            );
            let texts = texts(&layout(PLAIN, &flow));
            for text in ["x", "y", "z"] {
                assert!(
                    texts.iter().any(|(t, _)| t == text),
                    "{property}={value} loses {text}"
                );
            }
        }
    }
}

#[test]
fn the_deepest_accepted_nesting_fits_the_stack() {
    // Threads get 2 MiB by default. The frames of a build without optimization are
    // about four times as large; 8 MiB is what a main thread usually has.
    let mib = if cfg!(debug_assertions) { 8 } else { 2 };
    let run = |levels: usize, open: &'static str, close: &'static str| {
        std::thread::Builder::new()
            .stack_size(mib * 1024 * 1024)
            .spawn(move || {
                let flow = format!(
                    "{}<fo:block>deep</fo:block>{}",
                    open.repeat(levels),
                    close.repeat(levels)
                );
                texts(&layout(PLAIN, &flow)).len()
            })
            .expect("test: thread")
            .join()
            .expect("test: no panic")
    };
    let maximum = fop_core::xml::ParseLimits::default().max_element_depth;
    // Three elements are around the flow, one is the block inside.
    let levels = maximum - 4;
    assert_eq!(run(levels, "<fo:block>", "</fo:block>"), 1);
    assert_eq!(
        run(
            levels / 4,
            "<fo:table><fo:table-body><fo:table-row><fo:table-cell>",
            "</fo:table-cell></fo:table-row></fo:table-body></fo:table>",
        ),
        1
    );
    assert_eq!(
        run(
            levels / 3,
            "<fo:list-block><fo:list-item><fo:list-item-body>",
            "</fo:list-item-body></fo:list-item></fo:list-block>",
        ),
        1
    );
}

/// XSL-FO 1.1 section 7.22.4: a pattern is at least as wide as its content.
#[test]
fn leaders_with_a_pattern_width_of_zero() {
    for (width, dots) in [("0pt", 90), ("use-font-metrics", 90), ("10pt", 30)] {
        let tree = layout(
            PLAIN,
            &format!(
                r#"<fo:block font-family="Helvetica" font-size="12pt"><fo:leader leader-pattern="dots" leader-pattern-width="{width}"/></fo:block>"#
            ),
        );
        // A dot is 0.278em, 3.336pt, wide and the line 300pt.
        let expected = if dots == 90 { 300_000 / 3_336 } else { dots };
        assert_eq!(texts(&tree), [(".".repeat(expected), 0.0)], "{width}");
    }
}

/// Every object on the way to the text has its own indents, relative to the page
/// or the cell (XSL-FO 1.1 section 7.11.7).
#[test]
fn indents_of_nested_objects_are_applied_once() {
    let edges = |flow: &str, text: &str| -> (f64, f64) {
        let tree = layout(PLAIN, flow);
        let (id, _) = tree
            .iter()
            .find(|(_, node)| node.area.text_content() == Some(text))
            .expect("test: the text");
        let mut next = tree.get(id).and_then(|node| node.parent);
        let block = next.and_then(|id| tree.get(id)).expect("test: a block");
        let width = block.area.geometry.width.to_pt();
        let mut left = 0.0;
        while let Some(node) = next.and_then(|id| tree.get(id)) {
            left += node.area.geometry.x.to_pt();
            next = node.parent;
        }
        (left, left + width)
    };
    let nested = r#"<fo:block start-indent="10pt" end-indent="5pt"><fo:block><fo:block margin-left="5pt">a</fo:block></fo:block></fo:block>"#;
    // `margin-left` is added to the inherited indent and resets nothing on the right.
    assert_eq!(edges(nested, "a"), (15.0, 295.0));
    let list = r#"<fo:list-block start-indent="10pt" end-indent="7pt"><fo:list-item><fo:list-item-label end-indent="label-end()"><fo:block>l</fo:block></fo:list-item-label><fo:list-item-body start-indent="body-start()"><fo:block>b</fo:block></fo:list-item-body></fo:list-item></fo:list-block>"#;
    // The initial provisional-distance-between-starts is 24pt, and the separation
    // 6pt.
    assert_eq!(edges(list, "l"), (10.0, 28.0));
    assert_eq!(edges(list, "b"), (34.0, 293.0));
    let cell = format!(
        r#"<fo:table table-layout="fixed" width="100%" start-indent="20pt"><fo:table-body start-indent="0pt"><fo:table-row><fo:table-cell>{nested}</fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
    );
    assert_eq!(edges(&cell, "a"), (35.0, 295.0));
    let container = format!(
        r#"<fo:block start-indent="50pt"><fo:block-container start-indent="10%">{nested}</fo:block-container></fo:block>"#
    );
    // 10% of the width of the page
    assert_eq!(edges(&container, "a"), (45.0, 295.0));
}

/// XSL-FO 1.1 section 6.13.6: marker content inherits from the place that
/// retrieves it, here with a different size on each of them.
#[test]
fn marker_content_is_styled_where_it_is_retrieved() {
    let masters = r#"<fo:simple-page-master master-name="m" page-width="300pt" page-height="200pt"><fo:region-body/><fo:region-before extent="20pt"/><fo:region-after extent="20pt"/></fo:simple-page-master>"#;
    let retrieve = r#"<fo:retrieve-marker retrieve-class-name="c"/>"#;
    let sequence = format!(
        r#"<fo:page-sequence master-reference="m"><fo:static-content flow-name="xsl-region-before"><fo:block font-size="8pt">{retrieve}</fo:block></fo:static-content><fo:static-content flow-name="xsl-region-after"><fo:block font-size="16pt">{retrieve}</fo:block></fo:static-content><fo:flow flow-name="xsl-region-body"><fo:block font-size="30pt"><fo:marker marker-class-name="c"><fo:inline font-size="50%">title</fo:inline></fo:marker>text</fo:block></fo:flow></fo:page-sequence>"#
    );
    let tree = layout_root(masters, &sequence);
    let mut sizes: Vec<(String, f64)> = areas(&tree)
        .filter_map(|area| {
            let size = area.traits.font_size?.to_pt();
            Some((area.text_content()?.to_string(), size))
        })
        .collect();
    sizes.sort_by(|a, b| a.1.total_cmp(&b.1));
    let expected = [("title", 4.0), ("title", 8.0), ("text", 30.0)];
    assert_eq!(sizes, expected.map(|(text, size)| (text.to_string(), size)));
}
