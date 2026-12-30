//! Shorthands with every number and order of components, keywords and limits
//!
//! The expected values are worked out from the section of XSL-FO 1.1 that is
//! named in the test.

use super::property_table_tests::style;
use super::*;
use crate::style::resolver::StyleResolver;
use fop_types::{Color, Length};
use oxixml_fo::FoElement;

/// The style of an element in an `fo:block` with these attributes
fn nested(
    outer: &[(&str, &str)],
    element: FoElement,
    attributes: &[(&str, &str)],
) -> Arc<ComputedStyle> {
    style(&[
        (FoElement::Root, &[]),
        (FoElement::Block, outer),
        (element, attributes),
    ])
}

fn block(attributes: &[(&str, &str)]) -> Arc<ComputedStyle> {
    nested(&[], FoElement::Block, attributes)
}

fn pt(points: f64) -> LengthPercent {
    LengthPercent::fixed(Length::from_pt(points))
}

/// The values for the top, right, bottom and left
fn physical<T: Copy, V>(sides: Sides<T>, value: impl Fn(T) -> V) -> [V; 4] {
    sides.physical(WritingMode::LrTb).map(value)
}

/// One to four values and the sides they are for (sections 7.31.3 and following):
/// top, right, bottom, left
const DISTRIBUTIONS: [(&str, [f64; 4]); 4] = [
    ("1pt", [1.0, 1.0, 1.0, 1.0]),
    ("1pt 2pt", [1.0, 2.0, 1.0, 2.0]),
    ("1pt 2pt 3pt", [1.0, 2.0, 3.0, 2.0]),
    ("1pt 2pt 3pt 4pt", [1.0, 2.0, 3.0, 4.0]),
];

#[test]
fn one_to_four_lengths_are_distributed_over_the_sides() {
    for (value, expected) in DISTRIBUTIONS {
        let expected = expected.map(pt);
        let padding = block(&[("padding", value)]).border.padding;
        assert_eq!(physical(padding, |side| side.length), expected, "{value}");

        let sides = block(&[("border-width", value), ("border-style", "solid")])
            .border
            .sides;
        assert_eq!(
            physical(sides, |side| side.width.length),
            expected,
            "{value}"
        );

        // On a block, the margins are in the spaces and indents (section 5.3.2).
        let style = block(&[("margin", value)]);
        let margin = [
            style.margin.space_before.optimum,
            style.stacking.end_indent,
            style.margin.space_after.optimum,
            style.stacking.start_indent,
        ];
        assert_eq!(margin, expected, "{value}");
        let region = *style_of_region(&[("margin", value)]).margin;
        let margin = [region.top, region.right, region.bottom, region.left];
        assert_eq!(margin, expected.map(AutoLength::Length), "{value}");
    }
}

fn style_of_region(attributes: &[(&str, &str)]) -> Arc<ComputedStyle> {
    style(&[
        (FoElement::Root, &[]),
        (FoElement::LayoutMasterSet, &[]),
        (FoElement::SimplePageMaster, &[]),
        (FoElement::RegionBody, attributes),
    ])
}

#[test]
fn one_to_four_styles_and_colors_are_distributed_over_the_sides() {
    use BorderStyle::{Dashed, Dotted, Double, Solid};
    for (value, expected) in [
        ("solid", [Solid; 4]),
        ("solid dashed", [Solid, Dashed, Solid, Dashed]),
        ("solid dashed dotted", [Solid, Dashed, Dotted, Dashed]),
        (
            "solid dashed dotted double",
            [Solid, Dashed, Dotted, Double],
        ),
    ] {
        let sides = block(&[("border-style", value)]).border.sides;
        assert_eq!(physical(sides, |side| side.style), expected, "{value}");
    }
    let (red, green, blue) = (Color::RED, Color::rgb(0, 128, 0), Color::BLUE);
    for (value, expected) in [
        ("red", [red; 4]),
        ("red green", [red, green, red, green]),
        ("red green blue", [red, green, blue, green]),
        ("red green blue black", [red, green, blue, Color::BLACK]),
    ] {
        let sides = block(&[("border-color", value), ("border-style", "solid")])
            .border
            .sides;
        assert_eq!(physical(sides, |side| side.color), expected, "{value}");
    }
}

