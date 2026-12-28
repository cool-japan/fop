//! Computed styles as text styles of the fonts, and the names of the layout's events

use super::element::Elastic;
use super::frame::{Edge, SpaceSpec};
use fop_context::EventId;
use fop_core::style::{
    Conditionality, FontFamily, FontSelectionStrategy, FontStretch, FontStyle, FontVariant,
    GenericFamily, LengthConditional, Space, SpacePrecedence, Spacing, TreatAsWordSpace,
    WritingMode,
};
use fop_core::ComputedStyle;
use fop_fonts::{
    BaseDirection, FamilyName, FontFeature, FontRequest, FontSession, LanguageTag,
    SelectionStrategy, Slant, Stretch, TextStyle,
};
use fop_types::Length;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Content is larger than the area that it is in.
pub const CONTENT_OVERFLOW: EventId = EventId::new("layout.content-overflow");
/// A word is wider than its line and is broken where the rules allow no line end.
pub const WORD_BROKEN: EventId = EventId::new("layout.word-broken");
/// A page, column or line ends where a keep condition forbids it.
pub const KEEP_BROKEN: EventId = EventId::new("layout.keep-broken");
/// A table header or footer leaves no room for rows and is not repeated.
pub const HEADER_NOT_REPEATED: EventId = EventId::new("layout.header-not-repeated");
/// A block that is not a child of the flow asks for `span="all"`.
pub const SPAN_IGNORED: EventId = EventId::new("layout.span-ignored");
/// A citation refers to an id that no object has.
pub const UNRESOLVED_REFERENCE: EventId = EventId::new("layout.unresolved-reference");

/// The size of synthetic small capitals, in percent of the font size
const SMALL_CAPS: i64 = 80;

/// The text styles of one [`ComputedStyle`]
#[derive(Clone, Debug)]
pub struct FontStyles {
    /// For all letters, or for all but the small ones
    pub normal: Arc<TextStyle>,
    /// For small letters, which are to be set as capitals, if the font has no
    /// small capitals of its own
    pub small: Option<Arc<TextStyle>>,
}

/// Makes the text styles of a block, equal ones only once
///
/// A pointer to the same style lets the fonts find their choice again without
/// comparing it.
#[derive(Debug, Default)]
pub struct TextStyles {
    /// By the address of the computed style, which is kept with the result
    known: HashMap<usize, (Arc<ComputedStyle>, FontStyles)>,
    shared: HashSet<Arc<TextStyle>>,
}

impl TextStyles {
    /// The text styles for a computed style
    pub fn get(&mut self, fonts: &FontSession, style: &Arc<ComputedStyle>) -> FontStyles {
        let key = Arc::as_ptr(style) as usize;
        if let Some((_, known)) = self.known.get(&key) {
            return known.clone();
        }
        let mut text = text_style(style);
        let mut small = None;
        if style.font.variant == FontVariant::SmallCaps {
            if fonts.has_feature(&text.font, *b"smcp") {
                text.features.push(FontFeature {
                    tag: *b"smcp",
                    value: 1,
                });
            } else {
                let size = text.size.to_mpt() * SMALL_CAPS / 100;
                small = Some(self.share(TextStyle {
                    size: Length::from_mpt(size),
                    ..text.clone()
                }));
            }
        }
        let styles = FontStyles {
            normal: self.share(text),
            small,
        };
        self.known.insert(key, (Arc::clone(style), styles.clone()));
        styles
    }

    /// The style of an `fo:character` that is or is not to be a word space,
    /// whatever its code is
    pub fn word_space(
        &mut self,
        style: &Arc<TextStyle>,
        treat: TreatAsWordSpace,
    ) -> Arc<TextStyle> {
        let mut changed = TextStyle::clone(style);
        match treat {
            TreatAsWordSpace::Auto => return Arc::clone(style),
            // The fonts add one of the two to each character; which one depends on
            // its code. So both get the value that belongs here.
            TreatAsWordSpace::True => changed.letter_spacing = changed.word_spacing,
            TreatAsWordSpace::False => changed.word_spacing = changed.letter_spacing,
        }
        self.share(changed)
    }

