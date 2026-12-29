//! Tests of elements and property values: legal ones are kept, others reported

use super::*;
use crate::style::{
    BorderStyle, ComputedStyle, FontFamily, LengthPercent, Overflow, TextAlign, TextAlignLast,
};
use crate::tree::PagePosition;
use fop_types::{Color, Diagnostic, Length};

fn parse(content: &str) -> FoTree {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xmlns:fox="http://xmlgraphics.apache.org/fop/extensions">{content}</fo:root>"#
    );
    FoTreeBuilder::new()
        .parse(document.as_bytes())
        .expect("test: document is not aborted")
}

/// The warnings about anything but the place of an object, since the documents
/// here are fragments
fn warnings(tree: &FoTree) -> Vec<(DiagnosticCode, String)> {
    tree.diagnostics
        .iter()
        .filter(|d| d.code != DiagnosticCode::InvalidNesting)
        .map(|d| (d.code, d.message.clone()))
        .collect()
}

fn codes(tree: &FoTree) -> Vec<DiagnosticCode> {
    warnings(tree).into_iter().map(|(code, _)| code).collect()
}

/// The style of an element with these attributes, and the warnings about it
fn element(name: &str, attributes: &str) -> (Arc<ComputedStyle>, Vec<(DiagnosticCode, String)>) {
    let tree = parse(&format!("<fo:{name} {attributes}/>"));
    let (_, node) = tree.iter().next_back().expect("test: an element");
    (Arc::clone(&node.style), warnings(&tree))
}

/// The style of a block with attributes that must not cause a warning
fn accepted(attributes: &str) -> Arc<ComputedStyle> {
    let (style, warnings) = element("block", attributes);
    assert!(warnings.is_empty(), "{attributes}: {warnings:?}");
    style
}

/// Check that an attribute of an element is reported once and has no effect.
fn rejected_on(name: &str, attributes: &str, code: DiagnosticCode) -> String {
    let (style, warnings) = element(name, attributes);
    assert_eq!(style, element(name, "").0, "{attributes}");
    assert_eq!(warnings.len(), 1, "{attributes}: {warnings:?}");
    assert_eq!(warnings[0].0, code, "{attributes}: {warnings:?}");
    warnings[0].1.clone()
}

fn rejected(attributes: &str) -> String {
    rejected_on("block", attributes, DiagnosticCode::InvalidPropertyValue)
}

fn pt(points: f64) -> LengthPercent {
    LengthPercent::fixed(Length::from_pt(points))
}

#[test]
fn colors() {
    for (value, expected) in [
        ("#ccc", Color::rgb(204, 204, 204)),
        ("green", Color::rgb(0, 128, 0)),
        ("darkred", Color::rgb(139, 0, 0)),
        ("rgb(1, 2, 3)", Color::rgb(1, 2, 3)),
        ("rgb(100%, 0%, 0%)", Color::RED),
        ("cmyk(0, 1, 1, 0)", Color::RED),
        ("rgb-icc(1, 2, 3, #CMYK, 1, 1, 1, 0)", Color::rgb(1, 2, 3)),
    ] {
        let style = accepted(&format!("color='{value}'"));
        assert_eq!(style.text.color, expected, "{value}");
    }
    for value in ["bogus", "#日本", "#é12345", "rgb(1,2)", "12pt", ""] {
        rejected(&format!("color='{value}'"));
    }
    let message = rejected("color='bogus'");
    assert!(
        message.ends_with("invalid value \"bogus\" for color: not a color"),
        "{message}"
    );
}

#[test]
fn color_names_are_words_elsewhere() {
    let family = &accepted("font-family='red'").font.family;
    assert_eq!(**family, [FontFamily::Name("red".into())]);
}

/// XSL-FO 1.1 section 7.31.13 names the fonts of a system, which there is not.
#[test]
fn system_fonts_are_reported() {
    let unsupported = DiagnosticCode::UnsupportedPropertyValue;
    for value in [
        "caption",
        "icon",
        "menu",
        "message-box",
        "small-caption",
        "status-bar",
    ] {
        rejected_on("block", &format!("font='{value}'"), unsupported);
    }
    rejected_on(
        "block",
        "font-size='system-font(caption, font-size)'",
        unsupported,
    );
    let family = &accepted("font='12pt caption'").font.family;
    assert_eq!(**family, [FontFamily::Name("caption".into())]);
}

/// Messages are about the value, not about how it is evaluated.
#[test]
fn reasons_are_in_plain_words() {
    let syntax = "the expression is not complete, or goes on after its end";
    for (attributes, reason) in [
        ("text-indent='1pt 2pt'", syntax),
        ("text-indent='(1pt'", syntax),
        ("text-indent='1pt +'", syntax),
        ("text-indent='1pt + red'", "a number or a length is needed"),
        ("text-indent='12 pt'", "write '12pt' without a space"),
        ("font-size='12 pt'", "write '12pt' without a space"),
        (
            "line-height='1 div 0'",
            "the expression has no finite value",
        ),
    ] {
        let message = rejected(attributes);
        assert!(message.ends_with(reason), "{attributes}: {message}");
        assert!(
            !message.contains(['(', ')']) || attributes.contains('('),
            "{message}"
        );
    }
}

