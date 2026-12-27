//! Tests of elements and property values: legal ones are kept, others reported

use super::*;
use crate::properties::{PropertyId, PropertyValue};
use crate::tree::PagePosition;
use fop_types::{Color, Length};

fn parse(content: &str) -> FoArena<'static> {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xmlns:fox="http://xmlgraphics.apache.org/fop/extensions">{content}</fo:root>"#
    );
    FoTreeBuilder::new()
        .parse(document.as_bytes())
        .expect("test: document is not aborted")
}

/// Parse a block with these attributes; return its explicit properties by name
/// and the warnings.
fn block(attributes: &str) -> (FoArena<'static>, Vec<(DiagnosticCode, String)>) {
    let arena = parse(&format!("<fo:block {attributes}/>"));
    let warnings = arena
        .diagnostics
        .iter()
        .map(|d| (d.code, d.message.clone()))
        .collect();
    (arena, warnings)
}

fn explicit(arena: &FoArena<'_>, property: PropertyId) -> Option<PropertyValue> {
    let (_, node) = arena
        .iter()
        .find(|(_, node)| matches!(node.data, FoNodeData::Block { .. }))
        .expect("test: block");
    let properties = node.data.properties().expect("test: properties");
    properties
        .is_explicit(property)
        .then(|| properties.get(property).expect("test: value"))
}

/// The value of a property of a block that must not cause a warning.
fn accepted(attributes: &str, property: PropertyId) -> Option<PropertyValue> {
    let (arena, warnings) = block(attributes);
    assert!(warnings.is_empty(), "{attributes}: {warnings:?}");
    explicit(&arena, property)
}

/// Check that an attribute is reported and leaves the property unset.
fn rejected(attributes: &str, property: PropertyId, code: DiagnosticCode) {
    let (arena, warnings) = block(attributes);
    assert_eq!(explicit(&arena, property), None, "{attributes}");
    assert_eq!(warnings.len(), 1, "{attributes}: {warnings:?}");
    assert_eq!(warnings[0].0, code, "{attributes}: {warnings:?}");
}

fn pt(points: f64) -> Option<PropertyValue> {
    Some(PropertyValue::Length(Length::from_pt(points)))
}

fn color(red: u8, green: u8, blue: u8) -> Option<PropertyValue> {
    Some(PropertyValue::Color(Color::rgb(red, green, blue)))
}

fn string(text: &'static str) -> Option<PropertyValue> {
    Some(PropertyValue::String(text.into()))
}

const INVALID: DiagnosticCode = DiagnosticCode::InvalidPropertyValue;
const UNSUPPORTED: DiagnosticCode = DiagnosticCode::UnsupportedPropertyValue;

#[test]
fn colors() {
    for (value, expected) in [
        ("#ccc", color(204, 204, 204)),
        ("green", color(0, 128, 0)),
        ("darkred", color(139, 0, 0)),
        ("rgb(1, 2, 3)", color(1, 2, 3)),
        ("rgb(100%, 0%, 0%)", color(255, 0, 0)),
    ] {
        let attributes = format!("color='{value}'");
        assert_eq!(
            accepted(&attributes, PropertyId::Color),
            expected,
            "{value}"
        );
    }
    for value in ["bogus", "#日本", "#é12345", "rgb(1,2)", "12pt", ""] {
        rejected(&format!("color='{value}'"), PropertyId::Color, INVALID);
    }
}

#[test]
fn color_names_are_words_elsewhere() {
    assert_eq!(
        accepted("font-family='red'", PropertyId::FontFamily),
        string("red")
    );
}

#[test]
fn border_shorthands() {
    for (value, width, style, expected) in [
        (
            "0.5pt solid #ccc",
            pt(0.5),
            string("solid"),
            color(204, 204, 204),
        ),
        (
            "lightgray 1pt solid",
            pt(1.0),
            string("solid"),
            color(211, 211, 211),
        ),
        (
            "thick dashed rgb(1, 2, 3)",
            pt(2.0),
            string("dashed"),
            color(1, 2, 3),
        ),
        ("0 solid black", pt(0.0), string("solid"), color(0, 0, 0)),
        ("0", pt(0.0), None, None),
        ("1pt hidden", pt(1.0), string("hidden"), None),
        ("1pt none red", pt(1.0), string("none"), color(255, 0, 0)),
    ] {
        for shorthand in ["border", "border-left"] {
            let attributes = format!("{shorthand}='{value}'");
            let (arena, warnings) = block(&attributes);
            assert!(warnings.is_empty(), "{attributes}: {warnings:?}");
            assert_eq!(
                explicit(&arena, PropertyId::BorderLeftWidth),
                width,
                "{value}"
            );
            assert_eq!(
                explicit(&arena, PropertyId::BorderLeftStyle),
                style,
                "{value}"
            );
            assert_eq!(
                explicit(&arena, PropertyId::BorderLeftColor),
                expected,
                "{value}"
            );
        }
    }
    for value in ["1pt solid bogus", "1pt 2pt solid", "-1pt solid", ""] {
        let attributes = format!("border='{value}'");
        rejected(&attributes, PropertyId::BorderTopWidth, INVALID);
    }
}