/// Sections 7.31.3 to 7.31.7: components in any order, and the initial value for
/// those left out, also if another property would set them
#[test]
fn components_of_borders_in_any_order() {
    for value in ["2pt dashed red", "red 2pt dashed", "dashed red 2pt"] {
        for (name, index) in [
            ("border-top", 0),
            ("border-right", 1),
            ("border-bottom", 2),
            ("border-left", 3),
        ] {
            let sides = physical(block(&[(name, value)]).border.sides, |side| side);
            for (i, side) in sides.into_iter().enumerate() {
                let expected = if i == index {
                    (BorderStyle::Dashed, pt(2.0), Color::RED)
                } else {
                    (BorderStyle::None, pt(0.0), Color::BLACK)
                };
                let found = (side.style, side.width.length, side.color);
                assert_eq!(found, expected, "{name}={value}, side {i}");
            }
        }
    }
    // Only a style: the width is `medium`, the color that of the text.
    let start = block(&[("border", "solid"), ("color", "red")])
        .border
        .sides
        .start;
    assert_eq!(start.width.length, pt(1.0));
    assert_eq!(start.color, Color::RED);
    for (width, expected) in [("thin", 0.5), ("medium", 1.0), ("thick", 2.0)] {
        let value = format!("{width} solid");
        let start = block(&[("border", &value)]).border.sides.start;
        assert_eq!(start.width.length, pt(expected), "{width}");
    }
    // More specific properties win, and leave the rest alone.
    let sides = block(&[
        ("border-left-color", "red"),
        ("border", "1pt solid blue"),
        ("border-top-width", "3pt"),
    ])
    .border
    .sides;
    assert_eq!(sides.start.color, Color::RED);
    assert_eq!(sides.start.width.length, pt(1.0));
    assert_eq!(sides.before.width.length, pt(3.0));
    assert_eq!(sides.before.color, Color::BLUE);
}

/// Section 7.31.1
#[test]
fn components_of_backgrounds_in_any_order() {
    let image = || BackgroundImage::Uri("a.png".into());
    let percent = |value| LengthPercent::new(Length::ZERO, value, PercentBase::PaddingRectangle);
    let expected = Background {
        color: Color::RED,
        image: image(),
        repeat: BackgroundRepeat::RepeatX,
        attachment: BackgroundAttachment::Fixed,
        position_horizontal: percent(100.0),
        position_vertical: percent(50.0),
        opacity: 1.0,
    };
    for value in [
        "red url(a.png) repeat-x fixed right center",
        "url(a.png) repeat-x fixed 100% 50% red",
        "fixed right center red url(a.png) repeat-x",
    ] {
        assert_eq!(
            *block(&[("background", value)]).background,
            expected,
            "{value}"
        );
    }
    for (value, expected) in [
        ("none", Background::default()),
        (
            "url(a.png)",
            Background {
                image: image(),
                ..Background::default()
            },
        ),
        (
            "#00f",
            Background {
                color: Color::BLUE,
                ..Background::default()
            },
        ),
        (
            "repeat-y",
            Background {
                repeat: BackgroundRepeat::RepeatY,
                ..Background::default()
            },
        ),
    ] {
        assert_eq!(
            *block(&[("background", value)]).background,
            expected,
            "{value}"
        );
    }
    // The shorthand resets what it does not name, whatever the order.
    let style = block(&[
        ("background-repeat", "no-repeat"),
        ("background", "red"),
        ("background-attachment", "fixed"),
    ]);
    assert_eq!(style.background.repeat, BackgroundRepeat::NoRepeat);
    assert_eq!(style.background.attachment, BackgroundAttachment::Fixed);
    assert_eq!(style.background.color, Color::RED);
}