/// An indent is the sum of the margin, the padding and the inherited indent
/// (XSL-FO 1.1 section 5.3.2). Percentages in it can refer to different widths,
/// which is said of the attribute that is there.
#[test]
fn mixed_percentages_name_the_attribute() {
    let warned = |outer: &str, attributes: &str| {
        warnings(&parse(&format!(
            "<fo:block {outer}><fo:block {attributes}>x</fo:block></fo:block>"
        )))
    };
    for (attributes, name) in [
        ("margin-left='10%'", "margin-left"),
        ("margin='0pt 10%'", "margin"),
    ] {
        let found = warned("start-indent='5%' end-indent='5%'", attributes);
        assert!(!found.is_empty(), "{attributes}");
        for (code, message) in found {
            assert_eq!(code, DiagnosticCode::UnsupportedPropertyValue);
            assert!(message.contains(name), "{message}");
            assert!(message.contains("percentages"), "{message}");
            assert!(!message.contains("indent"), "{message}");
        }
    }
    // The margin that follows from an indent has no effect.
    assert_eq!(warned("start-indent='5%'", "start-indent='10%'"), []);
}

#[test]
fn border_shorthands() {
    let gray = Color::rgb(204, 204, 204);
    for (value, width, style, color) in [
        ("0.5pt solid #ccc", 0.5, BorderStyle::Solid, gray),
        (
            "lightgray 1pt solid",
            1.0,
            BorderStyle::Solid,
            Color::rgb(211, 211, 211),
        ),
        (
            "thick dashed rgb(1, 2, 3)",
            2.0,
            BorderStyle::Dashed,
            Color::rgb(1, 2, 3),
        ),
        ("0 solid black", 0.0, BorderStyle::Solid, Color::BLACK),
        ("0", 0.0, BorderStyle::None, Color::BLACK),
        // XSL-FO 1.1 section 7.8.9: the width is zero without a visible style.
        ("1pt hidden", 0.0, BorderStyle::Hidden, Color::BLACK),
        ("1pt none red", 0.0, BorderStyle::None, Color::BLACK),
    ] {
        for shorthand in ["border", "border-left"] {
            let side = accepted(&format!("{shorthand}='{value}'"))
                .border
                .sides
                .start;
            assert_eq!(side.width.length, pt(width), "{value}");
            assert_eq!(side.style, style, "{value}");
            assert_eq!(side.color, color, "{value}");
        }
    }
    for value in ["1pt solid bogus", "1pt 2pt solid", "-1pt solid", ""] {
        rejected(&format!("border='{value}'"));
    }
}

#[test]
fn four_sided_shorthands() {
    let style = accepted(
        "border-style='solid' border-color='#abc rgb(0, 128, 0)' margin='0 1pc' padding='1pt 2pt 3pt'",
    );
    let sides = style.border.sides;
    assert_eq!(sides.before.color, Color::rgb(0xAA, 0xBB, 0xCC));
    assert_eq!(sides.start.color, Color::rgb(0, 128, 0));
    assert_eq!(style.border.padding.after.length, pt(3.0));
    assert_eq!(style.border.padding.end.length, pt(2.0));
    assert_eq!(style.margin.space_after.optimum, pt(0.0));
    // The margin, the border and the padding
    assert_eq!(style.stacking.end_indent, pt(15.0));
    rejected("margin='1pt 2pt 3pt 4pt 5pt'");
    rejected("padding='1pt -2pt'");
    // The message names the attribute that was written.
    let message = rejected("border-style='solid wavy'");
    assert!(
        message.contains("\"solid wavy\" for border-style"),
        "{message}"
    );
}

#[test]
fn lengths() {
    // XSL-FO 1.1 section 5.9 defines the expressions.
    for (value, expected) in [
        ("0", 0.0),
        ("1pc", 12.0),
        ("-1in", -72.0),
        (" 2.54cm ", 72.0),
        ("auto", 0.0),
        ("10pt + 4pt", 14.0),
        ("10pt+4pt", 14.0),
        ("max(1pt, 2pt) * 3", 6.0),
        ("from-parent(margin-right)", 0.0),
    ] {
        let style = accepted(&format!("margin-left='{value}'"));
        assert_eq!(style.stacking.start_indent, pt(expected), "{value}");
    }
    for value in [
        "abc",
        "10furlongs",
        "1e300pt",
        "infpt",
        "NaN",
        "inf",
        "99999999999in",
        "10pt +",
        "1pt * 1pt",
    ] {
        rejected(&format!("margin-left='{value}'"));
    }
    // A number without a unit is an error in XSL-FO, but Apache FOP reads pixels.
    let (style, warnings) = element("block", "margin-left='8'");
    assert_eq!(style.stacking.start_indent, pt(6.0));
    assert_eq!(warnings.len(), 1);
    // That goes for shorthands, too.
    for attributes in ["margin='0 8'", "border-left='8 solid'"] {
        let (_, warnings) = element("block", attributes);
        assert_eq!(warnings.len(), 1, "{attributes}: {warnings:?}");
        assert!(warnings[0].1.contains("read as 8px"), "{warnings:?}");
    }
    // A rejected value is not read as anything.
    rejected("padding-left='-5'");
}