    fn share(&mut self, style: TextStyle) -> Arc<TextStyle> {
        if let Some(shared) = self.shared.get(&style) {
            return Arc::clone(shared);
        }
        let style = Arc::new(style);
        self.shared.insert(Arc::clone(&style));
        style
    }
}

/// The font that a style asks for
#[must_use]
pub fn font_request(style: &ComputedStyle) -> FontRequest {
    let font = &style.font;
    let family = |family: &FontFamily| match family {
        FontFamily::Name(name) => FamilyName::Named(Arc::clone(name)),
        FontFamily::Generic(generic) => FamilyName::Generic(generic_family(*generic)),
    };
    FontRequest {
        families: font.family.iter().map(family).collect(),
        weight: font.weight,
        slant: match font.style {
            FontStyle::Normal => Slant::Normal,
            FontStyle::Italic => Slant::Italic,
            FontStyle::Oblique => Slant::Oblique,
            FontStyle::Backslant => Slant::Backslant,
        },
        stretch: stretch(font.stretch),
        language: language(style),
        strategy: match font.selection_strategy {
            FontSelectionStrategy::Auto => SelectionStrategy::Auto,
            FontSelectionStrategy::CharacterByCharacter => SelectionStrategy::CharacterByCharacter,
        },
    }
}

const fn generic_family(family: GenericFamily) -> fop_fonts::GenericFamily {
    match family {
        GenericFamily::Serif => fop_fonts::GenericFamily::Serif,
        GenericFamily::SansSerif => fop_fonts::GenericFamily::SansSerif,
        GenericFamily::Cursive => fop_fonts::GenericFamily::Cursive,
        GenericFamily::Fantasy => fop_fonts::GenericFamily::Fantasy,
        GenericFamily::Monospace => fop_fonts::GenericFamily::Monospace,
    }
}

const fn stretch(stretch: FontStretch) -> Stretch {
    match stretch {
        FontStretch::UltraCondensed => Stretch::UltraCondensed,
        FontStretch::ExtraCondensed => Stretch::ExtraCondensed,
        FontStretch::Condensed => Stretch::Condensed,
        FontStretch::SemiCondensed => Stretch::SemiCondensed,
        FontStretch::Normal => Stretch::Normal,
        FontStretch::SemiExpanded => Stretch::SemiExpanded,
        FontStretch::Expanded => Stretch::Expanded,
        FontStretch::ExtraExpanded => Stretch::ExtraExpanded,
        FontStretch::UltraExpanded => Stretch::UltraExpanded,
    }
}

/// The language of a text, if the document gives one
#[must_use]
pub fn language(style: &ComputedStyle) -> Option<LanguageTag> {
    let language = &style.language;
    LanguageTag::new(
        language.language.as_deref()?,
        language.script.as_deref(),
        language.country.as_deref(),
    )
}

/// The text style without small capitals
#[must_use]
pub fn text_style(style: &ComputedStyle) -> TextStyle {
    let spacing = |spacing: Spacing| match spacing {
        Spacing::Normal => Length::ZERO,
        // Neither property has percentages.
        Spacing::Space(space) => space.optimum.length,
    };
    TextStyle {
        letter_spacing: spacing(style.text.letter_spacing),
        word_spacing: spacing(style.text.word_spacing),
        ..TextStyle::new(font_request(style), style.font.size)
    }
}

/// The direction of a paragraph: that of `writing-mode`, unless `direction` is
/// `rtl`
///
/// A computed style does not tell a `direction="ltr"` that is written in the
/// document from the initial value, so it cannot turn a `writing-mode` around.
#[must_use]
pub fn base_direction(style: &ComputedStyle) -> BaseDirection {
    let is_rtl = style.language.direction == fop_core::style::Direction::Rtl;
    if is_from_right(style) || is_rtl {
        BaseDirection::RightToLeft
    } else {
        BaseDirection::LeftToRight
    }
}