#[test]
fn four_sided_shorthands() {
    let (arena, warnings) = block("border-color='#abc rgb(0, 128, 0)' margin='0 1pc'");
    assert!(warnings.is_empty(), "{warnings:?}");
    for (property, expected) in [
        (PropertyId::BorderTopColor, color(0xAA, 0xBB, 0xCC)),
        (PropertyId::BorderLeftColor, color(0, 128, 0)),
        (PropertyId::MarginBottom, pt(0.0)),
        (PropertyId::MarginRight, pt(12.0)),
    ] {
        assert_eq!(explicit(&arena, property), expected, "{property:?}");
    }
    rejected(
        "margin='1pt 2pt 3pt 4pt 5pt'",
        PropertyId::MarginTop,
        INVALID,
    );
    rejected("padding='1pt -2pt'", PropertyId::PaddingTop, INVALID);
    // The message names the attribute that was written.
    let (_, warnings) = block("border-style='solid wavy'");
    assert!(
        warnings[0].1.contains("\"solid wavy\" for border-style"),
        "{warnings:?}"
    );
}

#[test]
fn lengths() {
    use PropertyId::MarginLeft;
    for (value, expected) in [
        ("0", pt(0.0)),
        ("1pc", pt(12.0)),
        ("-1in", pt(-72.0)),
        (" 2.54cm ", pt(72.0)),
        ("auto", Some(PropertyValue::Auto)),
    ] {
        let attributes = format!("margin-left='{value}'");
        assert_eq!(accepted(&attributes, MarginLeft), expected, "{value}");
    }
    for value in [
        "abc",
        "10furlongs",
        "1e300pt",
        "infpt",
        "NaN",
        "inf",
        "99999999999in",
    ] {
        rejected(&format!("margin-left='{value}'"), MarginLeft, INVALID);
    }
    for value in [
        "10pt + 4pt",
        "10pt+4pt",
        "from-parent(margin-right)",
        "max(1pt, 2pt)",
    ] {
        rejected(&format!("margin-left='{value}'"), MarginLeft, UNSUPPORTED);
    }
    // A number without a unit is an error in XSL-FO, but Apache FOP reads pixels.
    let (arena, warnings) = block("margin-left='8'");
    assert_eq!(explicit(&arena, MarginLeft), pt(6.0));
    assert_eq!(warnings.len(), 1);
    // That goes for shorthands, too.
    for attributes in ["margin='0 8'", "border-left='8 solid'"] {
        let (_, warnings) = block(attributes);
        assert_eq!(warnings.len(), 1, "{attributes}: {warnings:?}");
        assert!(warnings[0].1.contains("read as 8px"), "{warnings:?}");
    }
    // A rejected value is not read as anything.
    rejected("padding-left='-5'", PropertyId::PaddingLeft, INVALID);
}

#[test]
fn legal_keywords_do_not_abort() {
    for value in ["inside", "outside", "start", "end", "justify"] {
        let attributes = format!("text-align='{value}'");
        assert_eq!(accepted(&attributes, PropertyId::TextAlign), string(value));
    }
    for value in ["error-if-overflow", "repeat"] {
        let attributes = format!("overflow='{value}'");
        assert_eq!(accepted(&attributes, PropertyId::Overflow), string(value));
    }
    assert_eq!(accepted("font-size='0pt'", PropertyId::FontSize), pt(0.0));
    assert_eq!(
        accepted("line-height='1pc'", PropertyId::LineHeight),
        pt(12.0)
    );
    assert_eq!(
        accepted("font-size='from-parent(font-size)'", PropertyId::FontSize),
        accepted("font-size='inherit'", PropertyId::FontSize)
    );
}