#[test]
fn legal_keywords_do_not_abort() {
    for (value, expected) in [
        ("inside", TextAlign::Inside),
        ("outside", TextAlign::Outside),
        ("start", TextAlign::Start),
        ("end", TextAlign::End),
        ("justify", TextAlign::Justify),
        ("left", TextAlign::Start),
        ("right", TextAlign::End),
    ] {
        let style = accepted(&format!("text-align='{value}'"));
        assert_eq!(style.text.align, expected);
    }
    for (value, expected) in [
        ("error-if-overflow", Overflow::ErrorIfOverflow),
        ("repeat", Overflow::Repeat),
    ] {
        let (style, warnings) = element("block-container", &format!("overflow='{value}'"));
        assert_eq!(style.dimensions.overflow, expected);
        assert!(warnings.is_empty(), "{warnings:?}");
    }
    assert_eq!(accepted("font-size='0pt'").font.size, Length::ZERO);
}

/// Sections 7.16.9 and 7.16.10: `left` is taken as `start` and `right` as `end`, also where
/// lines begin at the right.
#[test]
fn left_is_start_and_right_is_end() {
    let rl = "writing-mode='rl-tb'";
    let (style, warnings) = element("block-container", &format!("{rl} text-align='left'"));
    assert_eq!(style.text.align, TextAlign::Start, "{warnings:?}");
    let (style, _) = element("block-container", &format!("{rl} text-align='right'"));
    assert_eq!(style.text.align, TextAlign::End);
    let (style, _) = element("block-container", &format!("{rl} text-align-last='left'"));
    assert_eq!(style.text.align_last, TextAlignLast::Start);
    let (style, _) = element("block-container", &format!("{rl} text-align-last='right'"));
    assert_eq!(style.text.align_last, TextAlignLast::End);
}