/// Whether the start-edge of the writing-mode is on the right
fn is_from_right(style: &ComputedStyle) -> bool {
    matches!(
        style.language.writing_mode,
        WritingMode::RlTb | WritingMode::RlBt
    )
}

/// Whether `direction` alone puts the start-edge of an inline object on the right. Left and
/// right in its style are those of the writing-mode, so they have changed places then.
#[must_use]
pub fn is_turned(style: &ComputedStyle) -> bool {
    base_direction(style) == BaseDirection::RightToLeft && !is_from_right(style)
}

/// `space-start` and `space-end`, with percentages of the width `base`
#[must_use]
pub fn inline_spaces(style: &ComputedStyle, base: Length) -> [SpaceSpec; 2] {
    let margin = &style.margin;
    [margin.space_start, margin.space_end].map(|space| space_spec(&space, base))
}

/// A space as the joints take it, with percentages of `base`
#[must_use]
pub fn space_spec(space: &Space, base: Length) -> SpaceSpec {
    SpaceSpec {
        len: Elastic {
            min: space.minimum.resolve(base).to_mpt(),
            opt: space.optimum.resolve(base).to_mpt(),
            max: space.maximum.resolve(base).to_mpt(),
        },
        precedence: match space.precedence {
            SpacePrecedence::Force => None,
            SpacePrecedence::Value(value) => Some(value),
        },
        retain: space.conditionality == Conditionality::Retain,
    }
}