/// Section 7.31.2
#[test]
fn background_positions() {
    let percent = |value| LengthPercent::new(Length::ZERO, value, PercentBase::PaddingRectangle);
    for (value, horizontal, vertical) in [
        ("top left", percent(0.0), percent(0.0)),
        ("left top", percent(0.0), percent(0.0)),
        ("top", percent(50.0), percent(0.0)),
        ("right", percent(100.0), percent(50.0)),
        ("center", percent(50.0), percent(50.0)),
        ("bottom", percent(50.0), percent(100.0)),
        ("bottom right", percent(100.0), percent(100.0)),
        ("3pt", pt(3.0), percent(50.0)),
        ("3pt 4pt", pt(3.0), pt(4.0)),
        ("25% 4pt", percent(25.0), pt(4.0)),
    ] {
        let background = Arc::clone(&block(&[("background-position", value)]).background);
        let found = (background.position_horizontal, background.position_vertical);
        assert_eq!(found, (horizontal, vertical), "{value}");
    }
}

/// Section 7.31.13. The parent has a font size of 10pt.
#[test]
fn components_of_fonts() {
    let families = |names: &[&str]| -> Arc<[FontFamily]> {
        let family = |name: &&str| match GenericFamily::from_keyword(name) {
            Some(generic) => FontFamily::Generic(generic),
            None => FontFamily::Name((*name).into()),
        };
        names.iter().map(family).collect()
    };
    let font = |size: f64, names: &[&str]| Font {
        size: Length::from_pt(size),
        family: families(names),
        ..Font::default()
    };
    let slanted = |style| Font {
        style,
        ..font(12.0, &["Arial"])
    };
    let weighted = |weight| Font {
        weight,
        ..font(12.0, &["Arial"])
    };
    let length = |points| {
        LineHeight::Space(Space {
            minimum: pt(points),
            optimum: pt(points),
            maximum: pt(points),
            precedence: SpacePrecedence::Force,
            conditionality: Conditionality::Retain,
        })
    };
    let normal = LineHeight::Normal;
    for (value, expected, line_height) in [
        ("12pt Arial", font(12.0, &["Arial"]), normal),
        ("bold 12pt Arial", weighted(700), normal),
        ("300 12pt Arial", weighted(300), normal),
        ("italic 12pt Arial", slanted(FontStyle::Italic), normal),
        ("oblique 12pt Arial", slanted(FontStyle::Oblique), normal),
        (
            "bold italic small-caps 12pt Arial",
            Font {
                weight: 700,
                style: FontStyle::Italic,
                variant: FontVariant::SmallCaps,
                ..font(12.0, &["Arial"])
            },
            normal,
        ),
        (
            "12pt Arial, 'Two Words', sans-serif",
            font(12.0, &["Arial", "Two Words", "sans-serif"]),
            normal,
        ),
        ("150% serif", font(15.0, &["serif"]), normal),
        ("2em serif", font(20.0, &["serif"]), normal),
        ("x-large serif", font(17.28, &["serif"]), normal),
        ("larger serif", font(12.0, &["serif"]), normal),
        ("16px serif", font(12.0, &["serif"]), normal),
        ("1in serif", font(72.0, &["serif"]), normal),
        ("2.54cm serif", font(72.0, &["serif"]), normal),
        ("25.4mm serif", font(72.0, &["serif"]), normal),
        (
            "12pt/1.5 serif",
            font(12.0, &["serif"]),
            LineHeight::Factor(1.5),
        ),
        ("12pt/14pt serif", font(12.0, &["serif"]), length(14.0)),
        ("12pt/150% serif", font(12.0, &["serif"]), length(18.0)),
    ] {
        // What the shorthand does not name is reset, not inherited.
        let outer = [
            ("font-size", "10pt"),
            ("font-weight", "800"),
            ("font-stretch", "condensed"),
            ("line-height", "3"),
        ];
        let style = nested(&outer, FoElement::Block, &[("font", value)]);
        assert_eq!(*style.font, expected, "{value}");
        assert_eq!(style.text.line_height, line_height, "{value}");
    }
    let outer = [("font", "italic bold 9pt/2 Courier")];
    let style = nested(&outer, FoElement::Block, &[("font", "inherit")]);
    let expected = Font {
        weight: 700,
        ..slanted(FontStyle::Italic)
    };
    let expected = Font {
        size: Length::from_pt(9.0),
        family: families(&["Courier"]),
        ..expected
    };
    assert_eq!(*style.font, expected);
    assert_eq!(style.text.line_height, LineHeight::Factor(2.0));
}