/// Section 7.21.3 has seven angles.
#[test]
fn other_angles_than_quarter_turns_are_rejected() {
    for (value, expected) in [
        ("0", 0),
        ("90", 90),
        ("-90", 270),
        ("-270", 90),
        ("180", 180),
    ] {
        let (style, warnings) = element(
            "block-container",
            &format!("reference-orientation='{value}'"),
        );
        assert_eq!(style.dimensions.reference_orientation, expected, "{value}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }
    for value in ["45", "1.5", "100", "-450", "360"] {
        let attributes = format!("reference-orientation='{value}'");
        let code = DiagnosticCode::InvalidPropertyValue;
        let message = rejected_on("block-container", &attributes, code);
        assert!(message.contains("use one of: 0, 90"), "{message}");
    }
}

#[test]
fn counts_are_rounded_to_positive_integers() {
    // XSL-FO 1.1 section 7.27.2
    for (value, expected) in [("3", 3), ("2.4", 2), ("0", 1), ("-3", 1), ("1 + 1", 2)] {
        let (style, warnings) = element("region-body", &format!("column-count='{value}'"));
        assert_eq!(style.page.column_count, expected, "{value}");
        assert!(warnings.is_empty(), "{warnings:?}");
    }
    // Falling back to the initial value, 2, would be the opposite of the request.
    assert_eq!(accepted("orphans='0'").stacking.orphans, 1);
    assert_eq!(accepted("widows='0'").stacking.widows, 1);
}

#[test]
fn system_colors_are_not_supported() {
    let code = DiagnosticCode::UnsupportedPropertyValue;
    rejected_on("block", "color='system-color(menu)'", code);
}

#[test]
fn invalid_values_fall_back_to_the_initial_value() {
    for attributes in [
        "line-height='-1pt'",
        "line-height='-1'",
        "orphans='-1'",
        "break-before='always'",
        "text-align='middle'",
        "font-size='-3pt'",
        "font-size='1pt - 4pt'",
        "font-weight='5000'",
        "border=' '",
        "background-image='linear-gradient(red)x'",
        "opacity='much'",
        "x-border-radius='-1pt'",
    ] {
        rejected(attributes);
    }
    let code = DiagnosticCode::InvalidPropertyValue;
    rejected_on("table-cell", "number-columns-spanned='1e30'", code);
    rejected_on("table-cell", "number-columns-spanned='10001'", code);
}

#[test]
fn a_table_grid_has_a_limited_size() {
    let cell = "<fo:table-cell number-columns-spanned='10000'/>".repeat(1000);
    let content =
        format!("<fo:table-row><fo:table-cell column-number='2147483647'/>{cell}</fo:table-row>");
    let tree = parse(&content);
    assert_eq!(codes(&tree), [DiagnosticCode::InvalidPropertyValue]);
    let columns: Vec<u32> = tree
        .iter()
        .filter(|(_, node)| node.data == FoNodeData::TableCell)
        .map(|(_, node)| node.style.table.column_number)
        .collect();
    assert_eq!(columns[..3], [1, 2, 10_000]);
    assert_eq!(columns.last(), Some(&10_000));
}

#[test]
fn invalid_values_fall_back_to_the_inherited_value() {
    let tree = parse("<fo:block font-size='20pt'><fo:block font-size='huge'/></fo:block>");
    let (_, inner) = tree.iter().next_back().expect("test: a block");
    assert_eq!(inner.style.font.size, Length::from_pt(20.0));
    assert_eq!(codes(&tree), [DiagnosticCode::InvalidPropertyValue]);
}

#[test]
fn one_invalid_value_does_not_affect_the_others() {
    let (style, warnings) = element(
        "block",
        "border='nonsense' border-left='1pt solid red' padding='1pt - 2pt' color='#12' margin-left='2pt'",
    );
    assert_eq!(warnings.len(), 3, "{warnings:?}");
    assert_eq!(style.border.sides.start.color, Color::RED);
    assert_eq!(style.border.sides.end.style, BorderStyle::None);
    assert_eq!(style.border.padding.start.length, pt(0.0));
    assert_eq!(style.stacking.start_indent, pt(3.0));
}

#[test]
fn every_occurrence_of_an_invalid_value_is_reported() {
    let tree = parse(&"<fo:block color='bogus'/>\n".repeat(3));
    let lines: Vec<usize> = tree
        .diagnostics
        .iter()
        .filter(|d| d.code == DiagnosticCode::InvalidPropertyValue)
        .map(|d| d.location.line)
        .collect();
    assert_eq!(lines, [1, 2, 3]);
}

#[test]
fn deeply_nested_calc_is_rejected() {
    let value = format!("calc({}1pt{})", "(".repeat(20_000), ")".repeat(20_000));
    let code = DiagnosticCode::InvalidPropertyValue;
    rejected_on("block-container", &format!("width='{value}'"), code);
}

#[test]
fn properties_that_do_not_apply_are_reported_once() {
    let tree = parse("<fo:block column-count='2'/><fo:block column-count='2'/>");
    assert_eq!(codes(&tree), [DiagnosticCode::InapplicableProperty]);
    // An inherited property can be written anywhere (XSL-FO 1.1 section 6.3).
    let tree = parse("<fo:table-row text-indent='2pt'/><fo:block text-decoration='underline'/>");
    assert_eq!(codes(&tree), []);
}

/// The properties of XSL-FO 1.1 section 7.7
#[test]
fn aural_properties_are_reported_once() {
    let names = [
        "azimuth",
        "cue",
        "cue-after",
        "cue-before",
        "elevation",
        "pause",
        "pause-after",
        "pause-before",
        "pitch",
        "pitch-range",
        "play-during",
        "richness",
        "speak",
        "speak-header",
        "speak-numeral",
        "speak-punctuation",
        "speech-rate",
        "stress",
        "voice-family",
        "volume",
    ];
    for name in names {
        let block = format!("<fo:block {name}='inherit'>a</fo:block>");
        let tree = parse(&block.repeat(2));
        let messages: Vec<_> = tree
            .diagnostics
            .iter()
            .filter(|d| d.code != DiagnosticCode::InvalidNesting)
            .map(|d| (d.code, &*d.message))
            .collect();
        let expected =
            format!("fo:block: {name} has no effect, because no output format has speech");
        let code = DiagnosticCode::UnsupportedPropertyValue;
        assert_eq!(messages, [(code, expected.as_str())]);
    }
}

#[test]
fn unknown_attributes_are_reported_once() {
    let tree = parse(
        "<fo:block fnot-size='1pt' fox:unknown='x' space-before.optimum='1pt' xml:space='default'/>
         <fo:block fnot-size='1pt' fox:unknown='x' space-before.optimum='1pt'/>",
    );
    // XSL-FO 1.1 section 5.11: space-before.optimum is a property.
    assert_eq!(
        codes(&tree),
        [
            DiagnosticCode::UnknownProperty,
            DiagnosticCode::UnsupportedExtensionAttribute,
        ]
    );
}

#[test]
fn warnings_have_a_location() {
    let tree = parse("\n  <fo:block color='bogus'/>");
    let is_value = |d: &&Diagnostic| d.code == DiagnosticCode::InvalidPropertyValue;
    let warning = tree
        .diagnostics
        .iter()
        .find(is_value)
        .expect("test: warning");
    assert_eq!((warning.location.line, warning.location.column), (2, 3));
    assert!(warning.message.contains("fo:block"), "{warning}");
    assert!(warning.message.contains("\"bogus\" for color"), "{warning}");
}

#[test]
fn ids() {
    let tree = parse("<fo:block id=''/><fo:block id=''/><fo:block id=' a '/><fo:inline id='a'/>");
    assert!(!tree.id_registry().has_id(""));
    let ids: Vec<_> = tree.iter().filter_map(|(_, n)| n.id.clone()).collect();
    assert_eq!(ids, ["a"]);
    assert_eq!(codes(&tree), [DiagnosticCode::DuplicateId]);
}

/// Sections 6.13.5 and 7.25.1: markers of the same object have different names.
#[test]
fn names_of_markers() {
    let marker = |name: &str| {
        format!(r#"<fo:marker marker-class-name="{name}"><fo:inline>x</fo:inline></fo:marker>"#)
    };
    let two = marker("a") + &marker("b");
    let nested = format!("<fo:block>{two}<fo:block>{two}</fo:block></fo:block>");
    assert_eq!(warnings(&parse(&(nested.clone() + &nested))), []);
    let same = format!("<fo:block>{two}{}</fo:block>", marker("a"));
    let expected = "fo:marker: invalid value \"a\" for marker-class-name: another fo:marker of \
                    the same object has this name";
    assert_eq!(
        warnings(&parse(&same)),
        [(DiagnosticCode::InvalidPropertyValue, expected.to_string())]
    );
}

#[test]
fn page_master_references() {
    let tree = parse(
        r#"<fo:layout-master-set><fo:page-sequence-master master-name="m">
             <fo:single-page-master-reference master-reference="a"/>
             <fo:repeatable-page-master-reference master-reference="b" maximum-repeats="2"/>
             <fo:repeatable-page-master-reference master-reference="c" maximum-repeats="no-limit"/>
             <fo:repeatable-page-master-reference master-reference="d" maximum-repeats="-3"/>
             <fo:repeatable-page-master-alternatives>
               <fo:conditional-page-master-reference master-reference="e" page-position="only"/>
             </fo:repeatable-page-master-alternatives>
           </fo:page-sequence-master></fo:layout-master-set>"#,
    );
    let mut references = Vec::new();
    for (_, node) in tree.iter() {
        match &node.data {
            FoNodeData::SinglePageMasterReference { master_reference } => {
                references.push((master_reference.as_str(), Some(1)));
            }
            FoNodeData::RepeatablePageMasterReference {
                master_reference,
                maximum_repeats,
            } => references.push((master_reference.as_str(), *maximum_repeats)),
            FoNodeData::ConditionalPageMasterReference { page_position, .. } => {
                assert_eq!(*page_position, PagePosition::Only);
            }
            _ => {}
        }
    }
    // XSL-FO 1.1 section 7.27.10: a negative number counts as zero.
    assert_eq!(
        references,
        [("a", Some(1)), ("b", Some(2)), ("c", None), ("d", Some(0))]
    );
    assert_eq!(codes(&tree), []);
}

#[test]
fn every_formatting_object_is_kept() {
    // The formatting objects of XSL-FO 1.1 that used to abort the document
    for (name, attributes) in [
        ("title", ""),
        ("page-sequence-wrapper", ""),
        ("retrieve-table-marker", "retrieve-class-name='c'"),
        ("folio-prefix", ""),
        ("folio-suffix", ""),
        ("scaling-value-citation", "ref-id='r'"),
        ("flow-map", ""),
        ("flow-assignment", ""),
        ("flow-source-list", ""),
        ("flow-name-specifier", ""),
        ("flow-target-list", ""),
        ("region-name-specifier", ""),
        ("index-page-number-prefix", ""),
        ("index-page-number-suffix", ""),
        ("index-range-begin", ""),
        ("index-range-end", ""),
        ("index-key-reference", ""),
        ("index-page-citation-list", ""),
        ("index-page-citation-list-separator", ""),
        ("index-page-citation-range-separator", ""),
    ] {
        let tree = parse(&format!("<fo:{name} {attributes}><fo:block/></fo:{name}>"));
        let names: Vec<_> = tree.iter().map(|(_, n)| n.data.element_name()).collect();
        assert_eq!(names, ["root", name, "block"]);
        let codes = codes(&tree);
        // These have an effect.
        if [
            "page-sequence-wrapper",
            "folio-prefix",
            "folio-suffix",
            "retrieve-table-marker",
        ]
        .contains(&name)
        {
            assert!(codes.is_empty());
        } else {
            assert_eq!(codes, [DiagnosticCode::UnsupportedElement], "{name}");
        }
    }
}

/// Whether this defines page masters
fn is_layout_master(data: &FoNodeData) -> bool {
    matches!(
        data,
        FoNodeData::LayoutMasterSet
            | FoNodeData::SimplePageMaster { .. }
            | FoNodeData::PageSequenceMaster { .. }
            | FoNodeData::RepeatablePageMasterAlternatives { .. }
            | FoNodeData::ConditionalPageMasterReference { .. }
            | FoNodeData::SinglePageMasterReference { .. }
            | FoNodeData::RepeatablePageMasterReference { .. }
    )
}

/// Whether this is a region of a page master
fn is_region(data: &FoNodeData) -> bool {
    matches!(
        data,
        FoNodeData::RegionBody { .. }
            | FoNodeData::RegionBefore { .. }
            | FoNodeData::RegionAfter { .. }
            | FoNodeData::RegionStart { .. }
            | FoNodeData::RegionEnd { .. }
    )
}

/// The node of every formatting object of XSL-FO 1.1 has its name.
#[test]
fn every_formatting_object_has_its_name() {
    // What some of the objects require
    let attributes = r#"master-name="m" master-reference="m" flow-name="f" ref-id="r" src="s" character="c" marker-class-name="c" retrieve-class-name="c" change-bar-class="b" index-key="k" ref-index-key="k" color-profile-name="p" internal-destination="i""#;
    let mut regions = Vec::new();
    let mut masters = Vec::new();
    for element in oxixml_fo::FoElement::all() {
        let name = element.local_name();
        if name == "root" {
            continue;
        }
        let tree = parse(&format!("<fo:{name} {attributes}/>"));
        let (_, node) = tree.iter().next_back().expect("test: an element");
        assert_eq!(node.data.element_name(), name);
        if is_region(&node.data) {
            regions.push(name);
        }
        if is_layout_master(&node.data) {
            masters.push(name);
        }
    }
    regions.sort_unstable();
    masters.sort_unstable();
    let expected = ["after", "before", "body", "end", "start"].map(|side| format!("region-{side}"));
    assert_eq!(regions, expected);
    assert_eq!(
        masters,
        [
            "conditional-page-master-reference",
            "layout-master-set",
            "page-sequence-master",
            "repeatable-page-master-alternatives",
            "repeatable-page-master-reference",
            "simple-page-master",
            "single-page-master-reference",
        ]
    );
}

#[test]
fn unknown_formatting_objects_are_reported_and_kept() {
    let tree = parse("<fo:blok my='1'><fo:block>x</fo:block></fo:blok>");
    let names: Vec<_> = tree.iter().map(|(_, n)| n.data.element_name()).collect();
    assert_eq!(names, ["root", "blok", "block", "#text"]);
    assert_eq!(codes(&tree), [DiagnosticCode::UnknownElement]);
}

// ── nesting ─────────────────────────────────────────────────────────────────

/// The warnings about nesting for the content of a flow in a complete document
fn nesting(content: &str) -> Vec<String> {
    let tree = parse(&format!(
        r#"<fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/><fo:region-before/></fo:simple-page-master></fo:layout-master-set>
        <fo:page-sequence master-reference="p"><fo:static-content flow-name="xsl-region-before"><fo:block><fo:retrieve-marker retrieve-class-name="m"/></fo:block></fo:static-content>
        <fo:flow flow-name="xsl-region-body">{content}</fo:flow></fo:page-sequence>"#
    ));
    // Change bars have no effect yet, which has nothing to do with their place.
    let unsupported = DiagnosticCode::UnsupportedElement;
    let mut others = codes(&tree);
    others.retain(|code| *code != unsupported);
    assert_eq!(others, [], "{content}");
    let nesting = tree.diagnostics.iter().filter(|d| d.code != unsupported);
    nesting.map(|d| d.message.clone()).collect()
}

#[test]
fn legal_nesting_is_not_reported() {
    for content in [
        // Section 6.2: neutral objects stand wherever their content does.
        "<fo:wrapper><fo:block/></fo:wrapper>",
        "<fo:block><fo:wrapper><fo:inline>a</fo:inline></fo:wrapper><fo:block/></fo:block>",
        "<fo:block><fo:multi-switch><fo:multi-case><fo:block/></fo:multi-case></fo:multi-switch></fo:block>",
        "<fo:block><fo:marker marker-class-name='m'>a</fo:marker><fo:initial-property-set/>b<fo:float><fo:block/></fo:float></fo:block>",
        "<fo:block><fo:inline><fo:block/></fo:inline></fo:block>",
        "<fo:table><fo:table-column/><fo:table-header><fo:table-row><fo:table-cell><fo:block/></fo:table-cell></fo:table-row></fo:table-header><fo:table-body><fo:table-cell><fo:block/></fo:table-cell></fo:table-body></fo:table>",
        "<fo:list-block><fo:change-bar-begin change-bar-class='c'/><fo:list-item><fo:list-item-label><fo:block/></fo:list-item-label><fo:list-item-body><fo:block/></fo:list-item-body></fo:list-item><fo:change-bar-end change-bar-class='c'/></fo:list-block>",
        "<fo:block><fo:multi-properties><fo:multi-property-set active-state='link'/><fo:wrapper>a</fo:wrapper></fo:multi-properties></fo:block>",
    ] {
        assert_eq!(nesting(content), [""; 0], "{content}");
    }
}

#[test]
fn illegal_nesting_is_reported() {
    let cell = "<fo:table-cell><fo:block/></fo:table-cell>";
    let body = format!("<fo:table-body>{cell}</fo:table-body>");
    for (content, expected) in [
        ("<fo:inline/>".to_string(), "fo:inline: it is not allowed in fo:flow"),
        (
            "<fo:wrapper><fo:inline/></fo:wrapper>".to_string(),
            "fo:inline: it is not allowed in fo:flow",
        ),
        (
            format!("<fo:block><fo:table-row>{cell}</fo:table-row></fo:block>"),
            "fo:table-row: it is not allowed in fo:block",
        ),
        (
            "<fo:block>a<fo:marker marker-class-name='m'/></fo:block>".to_string(),
            "fo:marker: it must come before the other content of fo:block",
        ),
        (
            "<fo:block><fo:retrieve-marker retrieve-class-name='m'/></fo:block>".to_string(),
            "fo:retrieve-marker: it is only allowed in fo:static-content",
        ),
        (
            "<fo:block><fo:float><fo:block><fo:footnote><fo:inline/><fo:footnote-body><fo:block/></fo:footnote-body></fo:footnote></fo:block></fo:float></fo:block>".to_string(),
            "fo:footnote: it is not allowed in fo:float",
        ),
        (
            format!("<fo:table>{body}<fo:table-footer>{cell}</fo:table-footer></fo:table>"),
            "fo:table-footer: it must come before fo:table-body in fo:table",
        ),
        (
            format!("<fo:table><fo:table-header>{cell}</fo:table-header><fo:table-header>{cell}</fo:table-header>{body}</fo:table>"),
            "fo:table-header: fo:table can have only one",
        ),
        (
            format!("<fo:table><fo:table-body>{cell}<fo:table-row>{cell}</fo:table-row></fo:table-body></fo:table>"),
            "fo:table-row: the children of fo:table-body must all be of the same kind",
        ),
        (
            "<fo:table><fo:table-column/></fo:table>".to_string(),
            "fo:table: it needs fo:table-body",
        ),
        (
            "<fo:list-block/>".to_string(),
            "fo:list-block: it needs fo:list-item",
        ),
    ] {
        let messages = nesting(&content);
        assert_eq!(messages.len(), 1, "{content}: {messages:?}");
        assert!(messages[0].starts_with(expected), "{messages:?}");
    }
}

#[test]
fn a_kind_of_illegal_nesting_is_reported_once() {
    assert_eq!(nesting("<fo:inline/><fo:block/><fo:inline/>").len(), 1);
}

/// Extension elements of Apache FOP that are about the whole document
fn extensions(content: &str) -> (crate::tree::Extensions, Vec<String>) {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xmlns:fox="http://xmlgraphics.apache.org/fop/extensions" xmlns:pdf="http://xmlgraphics.apache.org/fop/extensions/pdf"><fo:declarations>{content}</fo:declarations></fo:root>"#
    );
    let tree = FoTreeBuilder::new().parse(document.as_bytes());
    let tree = tree.expect("test: document is not aborted");
    let messages = warnings(&tree).into_iter().map(|(_, message)| message);
    (tree.extensions.clone(), messages.collect())
}

#[test]
fn embedded_files_and_destinations() {
    let (found, messages) = extensions(
        "<fox:destination internal-destination=' a '/><fox:destination/>\
         <pdf:embedded-file filename='a.xml' src='url(b.xml)' description='' \
         mime-type='text/xml' relationship='Data' colour='red'/>\
         <pdf:embedded-file filename='a.xml'/>",
    );
    let ids: Vec<&str> = found.destinations.iter().map(|d| d.id.as_str()).collect();
    assert_eq!(ids, ["a"]);
    let [file] = &found.embedded_files[..] else {
        panic!("test: {:?}", found.embedded_files);
    };
    assert_eq!(
        (file.filename.as_str(), file.src.as_str()),
        ("a.xml", "url(b.xml)")
    );
    assert_eq!(file.description, None);
    assert_eq!(file.mime_type.as_deref(), Some("text/xml"));
    assert_eq!(file.relationship.as_deref(), Some("Data"));
    assert_eq!(
        messages,
        [
            "fox:destination is ignored, because it has no internal-destination",
            "the attribute colour of pdf:embedded-file has no effect",
            "pdf:embedded-file is ignored, because it has no src",
        ]
    );
}

#[test]
fn dictionaries_of_pdf() {
    use crate::tree::PdfEntryValue::{Array, Boolean, Dictionary, Name, Number, String as Text};
    let (found, messages) = extensions(
        "<pdf:catalog><pdf:name key='PageMode'> UseNone </pdf:name>\
         <pdf:dictionary key='V'><pdf:boolean key='A'>true</pdf:boolean>\
         <pdf:number key='N'>2.5</pdf:number><pdf:number key='M'>two</pdf:number>\
         <pdf:array key='L'><pdf:string>x &amp; y</pdf:string></pdf:array></pdf:dictionary>\
         <pdf:boolean key='B'>yes</pdf:boolean><pdf:string>no key</pdf:string>\
         <pdf:stream key='S'><pdf:name key='T'>t</pdf:name></pdf:stream>stray</pdf:catalog>\
         <pdf:info><pdf:string key='Title'>t</pdf:string></pdf:info>",
    );
    let shown = |entries: &[crate::tree::PdfEntry]| -> Vec<(String, crate::tree::PdfEntryValue)> {
        let entries = entries.iter();
        entries
            .map(|entry| (entry.key.clone(), entry.value.clone()))
            .collect()
    };
    let catalog = shown(&found.catalog);
    assert_eq!(catalog.len(), 2);
    assert_eq!(
        catalog[0],
        ("PageMode".to_string(), Name("UseNone".to_string()))
    );
    let ("V", Dictionary(inner)) = (catalog[1].0.as_str(), &catalog[1].1) else {
        panic!("test: {catalog:?}");
    };
    let inner = shown(inner);
    assert_eq!(inner[0], ("A".to_string(), Boolean(true)));
    assert_eq!(inner[1], ("N".to_string(), Number(2.5)));
    let Array(items) = &inner[2].1 else {
        panic!("test: {inner:?}");
    };
    assert_eq!(shown(items), [(String::new(), Text("x & y".to_string()))]);
    assert_eq!(
        shown(&found.info),
        [("Title".to_string(), Text("t".to_string()))]
    );
    assert_eq!(
        messages,
        [
            "the entry M is ignored: \"two\" is not a number",
            "the entry B is ignored: \"yes\" is not true or false",
            "pdf:string is ignored, because it has no key",
            "the element pdf:stream is ignored here",
            "the text \"stray\" is ignored here",
        ]
    );
}

/// XSL 1.1, 7.23.10
#[test]
fn states_of_bookmarks() {
    let state = |value: &str| {
        let content = format!(
            "<fo:bookmark-tree><fo:bookmark internal-destination='a' {value}>\
             <fo:bookmark-title>t</fo:bookmark-title></fo:bookmark></fo:bookmark-tree>"
        );
        let tree = parse(&content);
        let closed = tree.iter().find_map(|(_, node)| match node.data {
            FoNodeData::Bookmark { is_closed, .. } => Some(is_closed),
            _ => None,
        });
        (closed.expect("test: a bookmark"), codes(&tree).len())
    };
    assert_eq!(state(""), (false, 0));
    assert_eq!(state("starting-state='show'"), (false, 0));
    assert_eq!(state("starting-state='hide'"), (true, 0));
    assert_eq!(state("starting-state='open'"), (false, 1));
}

/// The attributes of Apache FOP for accessibility are found by the name of their namespace,
/// whatever its prefix is.
#[test]
fn accessibility_attributes() {
    let tree = parse(
        "<fo:external-graphic src='a.png' xmlns:f='http://xmlgraphics.apache.org/fop/extensions'
             f:alt-text=' A cat ' fox:abbreviation=''/>
         <fo:inline fox:abbreviation='and so on'>etc.</fo:inline>
         <fo:table-column fox:header='true'/><fo:table-cell fox:header='false'/>
         <fo:table-cell fox:header='yes'/>
         <fo:block fox:header='true' xmlns:fox='urn:other' fox:alt-text='x'/>",
    );
    let found: Vec<_> = tree
        .iter()
        .filter_map(|(_, node)| node.accessibility.as_deref().cloned())
        .collect();
    let expected = [
        crate::tree::Accessibility {
            alternative_text: Some("A cat".to_string()),
            ..Default::default()
        },
        crate::tree::Accessibility {
            expansion: Some("and so on".to_string()),
            ..Default::default()
        },
        crate::tree::Accessibility {
            is_header: true,
            ..Default::default()
        },
    ];
    assert_eq!(found, expected);
    let found = codes(&tree);
    let count = |code| found.iter().filter(|found| **found == code).count();
    assert_eq!(count(DiagnosticCode::InvalidPropertyValue), 1);
    // fox:header and fox:alt-text of the other namespace
    assert_eq!(count(DiagnosticCode::UnsupportedExtensionAttribute), 2);
}

/// SVG 1.1, 5.4: `<title>` and `<desc>` describe the element that they are in. The author of
/// the document has the last word.
#[test]
fn svg_pictures_describe_themselves() {
    for (attributes, content, expected) in [
        (
            "",
            "<s:title>A &amp;\n <![CDATA[<b>]]></s:title><s:rect/>",
            Some("A & <b>"),
        ),
        (
            "",
            "<s:desc>long</s:desc><s:title>short</s:title>",
            Some("short"),
        ),
        (
            "",
            "<s:title> </s:title><s:desc>long</s:desc>",
            Some("long"),
        ),
        (
            "fox:alt-text='mine'",
            "<s:title>short</s:title>",
            Some("mine"),
        ),
        ("", "<s:g><s:title>a part</s:title></s:g>", None),
        ("", "", None),
    ] {
        let tree = parse(&format!(
            "<fo:instream-foreign-object {attributes}>\
             <s:svg xmlns:s='http://www.w3.org/2000/svg'>{content}</s:svg>\
             </fo:instream-foreign-object>"
        ));
        let mut found = tree
            .iter()
            .filter_map(|(_, node)| node.accessibility.as_deref());
        let found = found
            .next()
            .and_then(|access| access.alternative_text.as_deref());
        assert_eq!(found, expected, "{content}");
    }
    let tree = parse(
        "<fo:instream-foreign-object><m:math xmlns:m='urn:math'><m:title>x</m:title></m:math>\
         </fo:instream-foreign-object>",
    );
    assert!(tree.iter().all(|(_, node)| node.accessibility.is_none()));
}

/// Namespaces in XML 1.0, 3: a prefix has no meaning of its own.
#[test]
fn corners_are_those_of_the_namespace_and_not_of_the_prefix() {
    let tree = parse(
        "<fo:block xmlns:fox='urn:other' fox:border-radius='3pt' xmlns:f='urn:third'
             f:border-before-start-radius='4pt'/>
         <fo:block fox:border-radius='5pt'/>",
    );
    let radii: Vec<_> = tree
        .iter()
        .filter(|(_, node)| matches!(node.data, FoNodeData::Block))
        .map(|(_, node)| node.style.border.radii.before_start.inline.to_pt())
        .collect();
    assert_eq!(radii, [0.0, 5.0]);
    let expected = [DiagnosticCode::UnsupportedExtensionAttribute; 2];
    assert_eq!(codes(&tree), expected);
}