/// Border and padding at the start and the end edge, with percentages of the
/// width `base`
#[must_use]
pub fn inline_edges(style: &ComputedStyle, base: Length) -> [Edge; 2] {
    let (sides, padding) = (&style.border.sides, &style.border.padding);
    let length = |given: LengthConditional| {
        let retain = given.conditionality == Conditionality::Retain;
        (given.length.resolve(base).to_mpt(), retain)
    };
    [(sides.start, padding.start), (sides.end, padding.end)].map(|(side, padding)| {
        let (border, retain_border) = length(side.width);
        let (padding, retain_padding) = length(padding);
        Edge {
            border,
            padding,
            retain_border,
            retain_padding,
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flow::tree::test_support::{flow, node};
    use fop_fonts::{FontPolicy, FontSet, StandardFonts};

    fn session() -> FontSession {
        let policy = FontPolicy {
            need_embedding: true,
            standard_fonts: StandardFonts::ByName,
        };
        FontSession::new(FontSet::standard_only(), policy)
    }

    /// The computed style of an inline with these attributes
    fn style(attributes: &str) -> Arc<ComputedStyle> {
        let tree = flow(&format!(
            r#"<fo:block><fo:inline id="b" {attributes}>x</fo:inline></fo:block>"#
        ));
        let block = tree.get(node(&tree, "b")).expect("test: a block");
        Arc::clone(&block.style)
    }

    #[test]
    fn every_font_property_reaches_the_request() {
        let style = style(
            r#"font-family="'Noto Serif', serif" font-size="9pt" font-weight="bold" font-style="italic" font-stretch="condensed" font-selection-strategy="character-by-character" xml:lang="zh-Hant-TW" letter-spacing="1pt" word-spacing="2pt""#,
        );
        let expected = TextStyle {
            font: FontRequest {
                families: Arc::new([
                    FamilyName::Named("Noto Serif".into()),
                    FamilyName::Generic(fop_fonts::GenericFamily::Serif),
                ]),
                weight: 700,
                slant: Slant::Italic,
                stretch: Stretch::Condensed,
                language: LanguageTag::parse("zh-Hant-TW"),
                strategy: SelectionStrategy::CharacterByCharacter,
            },
            size: Length::from_pt(9.0),
            letter_spacing: Length::from_pt(1.0),
            word_spacing: Length::from_pt(2.0),
            features: Vec::new(),
        };
        assert_eq!(text_style(&style), expected);
    }

    #[test]
    fn keywords_have_the_same_names_in_both_crates() {
        for (value, expected) in [
            ("normal", Slant::Normal),
            ("italic", Slant::Italic),
            ("oblique", Slant::Oblique),
            ("backslant", Slant::Backslant),
        ] {
            let request = font_request(&style(&format!("font-style='{value}'")));
            assert_eq!(request.slant, expected);
        }
        let names = [
            "ultra-condensed",
            "extra-condensed",
            "condensed",
            "semi-condensed",
            "normal",
            "semi-expanded",
            "expanded",
            "extra-expanded",
            "ultra-expanded",
        ];
        for (name, class) in names.iter().zip(1..) {
            let request = font_request(&style(&format!("font-stretch='{name}'")));
            assert_eq!(request.stretch.width_class(), class);
        }
        for name in ["serif", "sans-serif", "cursive", "fantasy", "monospace"] {
            let request = font_request(&style(&format!("font-family='{name}'")));
            assert_eq!(request.families, FamilyName::parse_list(name));
        }
    }

    #[test]
    fn equal_styles_are_shared() {
        let session = session();
        let mut styles = TextStyles::default();
        let red = styles.get(&session, &style("color='red' font-size='9pt'"));
        let blue = styles.get(&session, &style("color='blue' font-size='9pt'"));
        let large = styles.get(&session, &style("font-size='10pt'"));
        assert!(Arc::ptr_eq(&red.normal, &blue.normal));
        assert!(!Arc::ptr_eq(&red.normal, &large.normal));
        assert!(red.small.is_none());
    }

    /// The standard fonts have no small capitals.
    #[test]
    fn small_capitals_are_imitated() {
        let session = session();
        let mut styles = TextStyles::default();
        let styles = styles.get(
            &session,
            &style("font-size='10pt' font-variant='small-caps'"),
        );
        assert_eq!(styles.normal.size, Length::from_pt(10.0));
        assert_eq!(styles.normal.features, []);
        assert_eq!(styles.small.map(|s| s.size), Some(Length::from_pt(8.0)));
    }

    #[test]
    fn directions() {
        for (attributes, expected) in [
            ("", BaseDirection::LeftToRight),
            ("direction='rtl'", BaseDirection::RightToLeft),
        ] {
            assert_eq!(base_direction(&style(attributes)), expected);
        }
        let tree = flow(
            r#"<fo:block-container writing-mode="rl-tb"><fo:block id="b">x</fo:block></fo:block-container>"#,
        );
        let block = tree.get(node(&tree, "b")).expect("test: a block");
        assert_eq!(base_direction(&block.style), BaseDirection::RightToLeft);
    }

    #[test]
    fn edges_and_spaces_of_an_inline() {
        let style = style(
            r#"border-start-style="solid" border-start-width="1pt" border-start-width.conditionality="retain" padding-end="10%" space-start.optimum="3pt" space-start.maximum="4pt" space-start.precedence="force" space-end="2pt" space-end.conditionality="retain""#,
        );
        let base = Length::from_pt(200.0);
        let [start, end] = inline_edges(&style, base);
        assert_eq!((start.border, start.padding), (1_000, 0));
        assert!(start.retain_border && !start.retain_padding);
        assert_eq!((end.border, end.padding), (0, 20_000));
        let [start, end] = inline_spaces(&style, base);
        let len = Elastic {
            min: 0,
            opt: 3_000,
            max: 4_000,
        };
        assert_eq!(
            (start.len, start.precedence, start.retain),
            (len, None, false)
        );
        assert_eq!(end.len, Elastic::rigid(2_000));
        assert_eq!((end.precedence, end.retain), (Some(0), true));
    }
}