/// Section 7.9.4: `medium` is 12pt here, and each step is a factor of 1.2.
#[test]
fn font_sizes_by_name() {
    for (value, expected) in [
        ("xx-small", 6.944),
        ("x-small", 8.333),
        ("small", 10.0),
        ("medium", 12.0),
        ("large", 14.4),
        ("x-large", 17.28),
        ("xx-large", 20.736),
        // Of the parent, which has 30pt
        ("smaller", 25.0),
        ("larger", 36.0),
    ] {
        let outer = [("font-size", "30pt")];
        let style = nested(&outer, FoElement::Block, &[("font-size", value)]);
        let size = style.font.size.to_pt();
        assert!((size - expected).abs() < 0.002, "{value}: {size}");
    }
}

/// Section 7.9.9
#[test]
fn font_weights() {
    for (outer, value, expected) in [
        ("400", "normal", 400),
        ("400", "bold", 700),
        ("400", "100", 100),
        ("400", "900", 900),
        ("400", "bolder", 700),
        ("700", "bolder", 900),
        ("700", "lighter", 400),
        ("400", "lighter", 100),
    ] {
        let outer = [("font-weight", outer)];
        let style = nested(&outer, FoElement::Block, &[("font-weight", value)]);
        assert_eq!(style.font.weight, expected, "{value} in {outer:?}");
    }
}

/// Sections 7.31.17 to 7.31.19 and 7.31.23
#[test]
fn page_breaks_and_white_space() {
    for (value, expected) in [
        ("auto", Break::Auto),
        ("always", Break::Page),
        ("avoid", Break::Auto),
        ("left", Break::EvenPage),
        ("right", Break::OddPage),
    ] {
        let style = block(&[("page-break-before", value), ("page-break-after", value)]);
        assert_eq!(style.breaks.before, expected, "{value}");
        assert_eq!(style.breaks.after, expected, "{value}");
        // No break is a keep.
        let strength = if value == "avoid" {
            KeepStrength::Always
        } else {
            KeepStrength::Auto
        };
        assert_eq!(style.breaks.keep_with_next.within_page, strength, "{value}");
        assert_eq!(
            style.breaks.keep_with_previous.within_page, strength,
            "{value}"
        );
    }
    for (value, collapse, wrap, linefeed) in [
        ("normal", true, true, LinefeedTreatment::TreatAsSpace),
        ("pre", false, false, LinefeedTreatment::Preserve),
        ("nowrap", true, false, LinefeedTreatment::TreatAsSpace),
    ] {
        let text = Arc::clone(&block(&[("white-space", value)]).text);
        let found = (
            text.white_space_collapse,
            text.wrap,
            text.linefeed_treatment,
        );
        assert_eq!(found, (collapse, wrap, linefeed), "{value}");
    }
}

/// Section 7.31.16
#[test]
fn positions() {
    use AbsolutePosition as A;
    use RelativePosition as R;
    // Only a container can be placed absolutely, and only other objects
    // relatively (sections 6.5.2 and 6.5.3).
    let (block, container) = (FoElement::Block, FoElement::BlockContainer);
    for (element, value, absolute, relative) in [
        (block, "static", A::Auto, R::Static),
        (block, "relative", A::Auto, R::Relative),
        (container, "absolute", A::Absolute, R::Static),
        (container, "fixed", A::Fixed, R::Static),
    ] {
        let style = nested(&[], element, &[("position", value)]);
        let found = (style.position.absolute, style.position.relative);
        assert_eq!(found, (absolute, relative), "{value}");
    }
}

