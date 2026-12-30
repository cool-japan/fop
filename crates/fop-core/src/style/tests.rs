//! Styles computed from documents
//!
//! The expected values are worked out from the section of XSL-FO 1.1 that is
//! named in the test.

use super::*;
use crate::{Color, FoNode, FoTree, FoTreeBuilder, Length};
use fop_types::{ColorStop, DiagnosticCode, Gradient};

/// Parses `content` in a flow. `outer` are attributes of `fo:root`.
fn parse_in(outer: &str, content: &str) -> FoTree {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" {outer}>
<fo:layout-master-set>
<fo:simple-page-master master-name="page">
<fo:region-body region-name="main" column-count="3" column-gap="9pt"/>
</fo:simple-page-master>
<fo:page-sequence-master master-name="pages">
<fo:single-page-master-reference master-reference="page"/>
</fo:page-sequence-master>
</fo:layout-master-set>
<fo:page-sequence master-reference="pages">
<fo:flow flow-name="main">
{content}
</fo:flow>
</fo:page-sequence>
</fo:root>"#
    );
    FoTreeBuilder::new()
        .parse_str(&document)
        .expect("test: a document")
}

fn node<'t>(tree: &'t FoTree, id: &str) -> &'t FoNode {
    let id = tree.id_registry().lookup_id(id).expect("test: an id");
    tree.get(id).expect("test: a node")
}

/// The style of the element with `id="x"` in a document without problems
fn style(content: &str) -> Arc<ComputedStyle> {
    let tree = parse_in("", content);
    let warnings: Vec<String> = tree
        .diagnostics
        .iter()
        .filter(|d| d.code != DiagnosticCode::InvalidNesting)
        .map(ToString::to_string)
        .collect();
    assert!(warnings.is_empty(), "{content}: {warnings:?}");
    Arc::clone(&node(&tree, "x").style)
}