#[test]
fn counts_are_rounded_to_positive_integers() {
    let integer = |n| Some(PropertyValue::Integer(n));
    // XSL-FO 1.1 section 7.27.2
    for (value, expected) in [("3", 3), ("2.4", 2), ("0", 1), ("-3", 1)] {
        let attributes = format!("column-count='{value}'");
        assert_eq!(
            accepted(&attributes, PropertyId::ColumnCount),
            integer(expected),
            "{value}"
        );
    }
    // Falling back to the initial value, 2, would be the opposite of the request.
    assert_eq!(accepted("orphans='0'", PropertyId::Orphans), integer(1));
    assert_eq!(accepted("widows='0'", PropertyId::Widows), integer(1));
}

#[test]
fn functions_that_need_the_expression_language_are_reported() {
    rejected(
        "text-align='from-table-column()'",
        PropertyId::TextAlign,
        UNSUPPORTED,
    );
    rejected(
        "line-height='100%+4pt'",
        PropertyId::LineHeight,
        UNSUPPORTED,
    );
}

#[test]
fn invalid_values_fall_back_to_the_initial_value() {
    for (attributes, property) in [
        ("line-height='-1pt'", PropertyId::LineHeight),
        ("orphans='-1'", PropertyId::Orphans),
        ("break-before='always'", PropertyId::BreakBefore),
        ("text-align='middle'", PropertyId::TextAlign),
        ("font-size='-3pt'", PropertyId::FontSize),
        (
            "number-columns-spanned='1e30'",
            PropertyId::NumberColumnsSpanned,
        ),
    ] {
        rejected(attributes, property, INVALID);
    }
}

#[test]
fn deeply_nested_calc_is_rejected() {
    let value = format!("calc({}1pt{})", "(".repeat(20_000), ")".repeat(20_000));
    rejected(&format!("width='{value}'"), PropertyId::Width, INVALID);
    // Parentheses and spaces do not split a legal one.
    let width = accepted("width='calc(100% - 20pt)'", PropertyId::Width);
    assert!(
        matches!(width, Some(PropertyValue::Expression(_))),
        "{width:?}"
    );
}

#[test]
fn unknown_attributes_are_reported_once() {
    let arena = parse(
        "<fo:block fnot-size='1pt' fox:alt-text='x' space-before.optimum='1pt' xml:space='default'/>
         <fo:block fnot-size='1pt' fox:alt-text='x' space-before.optimum='1pt'/>",
    );
    let codes: Vec<_> = arena.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(
        codes,
        [
            DiagnosticCode::UnknownProperty,
            DiagnosticCode::UnsupportedExtensionAttribute,
            DiagnosticCode::UnsupportedPropertyValue,
        ]
    );
}

#[test]
fn warnings_have_a_location() {
    let arena = parse("\n  <fo:block color='bogus'/>");
    let warning = arena.diagnostics.iter().next().expect("test: warning");
    assert_eq!((warning.location.line, warning.location.column), (2, 3));
    assert!(warning.message.contains("fo:block"), "{warning}");
    assert!(warning.message.contains("\"bogus\" for color"), "{warning}");
}

#[test]
fn ids() {
    let arena = parse("<fo:block id=''/><fo:block id=''/><fo:block id=' a '/><fo:inline id='a'/>");
    assert!(!arena.id_registry().has_id(""));
    let ids: Vec<_> = arena.iter().filter_map(|(_, n)| n.id.clone()).collect();
    assert_eq!(ids, ["a"]);
    let codes: Vec<_> = arena.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, [DiagnosticCode::DuplicateId]);
}

#[test]
fn page_master_references() {
    let arena = parse(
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
    for (_, node) in arena.iter() {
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
    assert!(arena.diagnostics.is_empty());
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
        let arena = parse(&format!("<fo:{name} {attributes}><fo:block/></fo:{name}>"));
        let names: Vec<_> = arena.iter().map(|(_, n)| n.data.element_name()).collect();
        assert_eq!(names, ["root", name, "block"]);
        let codes: Vec<_> = arena.diagnostics.iter().map(|d| d.code).collect();
        if name == "page-sequence-wrapper" {
            assert!(codes.is_empty());
        } else {
            assert_eq!(codes, [DiagnosticCode::UnsupportedElement], "{name}");
        }
    }
}

#[test]
fn unknown_formatting_objects_are_reported_and_kept() {
    let arena = parse("<fo:blok my='1'><fo:block>x</fo:block></fo:blok>");
    let names: Vec<_> = arena.iter().map(|(_, n)| n.data.element_name()).collect();
    assert_eq!(names, ["root", "blok", "block", "#text"]);
    let codes: Vec<_> = arena.diagnostics.iter().map(|d| d.code).collect();
    assert!(codes.contains(&DiagnosticCode::UnknownElement), "{codes:?}");
}