/// Section 7.31.9: one length is for both directions, of two the first is that
/// of the inline progression.
#[test]
fn spacing_between_borders() {
    for (value, inline, block) in [("1pt", 1.0, 1.0), ("1pt 2pt", 1.0, 2.0)] {
        let style = nested(&[], FoElement::Table, &[("border-spacing", value)]);
        let found = (
            style.stacking.border_separation_inline.to_pt(),
            style.stacking.border_separation_block.to_pt(),
        );
        assert_eq!(found, (inline, block), "{value}");
    }
}

/// The largest and smallest values, and those that are brought into the range
#[test]
fn values_at_their_limits() {
    for (value, expected) in [
        ("0", 0.0),
        ("0.25", 0.25),
        ("1", 1.0),
        ("40%", 0.4),
        ("1.5", 1.0),
        ("-0.5", 0.0),
    ] {
        let opacity = block(&[("opacity", value)]).background.opacity;
        assert_eq!(opacity, expected, "{value}");
    }
    let container = |name, value| nested(&[], FoElement::BlockContainer, &[(name, value)]);
    for (value, expected) in [("-3", Some(-3)), ("0", Some(0)), ("auto", None)] {
        assert_eq!(container("z-index", value).position.z_index, expected);
    }
    // Section 7.21.3: a negative angle is the same as one below 360 degrees.
    for (value, expected) in [("0", 0), ("270", 270), ("-90", 270), ("-180", 180)] {
        let style = container("reference-orientation", value);
        let orientation = style.dimensions.reference_orientation;
        assert_eq!(orientation, expected, "{value}");
    }
    let columns = style_of_region(&[("column-count", "10000")]);
    assert_eq!(columns.page.column_count, 10_000);
}

/// Section 5.3.2 derives a margin that is not specified from the indent. The
/// border and the padding of this region, which have to be zero (section 6.4.14),
/// must not make it negative.
#[test]
fn borders_and_padding_do_not_move_the_body_region() {
    let of_region = |attributes: &[(&str, &str)]| {
        let owned = |&(name, value): &(&str, &str)| (name.to_string(), value.to_string());
        let attributes: Vec<_> = attributes.iter().map(owned).collect();
        let mut resolver = StyleResolver::new();
        for element in [
            FoElement::Root,
            FoElement::LayoutMasterSet,
            FoElement::SimplePageMaster,
        ] {
            resolver.start(Some(element), &[], &mut ());
        }
        resolver.start(Some(FoElement::RegionBody), &attributes, &mut ())
    };
    let margins = |attributes: &[(&str, &str)]| {
        let margin = *of_region(attributes).margin;
        [margin.top, margin.right, margin.bottom, margin.left]
    };
    let lengths = |lengths: [f64; 4]| lengths.map(pt).map(AutoLength::Length);
    let thick = [("padding", "10pt"), ("border", "5pt solid red")];
    for writing_mode in ["lr-tb", "rl-tb", "tb-rl"] {
        let with = |more: &[(&'static str, &'static str)]| {
            let mode = [("writing-mode", writing_mode)];
            margins(&[&thick[..], &mode, more].concat())
        };
        assert_eq!(with(&[]), lengths([0.0; 4]), "{writing_mode}");
        let left = with(&[("margin-left", "7pt")]);
        assert_eq!(left, lengths([0.0, 0.0, 0.0, 7.0]), "{writing_mode}");
        let all = with(&[("margin", "1pt 2pt 3pt -4pt")]);
        assert_eq!(all, lengths([1.0, 2.0, 3.0, -4.0]), "{writing_mode}");
    }
    let indented = [("start-indent", "20pt"), ("padding-left", "10%")];
    assert_eq!(margins(&indented), lengths([0.0, 0.0, 0.0, 20.0]));
    // The padding itself is zero.
    let padding = of_region(&thick).border.padding;
    assert_eq!(padding.start.length, pt(0.0));
}