/// The style of `<fo:block id="x" ...>`
fn block(attributes: &str) -> Arc<ComputedStyle> {
    style(&format!(r#"<fo:block id="x" {attributes}/>"#))
}

fn pt(points: f64) -> Length {
    Length::from_pt(points)
}

fn fixed(points: f64) -> LengthPercent {
    LengthPercent::fixed(pt(points))
}

fn of(points: f64, percent: f32, base: PercentBase) -> LengthPercent {
    LengthPercent::new(pt(points), percent, base)
}

// ── inheritance ─────────────────────────────────────────────────────────────

#[test]
fn values_are_inherited_through_every_element() {
    for content in [
        r#"<fo:wrapper color="red"><fo:block id="x"/></fo:wrapper>"#,
        r#"<fo:block color="red"><fo:wrapper><fo:inline id="x"/></fo:wrapper></fo:block>"#,
        r#"<fo:block color="red"><fo:basic-link internal-destination="x"><fo:inline id="x"/></fo:basic-link></fo:block>"#,
        r#"<fo:table color="red"><fo:table-body><fo:table-row><fo:table-cell><fo:block id="x"/></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#,
        r#"<fo:list-block color="red"><fo:list-item><fo:list-item-label id="x"><fo:block/></fo:list-item-label><fo:list-item-body><fo:block/></fo:list-item-body></fo:list-item></fo:list-block>"#,
        r#"<fo:block color="red"><fo:footnote><fo:inline/><fo:footnote-body id="x"><fo:block/></fo:footnote-body></fo:footnote></fo:block>"#,
    ] {
        assert_eq!(style(content).text.color, Color::RED, "{content}");
    }
}

#[test]
fn values_on_the_root_are_inherited() {
    let tree = parse_in(
        r#"font-family="Foo, sans-serif" font-size="9pt" text-align="end" xml:lang="ja-JP""#,
        r#"<fo:block id="x">text</fo:block>"#,
    );
    let style = &node(&tree, "x").style;
    assert_eq!(style.font.size, pt(9.0));
    assert_eq!(
        *style.font.family,
        [
            FontFamily::Name("Foo".into()),
            FontFamily::Generic(GenericFamily::SansSerif)
        ]
    );
    assert_eq!(style.text.align, TextAlign::End);
    assert_eq!(style.language.language.as_deref(), Some("ja"));
    assert_eq!(style.language.country.as_deref(), Some("JP"));
    // Text has the style of its parent, and it is the same one.
    let (_, text) = tree.iter().next_back().expect("test: text");
    assert_eq!(text.data.element_name(), "#text");
    assert!(Arc::ptr_eq(&text.style, style));
}

/// Section 5.1.4: the computed value is inherited, not the specified one.
#[test]
fn computed_values_are_inherited() {
    let nested = |outer: &str| {
        style(&format!(
            r#"<fo:block font-size="10pt" {outer}><fo:block id="x" font-size="20pt"/></fo:block>"#
        ))
    };
    assert_eq!(nested(r#"text-indent="2em""#).text.indent, fixed(20.0));
    // Section 7.16.4: a number is inherited as such, a percentage is not.
    assert_eq!(
        nested(r#"line-height="1.5""#).text.line_height,
        LineHeight::Factor(1.5)
    );
    let LineHeight::Space(space) = nested(r#"line-height="150%""#).text.line_height else {
        panic!("test: a length");
    };
    assert_eq!(space.optimum, fixed(15.0));
}

#[test]
fn inherit_works_for_properties_that_are_not_inherited() {
    let content = |value: &str| {
        format!(
            r#"<fo:block padding-top="3pt"><fo:block id="x" padding-top="{value}"/></fo:block>"#
        )
    };
    for (value, expected) in [("inherit", 3.0), ("from-parent()", 3.0), ("1pt", 1.0)] {
        let style = style(&content(value));
        assert_eq!(style.border.padding.before.length, fixed(expected));
    }
    let style = style(r#"<fo:block padding-top="3pt"><fo:block id="x"/></fo:block>"#);
    assert_eq!(style.border.padding.before.length, fixed(0.0));
}

/// Section 7.17.4: decorations extend over the content, in the color of the
/// object that asks for them.
#[test]
fn decorations_extend_over_the_content() {
    let style = style(
        r#"<fo:block color="red" text-decoration="underline"><fo:inline color="blue" text-decoration="overline"><fo:inline id="x" color="green" text-decoration="no-underline line-through"/></fo:inline></fo:block>"#,
    );
    assert_eq!(
        style.text.decoration,
        TextDecoration {
            underline: None,
            overline: Some(Color::BLUE),
            line_through: Some(Color::rgb(0, 128, 0)),
            blink: false,
        }
    );
}

// ── fonts ───────────────────────────────────────────────────────────────────

#[test]
fn relative_font_sizes_refer_to_the_parent() {
    for (value, expected) in [
        ("1.5em", 15.0),
        ("80%", 8.0),
        ("larger", 12.0),
        ("medium", 12.0),
        ("x-large", 17.28),
        ("2ex", 10.0),
        ("1em + 3pt", 13.0),
        ("max(0.5em, 7pt)", 7.0),
        ("8px", 6.0),
    ] {
        let style = style(&format!(
            r#"<fo:block font-size="10pt"><fo:block id="x" font-size="{value}"/></fo:block>"#
        ));
        assert_eq!(style.font.size, pt(expected), "{value}");
    }
}

#[test]
fn relative_weights_and_widths_refer_to_the_parent() {
    let style = style(
        r#"<fo:block font-weight="bold" font-stretch="condensed"><fo:block font-weight="lighter" font-stretch="wider"><fo:block id="x" font-stretch="wider"/></fo:block></fo:block>"#,
    );
    assert_eq!(style.font.weight, 400);
    // From condensed over semi-condensed, and not once more by inheritance
    assert_eq!(style.font.stretch, FontStretch::Normal);
}

/// Section 7.31.13: the shorthand sets everything it does not name to the
/// initial value.
#[test]
fn the_font_shorthand_resets_what_it_does_not_name() {
    let style = style(
        r#"<fo:block font-weight="bold" font-variant="small-caps"><fo:block id="x" font="italic 10pt/2 'Two Words', serif"/></fo:block>"#,
    );
    assert_eq!(style.font.weight, 400);
    assert_eq!(style.font.variant, FontVariant::Normal);
    assert_eq!(style.font.style, FontStyle::Italic);
    assert_eq!(style.font.size, pt(10.0));
    assert_eq!(style.text.line_height, LineHeight::Factor(2.0));
    assert_eq!(style.font.family[0], FontFamily::Name("Two Words".into()));
}

/// Section 7.17.5
#[test]
fn text_shadows() {
    let shadows = |value: &str| {
        let content = format!(
            r#"<fo:block font-size="10pt"><fo:page-number id="x" text-shadow="{value}"/></fo:block>"#
        );
        style(&content).inline.text_shadow.clone()
    };
    let shadow = |color, [horizontal, vertical, blur]: [f64; 3]| TextShadow {
        color,
        horizontal: pt(horizontal),
        vertical: pt(vertical),
        blur: pt(blur),
    };
    assert_eq!(shadows("none"), []);
    assert_eq!(
        shadows("red 1pt -2pt, 1em 1pt 3pt blue, 1pt 1pt"),
        [
            shadow(Some(Color::RED), [1.0, -2.0, 0.0]),
            shadow(Some(Color::BLUE), [10.0, 1.0, 3.0]),
            shadow(None, [1.0, 1.0, 0.0]),
        ]
    );
}

// ── borders, padding and backgrounds ────────────────────────────────────────

/// Section 5.2: the more specific property wins, whatever the order.
#[test]
fn specific_borders_win_over_general_ones() {
    for attributes in [
        r#"border-left="2pt solid red" border="1pt dashed blue""#,
        r#"border="1pt dashed blue" border-left="2pt solid red""#,
    ] {
        let sides = block(attributes).border.sides;
        assert_eq!(sides.start.width.length, fixed(2.0), "{attributes}");
        assert_eq!(sides.start.style, BorderStyle::Solid);
        assert_eq!(sides.start.color, Color::RED);
        assert_eq!(sides.end.width.length, fixed(1.0));
        assert_eq!(sides.before.style, BorderStyle::Dashed);
        assert_eq!(sides.after.color, Color::BLUE);
    }
}

/// Section 7.8: the width of a border is zero if its style is `none`, and its
/// color is that of the text.
#[test]
fn borders_depend_on_their_style_and_the_text_color() {
    let style = block(r#"color="red" border-before-width="5pt" border-after-style="solid""#);
    assert_eq!(style.border.sides.before.width.length, fixed(0.0));
    assert_eq!(style.border.sides.after.width.length, fixed(1.0));
    assert_eq!(style.border.sides.after.color, Color::RED);
}

/// Section 5.3.1: absolute sides correspond to relative ones by the writing mode.
#[test]
fn absolute_sides_follow_the_writing_mode() {
    let sides = |writing_mode: &str| {
        let content = format!(
            r#"<fo:block-container writing-mode="{writing_mode}"><fo:block id="x" padding="1pt 2pt 3pt 4pt"/></fo:block-container>"#
        );
        let padding = style(&content).border.padding;
        [padding.before, padding.end, padding.after, padding.start]
            .map(|side| side.length.length.to_pt())
    };
    assert_eq!(sides("lr-tb"), [1.0, 2.0, 3.0, 4.0]);
    assert_eq!(sides("rl-tb"), [1.0, 4.0, 3.0, 2.0]);
    assert_eq!(sides("tb-rl"), [2.0, 3.0, 4.0, 1.0]);
    assert_eq!(sides("tb"), sides("tb-rl"));
}

#[test]
fn colors_keep_their_alpha_value() {
    let style = block(
        r##"background-color="#ff000080" border="1pt solid rgba(0, 0, 255, 50%)" color="Navy""##,
    );
    assert_eq!(style.background.color, Color::rgba(255, 0, 0, 0x80));
    assert_eq!(style.border.sides.start.color, Color::rgba(0, 0, 255, 0x80));
    assert_eq!(style.text.color, Color::rgb(0, 0, 128));
}

#[test]
fn backgrounds() {
    let style = block(r#"background="url('a b.png') no-repeat 50% 2pt red""#);
    let background = &style.background;
    assert_eq!(background.image, BackgroundImage::Uri("a b.png".into()));
    assert_eq!(background.repeat, BackgroundRepeat::NoRepeat);
    assert_eq!(background.color, Color::RED);
    assert_eq!(
        background.position_horizontal,
        of(0.0, 50.0, PercentBase::PaddingRectangle)
    );
    assert_eq!(background.position_vertical, fixed(2.0));

    let stops = vec![
        ColorStop::new(0.0, Color::RED),
        ColorStop::new(1.0, Color::BLUE),
    ];
    let expected = Gradient::linear_from_angle(90.0, stops);
    for attribute in ["background", "background-image"] {
        let style = block(&format!(
            r#"{attribute}="linear-gradient(to right, red, blue)""#
        ));
        let expected = BackgroundImage::Gradient(Arc::new(expected.clone()));
        assert_eq!(style.background.image, expected, "{attribute}");
    }
}

#[test]
fn extensions_are_not_inherited() {
    let content = r#"<fo:block id="y" font-size="10pt" opacity="0.5" x-border-radius="1em" x-border-after-end-radius="1pt"><fo:block id="x"/></fo:block>"#;
    let tree = parse_in("", content);
    let outer = &node(&tree, "y").style;
    assert_eq!(outer.background.opacity, 0.5);
    assert_eq!(outer.border.radii.before_start, pt(10.0).into());
    assert_eq!(outer.border.radii.after_end, pt(1.0).into());
    let inner = &node(&tree, "x").style;
    assert_eq!(inner.background.opacity, 1.0);
    assert_eq!(inner.border.radii, CornerRadii::default());
    assert!(tree.diagnostics.is_empty());
}

/// The names and the two values of Apache FOP. Its namespace can have any prefix.
#[test]
fn corners_have_two_radii() {
    let radius = |inline, block| CornerRadius {
        inline: pt(inline),
        block: pt(block),
    };
    let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xmlns:e="http://xmlgraphics.apache.org/fop/extensions" xmlns:fox="http://xmlgraphics.apache.org/fop/extensions"><fo:layout-master-set><fo:simple-page-master master-name="m"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body"><fo:block id="a" font-size="10pt" fox:border-after-end-radius="1pt" fox:border-radius=" 2em  (1pt + 2pt) " x-border-before-end-radius="1pt + 3pt"/><fo:block id="b" e:border-before-start-radius="4pt 5pt" e:border-after-start-radius="6pt"/><fo:block id="c" fox:border-radius="1pt 2pt 3pt"/><fo:block id="d" fox:border-radius="1pt -2pt"/></fo:flow></fo:page-sequence></fo:root>"#;
    let tree = FoTreeBuilder::new().parse_str(document);
    let tree = tree.expect("test: a document");
    let radii = |id| node(&tree, id).style.border.radii;
    let expected = CornerRadii {
        before_start: radius(20.0, 3.0),
        before_end: radius(4.0, 4.0),
        after_end: radius(1.0, 1.0),
        after_start: radius(20.0, 3.0),
    };
    assert_eq!(radii("a"), expected);
    let expected = CornerRadii {
        before_start: radius(4.0, 5.0),
        after_start: radius(6.0, 6.0),
        ..CornerRadii::default()
    };
    assert_eq!(radii("b"), expected);
    // Three values and a negative one are not valid.
    assert_eq!(radii("c"), CornerRadii::default());
    assert_eq!(radii("d"), CornerRadii::default());
    assert_eq!(tree.diagnostics.iter().count(), 2);
}

// ── compound properties ─────────────────────────────────────────────────────

/// Section 5.11
#[test]
fn compound_properties_keep_all_components() {
    let style = block(
        r#"space-before="3pt" space-before.maximum="1em" space-before.precedence="force"
           space-after.optimum="4pt" space-after.conditionality="retain"
           padding-before="2pt" padding-before.conditionality="retain""#,
    );
    let before = style.margin.space_before;
    assert_eq!(before.minimum, fixed(3.0));
    assert_eq!(before.optimum, fixed(3.0));
    assert_eq!(before.maximum, fixed(12.0));
    assert_eq!(before.precedence, SpacePrecedence::Force);
    assert_eq!(before.conditionality, Conditionality::Discard);
    let after = style.margin.space_after;
    assert_eq!(after.minimum, fixed(0.0));
    assert_eq!(after.optimum, fixed(4.0));
    // The maximum is never below the optimum.
    assert_eq!(after.maximum, fixed(4.0));
    assert_eq!(after.conditionality, Conditionality::Retain);
    let padding = style.border.padding.before;
    assert_eq!(padding.length, fixed(2.0));
    assert_eq!(padding.conditionality, Conditionality::Retain);
}

#[test]
fn components_of_keeps_are_inherited_one_by_one() {
    let style = style(
        r#"<fo:block keep-together.within-page="5"><fo:block id="x" keep-together.within-column="always" keep-with-next="always"/></fo:block>"#,
    );
    assert_eq!(
        style.stacking.keep_together,
        Keep {
            within_line: KeepStrength::Auto,
            within_column: KeepStrength::Always,
            within_page: KeepStrength::Integer(5),
        }
    );
    assert_eq!(
        style.breaks.keep_with_next.within_line,
        KeepStrength::Always
    );
    assert!(KeepStrength::Always > KeepStrength::Integer(i32::MAX));
    assert!(KeepStrength::Integer(i32::MIN) > KeepStrength::Auto);
}

/// Section 7.16.4: the short forms have precedence `force` and conditionality
/// `retain`.
#[test]
fn line_height_is_a_space() {
    let space = |attributes: &str| match block(attributes).text.line_height {
        LineHeight::Space(space) => space,
        other => panic!("{attributes}: {other:?}"),
    };
    for attributes in [
        r#"line-height="14pt""#,
        r#"font="12pt/14pt serif""#,
        r#"line-height="14pt" line-height.minimum="14pt""#,
    ] {
        let expected = Space {
            minimum: fixed(14.0),
            optimum: fixed(14.0),
            maximum: fixed(14.0),
            precedence: SpacePrecedence::Force,
            conditionality: Conditionality::Retain,
        };
        assert_eq!(space(attributes), expected, "{attributes}");
    }
    let given = space(
        r#"line-height="14pt" line-height.precedence="3" line-height.conditionality="discard""#,
    );
    assert_eq!(given.precedence, SpacePrecedence::Value(3));
    assert_eq!(given.conditionality, Conditionality::Discard);
    // What an ancestor has set is not set back.
    let content = r#"<fo:block line-height="14pt" line-height.conditionality="discard"><fo:block id="x" line-height.maximum="20pt"/></fo:block>"#;
    let LineHeight::Space(inherited) = style(content).text.line_height else {
        panic!("test: a space");
    };
    assert_eq!(inherited.conditionality, Conditionality::Discard);
    assert_eq!(inherited.precedence, SpacePrecedence::Force);
    assert_eq!(inherited.maximum, fixed(20.0));
}

/// Section 7.16.4, and 5.10.4 for the functions: only the value of an ancestor as
/// a whole comes with its precedence.
#[test]
fn line_heights_computed_from_an_ancestor_are_their_own() {
    for (value, points, is_inherited) in [
        ("inherit", 14.0, true),
        ("from-parent('line-height')", 14.0, true),
        ("from-parent()", 14.0, true),
        ("inherited-property-value('line-height')", 14.0, true),
        ("from-parent('font-size')", 10.0, false),
        ("from-parent('font-size') * 2", 20.0, false),
    ] {
        let content = format!(
            r#"<fo:block font-size="10pt" line-height="14pt" line-height.precedence="3" line-height.conditionality="discard"><fo:block id="x" font-size="8pt" line-height="{value}"/></fo:block>"#
        );
        let LineHeight::Space(space) = style(&content).text.line_height else {
            panic!("{value}: not a space");
        };
        assert_eq!(space.optimum, fixed(points), "{value}");
        let expected = if is_inherited {
            (SpacePrecedence::Value(3), Conditionality::Discard)
        } else {
            (SpacePrecedence::Force, Conditionality::Retain)
        };
        assert_eq!(
            (space.precedence, space.conditionality),
            expected,
            "{value}"
        );
    }
}

/// Section 7.14.3: percentages refer to the line height of the parent.
#[test]
fn baseline_shifts_are_parts_of_the_line_height_of_the_parent() {
    for (parent, own, expected) in [
        (
            r#"line-height="30pt""#,
            r#"baseline-shift="10%""#,
            fixed(3.0),
        ),
        (
            r#"line-height="30pt""#,
            r#"baseline-shift="10%" font-size="20pt" line-height="50pt""#,
            fixed(3.0),
        ),
        (
            r#"line-height="1.5""#,
            r#"baseline-shift="20%" font-size="20pt""#,
            fixed(3.0),
        ),
        (
            r#"line-height="200%""#,
            r#"baseline-shift="-20%""#,
            fixed(-4.0),
        ),
        (
            r#"line-height="30pt""#,
            r#"baseline-shift="1em - 10%""#,
            fixed(7.0),
        ),
        (
            r#"line-height="30pt""#,
            r#"baseline-shift="2pt""#,
            fixed(2.0),
        ),
        // How high these lines are is up to layout.
        (
            "",
            r#"baseline-shift="20%""#,
            of(0.0, 20.0, PercentBase::LineHeight),
        ),
        (
            "",
            r#"baseline-shift="20% + 1pt""#,
            of(1.0, 20.0, PercentBase::LineHeight),
        ),
    ] {
        let content =
            format!(r#"<fo:block font-size="10pt" {parent}><fo:inline id="x" {own}/></fo:block>"#);
        let shift = style(&content).inline.baseline_shift;
        assert_eq!(shift, BaselineShift::Length(expected), "{parent} {own}");
    }
}

/// Section 7.14.1: what percentages refer to depends on the object. Section
/// 7.31.22 passes those of `vertical-align` on.
#[test]
fn alignment_points_are_parts_of_the_object_itself() {
    let graphic = of(0.0, 20.0, PercentBase::BlockProgressionDimension);
    for name in ["alignment-adjust", "vertical-align"] {
        for (element, line_height, expected) in [
            ("external-graphic src='a.png'", "30pt", graphic),
            ("character character='c'", "30pt", fixed(4.0)),
            ("inline", "30pt", fixed(6.0)),
            ("inline", "1.5", fixed(6.0)),
            ("inline", "normal", of(0.0, 20.0, PercentBase::LineHeight)),
        ] {
            let content = format!(
                r#"<fo:block font-size="10pt" line-height="50pt"><fo:{element} id="x" font-size="20pt" line-height="{line_height}" {name}="20%"/></fo:block>"#
            );
            let adjust = style(&content).inline.alignment_adjust;
            let expected = AlignmentAdjust::Length(expected);
            assert_eq!(adjust, expected, "{name} on fo:{element}, {line_height}");
        }
    }
}

/// Section 7.31.24: `xml:lang` is a shorthand for language, script and country,
/// whose tags are those of RFC 5646.
#[test]
fn languages_have_a_script_and_a_country() {
    for (attributes, language, script, country) in [
        ("xml:lang='de-CH'", "de", None, Some("CH")),
        ("xml:lang='zh-Hant'", "zh", Some("Hant"), None),
        ("xml:lang='zh-Hant-TW'", "zh", Some("Hant"), Some("TW")),
        (
            "xml:lang='zh-Hant-TW' script='Latn'",
            "zh",
            Some("Latn"),
            Some("TW"),
        ),
        ("xml:lang='es-419'", "es", None, Some("419")),
    ] {
        let style = block(attributes);
        let found = &style.language;
        let found = (
            found.language.as_deref(),
            found.script.as_deref(),
            found.country.as_deref(),
        );
        assert_eq!(found, (Some(language), script, country), "{attributes}");
    }
}

/// XML 1.0, 2.12: `xml:lang=""` takes back the language of the elements around it, and XSL-FO 1.1,
/// 7.31.24, allows `inherit`, which is no language.
#[test]
fn a_language_can_be_taken_back_or_inherited() {
    for (value, expected) in [
        ("", None),
        (" ", None),
        ("none", None),
        ("inherit", Some("de")),
    ] {
        let content = format!(
            r#"<fo:block xml:lang="de-1996"><fo:block id="x" xml:lang="{value}"/></fo:block>"#
        );
        let style = style(&content);
        let tag = expected.map(|_| "de-1996");
        assert_eq!(style.language.language.as_deref(), expected, "{value:?}");
        assert_eq!(style.language.tag.as_deref(), tag, "{value:?}");
    }
}

// ── indents and sizes ───────────────────────────────────────────────────────

/// Section 5.3.2
#[test]
fn margins_become_indents() {
    let inside = |attributes: &str| {
        let content =
            format!(r#"<fo:block start-indent="20pt"><fo:block id="x" {attributes}/></fo:block>"#);
        style(&content).stacking.start_indent
    };
    assert_eq!(inside(""), fixed(20.0));
    assert_eq!(inside(r#"start-indent="5pt""#), fixed(5.0));
    assert_eq!(
        inside(r#"margin-left="10pt" padding-left="3pt" border-left="2pt solid""#),
        fixed(35.0)
    );
    assert_eq!(inside(r#"margin-left="1cm + 1em""#), fixed(60.346));
    assert_eq!(
        inside(r#"margin-left="10%""#),
        of(20.0, 10.0, PercentBase::ContainingBlockWidth)
    );
    // The margin is added to nothing in a new reference area.
    let content = r#"<fo:block start-indent="20pt"><fo:block-container id="x" margin-left="10pt"/></fo:block>"#;
    assert_eq!(style(content).stacking.start_indent, fixed(10.0));
}

#[test]
fn margins_become_spaces() {
    let space = block(r#"margin-top="10pt""#).margin.space_before;
    assert_eq!(space.optimum, fixed(10.0));
    assert_eq!(space.conditionality, Conditionality::Retain);
}

/// Sections 7.30.11 and 7.30.12
#[test]
fn list_functions_stay_exact() {
    let list = |label: &str, body: &str| {
        format!(
            r#"<fo:list-block start-indent="5pt" provisional-distance-between-starts="30pt" provisional-label-separation="4pt"><fo:list-item><fo:list-item-label end-indent="label-end()" {label}><fo:block/></fo:list-item-label><fo:list-item-body start-indent="body-start()" {body}><fo:block/></fo:list-item-body></fo:list-item></fo:list-block>"#
        )
    };
    let label = style(&list(r#"id="x""#, ""));
    assert_eq!(
        label.stacking.end_indent,
        of(-31.0, 100.0, PercentBase::InlineProgressionDimension)
    );
    // 5pt + 30pt - 4pt is where the label ends.
    let width = pt(200.0);
    let end = width - label.stacking.end_indent.resolve(width);
    assert_eq!(end, pt(31.0));
    let body = style(&list("", r#"id="x""#));
    assert_eq!(body.stacking.start_indent, fixed(35.0));
}

#[test]
fn sizes_correspond_to_the_writing_mode() {
    let container = |attributes: &str| {
        let content =
            format!(r#"<fo:block-container id="x" {attributes}><fo:block/></fo:block-container>"#);
        let dimensions = Arc::clone(&style(&content).dimensions);
        (
            dimensions.inline_progression.optimum,
            dimensions.block_progression.optimum,
        )
    };
    let (width, height) = (
        AutoLength::Length(fixed(20.0)),
        AutoLength::Length(fixed(30.0)),
    );
    let size = r#"width="20pt" height="30pt""#;
    assert_eq!(container(size), (width, height));
    let vertical = format!(r#"writing-mode="tb-rl" {size}"#);
    assert_eq!(container(&vertical), (height, width));
    for value in ["100% - 32pt", "calc(100% - 32pt)"] {
        assert_eq!(
            container(&format!(r#"width="{value}""#)).0,
            AutoLength::Length(of(-32.0, 100.0, PercentBase::ContainingBlockWidth)),
            "{value}"
        );
    }
}

/// 7.31.21: the sheet that the formatter takes is A4.
#[test]
fn sheets_are_turned_by_their_size() {
    let [narrow, wide] = [210.0, 297.0].map(|mm| PageSize::Length(Length::from_mm(mm)));
    for (size, expected) in [
        ("landscape", (wide, narrow)),
        ("portrait", (narrow, wide)),
        ("auto", (PageSize::Auto, PageSize::Auto)),
    ] {
        let document = format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="m" size="{size}"><fo:region-body/></fo:simple-page-master></fo:layout-master-set><fo:page-sequence master-reference="m"><fo:flow flow-name="xsl-region-body"><fo:block/></fo:flow></fo:page-sequence></fo:root>"#
        );
        let tree = FoTreeBuilder::new()
            .parse_str(&document)
            .expect("test: a document");
        assert!(tree.diagnostics.is_empty());
        let mut nodes = tree.iter().map(|(_, node)| &node.style.page);
        let page = nodes.nth(2).expect("test: a page master");
        assert_eq!((page.width, page.height), expected, "{size}");
    }
}

#[test]
fn minima_and_maxima_are_kept() {
    let style = style(
        r#"<fo:block-container id="x" min-width="10pt" width="20pt" max-width="none" block-progression-dimension.minimum="5pt"><fo:block/></fo:block-container>"#,
    );
    let length = |points| AutoLength::Length(fixed(points));
    let inline = style.dimensions.inline_progression;
    assert_eq!(inline.minimum, length(10.0));
    assert_eq!(inline.optimum, length(20.0));
    assert_eq!(inline.maximum, AutoLength::Auto);
    let block = style.dimensions.block_progression;
    assert_eq!(block.minimum, length(5.0));
    assert_eq!(block.optimum, AutoLength::Auto);
}

// ── tables ──────────────────────────────────────────────────────────────────

#[test]
fn column_widths_keep_their_proportional_part() {
    let width = |value: &str| {
        let content =
            format!(r#"<fo:table><fo:table-column id="x" column-width="{value}"/></fo:table>"#);
        style(&content).table.column_width
    };
    assert_eq!(
        width("1in + proportional-column-width(2)"),
        ColumnWidth::Given {
            fixed: fixed(72.0),
            share: 2.0
        }
    );
    assert_eq!(
        width("25%"),
        ColumnWidth::Given {
            fixed: of(0.0, 25.0, PercentBase::InlineProgressionDimension),
            share: 0.0
        }
    );
}

/// Section 5.10.4: a property of the column that the cell is in, which rows
/// spanned by cells above determine.
#[test]
fn from_table_column_takes_spans_into_account() {
    let content = r#"<fo:table>
        <fo:table-column number-columns-repeated="2" text-align="center"/>
        <fo:table-column text-align="end"/>
        <fo:table-body>
          <fo:table-row>
            <fo:table-cell number-rows-spanned="2"><fo:block/></fo:table-cell>
            <fo:table-cell><fo:block id="a" text-align="from-table-column()"/></fo:table-cell>
            <fo:table-cell id="b" text-align="from-table-column()"><fo:block/></fo:table-cell>
          </fo:table-row>
          <fo:table-row>
            <fo:table-cell id="c"><fo:block/></fo:table-cell>
            <fo:table-cell id="d" text-align="from-table-column()"><fo:block/></fo:table-cell>
          </fo:table-row>
        </fo:table-body></fo:table>"#;
    let tree = parse_in("", content);
    assert!(tree.diagnostics.is_empty());
    let align = |id| node(&tree, id).style.text.align;
    assert_eq!(align("a"), TextAlign::Center);
    assert_eq!(align("b"), TextAlign::End);
    assert_eq!(align("d"), TextAlign::End);
    assert_eq!(node(&tree, "c").style.table.column_number, 2);
    assert_eq!(node(&tree, "d").style.table.column_number, 3);
}

/// Section 7.28.1
#[test]
fn border_precedence_depends_on_the_element() {
    let content = r#"<fo:table id="t" border-before-precedence="force"><fo:table-body><fo:table-row id="r"><fo:table-cell id="c"><fo:block/></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#;
    let tree = parse_in("", content);
    let precedence = |id: &str| node(&tree, id).style.border.sides;
    assert_eq!(precedence("t").before.precedence, BorderPrecedence::Force);
    assert_eq!(precedence("t").start.precedence, BorderPrecedence::Value(6));
    assert_eq!(precedence("r").start.precedence, BorderPrecedence::Value(3));
    assert_eq!(precedence("c").start.precedence, BorderPrecedence::Value(5));
}

// ── functions that look further than the parent ─────────────────────────────

#[test]
fn values_can_come_from_the_page_master() {
    let style =
        style(r#"<fo:block id="x" start-indent="from-page-master-region('column-gap') * 2"/>"#);
    assert_eq!(style.stacking.start_indent, fixed(18.0));
}

/// 6.4.5: on the page sequence it is the region of the flow. The flow inherits the
/// writing mode; the orientation can be another one in every region and stays there.
#[test]
fn page_sequences_can_have_the_directions_of_their_page_master() {
    for (reference, direction) in [("m", "rl-tb"), ("s", "rl-tb"), ("none", "lr-tb")] {
        let document = format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="m"><fo:region-body region-name="b" writing-mode="rl-tb" reference-orientation="90"/><fo:region-before writing-mode="lr-tb"/></fo:simple-page-master><fo:page-sequence-master master-name="s"><fo:single-page-master-reference master-reference="m"/></fo:page-sequence-master></fo:layout-master-set><fo:page-sequence id="p" master-reference="{reference}" writing-mode="from-page-master-region()" reference-orientation="from-page-master-region()"><fo:flow flow-name="b"><fo:block id="x"/></fo:flow></fo:page-sequence></fo:root>"#
        );
        let tree = crate::FoTreeBuilder::new()
            .parse_str(&document)
            .expect("test: a valid document");
        for id in ["p", "x"] {
            let mode = node(&tree, id).style.language.writing_mode;
            assert_eq!(mode.as_str(), direction, "{id} with {reference}");
        }
        let style = &node(&tree, "p").style;
        assert_eq!(style.dimensions.reference_orientation, 0);
        assert!(tree.diagnostics.is_empty());
    }
}

#[test]
fn values_can_come_from_the_nearest_ancestor_that_has_one() {
    let style = style(
        r#"<fo:block space-before="7pt"><fo:block space-before="8pt"><fo:block><fo:block id="x" space-before="from-nearest-specified-value()"/></fo:block></fo:block></fo:block>"#,
    );
    assert_eq!(style.margin.space_before.optimum, fixed(8.0));
}

/// An invalid value is ignored, which XSL-FO leaves to us, and so it must not end
/// the search for an ancestor that has one.
#[test]
fn invalid_values_are_not_specified() {
    let content = r#"<fo:block space-before="7pt"><fo:block space-before="1pt 2pt"><fo:block id="x" space-before="from-nearest-specified-value()"/></fo:block></fo:block>"#;
    let tree = parse_in("", content);
    let codes: Vec<_> = tree.diagnostics.iter().map(|d| d.code).collect();
    assert_eq!(codes, [DiagnosticCode::InvalidPropertyValue]);
    let space = &node(&tree, "x").style.margin.space_before;
    assert_eq!(space.optimum, fixed(7.0));
}

// ── markers ─────────────────────────────────────────────────────────────────

/// Sections 6.13.5 and 6.13.6: the content of a marker inherits where it is
/// retrieved.
#[test]
fn markers_inherit_where_they_are_retrieved() {
    let document = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
<fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/><fo:region-before/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="p">
<fo:static-content flow-name="xsl-region-before" color="blue" font-size="8pt"><fo:block font-style="italic"><fo:retrieve-marker id="r" retrieve-class-name="m"/></fo:block></fo:static-content>
<fo:flow flow-name="xsl-region-body" color="red" font-size="20pt"><fo:block id="b"><fo:marker marker-class-name="m">one<fo:inline id="i" font-size="2em">two<fo:wrapper>three</fo:wrapper></fo:inline>four<fo:inline font-weight="bold">five</fo:inline></fo:marker></fo:block></fo:flow>
</fo:page-sequence></fo:root>"#;
    let tree = FoTreeBuilder::new()
        .parse_str(document)
        .expect("test: a document");
    assert!(tree.diagnostics.is_empty());
    let lookup = |id| tree.id_registry().lookup_id(id).expect("test: an id");
    let marker = tree.children(lookup("b")).next().expect("test: a marker");
    let styles = tree.retrieved_styles(marker, lookup("r"));

    let found: Vec<(String, f64, u16)> = tree
        .iter()
        .filter_map(|(id, node)| {
            let style = styles.get(&id)?;
            assert_eq!(style.text.color, Color::BLUE);
            assert_eq!(style.font.style, FontStyle::Italic);
            let name = match &node.data {
                crate::FoNodeData::Text(text) => text.clone(),
                data => data.element_name().to_string(),
            };
            Some((name, style.font.size.to_pt(), style.font.weight))
        })
        .collect();
    let expected = [
        ("one", 8.0, 400),
        ("inline", 16.0, 400),
        ("two", 16.0, 400),
        ("wrapper", 16.0, 400),
        ("three", 16.0, 400),
        ("four", 8.0, 400),
        ("inline", 8.0, 700),
        ("five", 8.0, 700),
    ];
    let expected = expected.map(|(name, size, weight)| (name.to_string(), size, weight));
    assert_eq!(found, expected);
    // Only an element that retrieves markers has a context for them.
    assert!(tree.retrieved_styles(marker, lookup("b")).is_empty());
}

// ── sharing ─────────────────────────────────────────────────────────────────

#[test]
fn equal_styles_are_shared() {
    let row = r#"<fo:table-row><fo:table-cell padding="2pt"><fo:block font-size="9pt">a</fo:block></fo:table-cell></fo:table-row>"#;
    let tree = parse_in(
        "",
        &format!(
            "<fo:table><fo:table-body>{}</fo:table-body></fo:table>",
            row.repeat(100)
        ),
    );
    let mut styles: Vec<*const ComputedStyle> = tree
        .iter()
        .filter(|(_, node)| node.data == crate::FoNodeData::TableCell)
        .map(|(_, node)| Arc::as_ptr(&node.style))
        .collect();
    assert_eq!(styles.len(), 100);
    styles.dedup();
    assert_eq!(styles.len(), 1);
}

#[test]
fn unchanged_groups_are_shared_with_the_parent() {
    let tree = parse_in(
        "",
        r#"<fo:block id="x" font-size="9pt" space-before="3pt"><fo:block id="y" color="red"/></fo:block>"#,
    );
    let (outer, inner) = (&node(&tree, "x").style, &node(&tree, "y").style);
    assert!(Arc::ptr_eq(&outer.font, &inner.font));
    assert!(!Arc::ptr_eq(&outer.text, &inner.text));
    let initial = ComputedStyle::initial();
    assert!(Arc::ptr_eq(&inner.margin, &initial.margin));
}

/// Section 5.9: in an expression a minus with a space before it subtracts, and only the result
/// has to be a size that the property can have.
#[test]
fn subtractions_with_spaces() {
    let container = |attributes: &str| {
        let content = r#"<fo:block/></fo:block-container>"#;
        style(&format!(
            r#"<fo:block-container id="x" {attributes}>{content}"#
        ))
    };
    let style = container(r#"font-size="22pt -2pt" width="80pt -20pt" padding-start="5pt - 2pt""#);
    assert_eq!(style.font.size, pt(20.0));
    let same = container(r#"width="60pt" padding-start="3pt""#);
    assert_eq!(style.dimensions, same.dimensions);
    assert_eq!(style.border, same.border);

    let wrong = r#"<fo:block-container id="x" width="20pt -80pt"><fo:block/></fo:block-container>"#;
    let tree = parse_in("", wrong);
    assert_eq!(tree.diagnostics.iter().count(), 1);
    assert_eq!(node(&tree, "x").style.dimensions, container("").dimensions);
}
