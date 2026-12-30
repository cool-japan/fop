//! The font that a text asks for

use fop_types::font_metrics::font_families;
use std::borrow::Cow;
use std::fmt;
use std::sync::Arc;

/// Characters of a list of families that a message shows
const MAX_SHOWN: usize = 200;

/// The generic families of XSL-FO 1.1, 7.9.2
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum GenericFamily {
    /// Letters with serifs, such as Times
    Serif,
    /// Letters without serifs, such as Helvetica
    SansSerif,
    /// Letters that look written by hand
    Cursive,
    /// Decorative letters
    Fantasy,
    /// All letters have the same width, as in Courier
    Monospace,
}

impl GenericFamily {
    /// The family for a keyword of `font-family`, without regard to case.
    #[must_use = "the result should be used"]
    pub fn from_keyword(keyword: &str) -> Option<Self> {
        [
            Self::Serif,
            Self::SansSerif,
            Self::Cursive,
            Self::Fantasy,
            Self::Monospace,
        ]
        .into_iter()
        .find(|family| family.keyword().eq_ignore_ascii_case(keyword))
    }

    /// The keyword in `font-family`
    #[must_use = "the result should be used"]
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Serif => "serif",
            Self::SansSerif => "sans-serif",
            Self::Cursive => "cursive",
            Self::Fantasy => "fantasy",
            Self::Monospace => "monospace",
        }
    }
}

/// One entry of `font-family`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum FamilyName {
    /// The name of a family, or the full name of one face
    Named(Arc<str>),
    /// A generic family
    Generic(GenericFamily),
}

impl FamilyName {
    /// The entries of a `font-family` value. A keyword in quotes is a name.
    ///
    /// ```
    /// use fop_fonts::{FamilyName, GenericFamily};
    /// let families = FamilyName::parse_list("'Noto Serif', \"serif\", serif");
    /// assert_eq!(families[..], [
    ///     FamilyName::Named("Noto Serif".into()),
    ///     FamilyName::Named("serif".into()),
    ///     FamilyName::Generic(GenericFamily::Serif),
    /// ]);
    /// ```
    #[must_use = "the result should be used"]
    pub fn parse_list(value: &str) -> Arc<[Self]> {
        font_families(value)
            .map(|name| {
                // `name` is a part of `value`
                let start = name.as_ptr() as usize - value.as_ptr() as usize;
                let quoted = value[..start].trim_end().ends_with(['"', '\'']);
                match GenericFamily::from_keyword(name) {
                    Some(family) if !quoted => Self::Generic(family),
                    _ => Self::Named(name.into()),
                }
            })
            .collect()
    }
}

impl fmt::Display for FamilyName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Named(name) => name,
            Self::Generic(family) => family.keyword(),
        })
    }
}

/// Inclination of the letters: `font-style`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Slant {
    /// Upright
    #[default]
    Normal,
    /// The upright letters, inclined
    Oblique,
    /// Inclined letters with forms of their own
    Italic,
    /// Inclined to the left. Font files cannot say that they are.
    Backslant,
}

impl Slant {
    /// Whether the letters lean to the right
    #[must_use = "the result should be used"]
    pub fn is_slanted(self) -> bool {
        matches!(self, Self::Oblique | Self::Italic)
    }
}

/// Width of the letters: `font-stretch`, in the order of `usWidthClass`
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Stretch {
    /// Width class 1
    UltraCondensed,
    /// Width class 2
    ExtraCondensed,
    /// Width class 3
    Condensed,
    /// Width class 4
    SemiCondensed,
    /// Width class 5
    #[default]
    Normal,
    /// Width class 6
    SemiExpanded,
    /// Width class 7
    Expanded,
    /// Width class 8
    ExtraExpanded,
    /// Width class 9
    UltraExpanded,
}

impl Stretch {
    /// The value for `usWidthClass` of a font. Values above 9 count as 9, and 0,
    /// which is not defined, as normal.
    #[must_use = "the result should be used"]
    pub fn from_width_class(class: u16) -> Self {
        match class {
            1 => Self::UltraCondensed,
            2 => Self::ExtraCondensed,
            3 => Self::Condensed,
            4 => Self::SemiCondensed,
            0 | 5 => Self::Normal,
            6 => Self::SemiExpanded,
            7 => Self::Expanded,
            8 => Self::ExtraExpanded,
            _ => Self::UltraExpanded,
        }
    }

    /// The value of `usWidthClass`, from 1 to 9
    #[must_use = "the result should be used"]
    pub fn width_class(self) -> u16 {
        self as u16 + 1
    }
}

/// The language of a text: the properties `language`, `script` and `country`
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct LanguageTag {
    language: Box<str>,
    script: Option<Box<str>>,
    country: Option<Box<str>>,
}

impl LanguageTag {
    /// The tag for the values of the three properties, or `None` when there is no
    /// language. `none` and an empty value count as not given.
    #[must_use = "the result should be used"]
    pub fn new(language: &str, script: Option<&str>, country: Option<&str>) -> Option<Self> {
        fn given(value: &str) -> Option<&str> {
            let value = value.trim();
            let absent = ["", "none", "auto", "und"];
            (!absent.iter().any(|word| value.eq_ignore_ascii_case(word))).then_some(value)
        }
        let title_case = |value: &str| {
            let mut value = value.to_ascii_lowercase();
            if let Some(first) = value.get_mut(..1) {
                first.make_ascii_uppercase();
            }
            value.into_boxed_str()
        };
        Some(Self {
            language: given(language)?.to_ascii_lowercase().into(),
            script: script.and_then(given).map(title_case),
            country: country
                .and_then(given)
                .map(|value| value.to_ascii_uppercase().into()),
        })
    }

    /// The tag for a value of `xml:lang`, such as `zh-Hant-TW`. Extensions and
    /// variants are left out.
    #[must_use = "the result should be used"]
    pub fn parse(tag: &str) -> Option<Self> {
        let mut parts = tag.split(['-', '_']);
        let language = parts.next()?;
        let (mut script, mut country) = (None, None);
        for part in parts {
            let letters = part.bytes().all(|b| b.is_ascii_alphabetic());
            match part.len() {
                1 => break,
                4 if letters && script.is_none() && country.is_none() => script = Some(part),
                2 if letters && country.is_none() => country = Some(part),
                3 if country.is_none() && part.bytes().all(|b| b.is_ascii_digit()) => {
                    country = Some(part);
                }
                _ => {}
            }
        }
        Self::new(language, script, country)
    }

    /// The code of the language in lower case
    #[must_use = "the result should be used"]
    pub fn language(&self) -> &str {
        &self.language
    }

    /// The code of the script, such as `Hant`
    #[must_use = "the result should be used"]
    pub fn script(&self) -> Option<&str> {
        self.script.as_deref()
    }

    /// The code of the country in upper case
    #[must_use = "the result should be used"]
    pub fn country(&self) -> Option<&str> {
        self.country.as_deref()
    }
}

impl fmt::Display for LanguageTag {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.language)?;
        for part in [&self.script, &self.country].into_iter().flatten() {
            write!(f, "-{part}")?;
        }
        Ok(())
    }
}

/// The property `font-selection-strategy`
///
/// Both values select in the same way. XSL-FO 1.1, 7.9.3 leaves `auto` to the
/// processor, and selection by character already keeps combined characters and
/// the punctuation of a sentence in one font.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SelectionStrategy {
    /// The processor decides
    #[default]
    Auto,
    /// The first family that has the character
    CharacterByCharacter,
}

/// The font properties of a text
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontRequest {
    /// The families in the order of preference
    pub families: Arc<[FamilyName]>,
    /// From 1 to 1000; 400 is normal and 700 bold
    pub weight: u16,
    /// `font-style`
    pub slant: Slant,
    /// `font-stretch`
    pub stretch: Stretch,
    /// The language, where the document gives one
    pub language: Option<LanguageTag>,
    /// `font-selection-strategy`
    pub strategy: SelectionStrategy,
}

impl FontRequest {
    /// A request for a `font-family` value in normal weight, slant and stretch
    #[must_use = "the result should be used"]
    pub fn new(families: &str) -> Self {
        Self {
            families: FamilyName::parse_list(families),
            weight: 400,
            slant: Slant::Normal,
            stretch: Stretch::Normal,
            language: None,
            strategy: SelectionStrategy::Auto,
        }
    }

    /// The families as text
    pub(crate) fn family_list(&self) -> String {
        let names: Vec<String> = self.families.iter().map(ToString::to_string).collect();
        names.join(", ")
    }
}

/// The beginning of a text from the document, for a message. The receiver of
/// events and the context keep them, so they must not be of any length.
pub(crate) fn excerpt(text: &str) -> Cow<'_, str> {
    match text.char_indices().nth(MAX_SHOWN) {
        Some((end, _)) => format!("{}...", &text[..end]).into(),
        None => text.into(),
    }
}

/// The name under which a configuration file adds one face
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct FontTriplet {
    /// Name of the family
    pub family: String,
    /// From 1 to 1000; 400 is normal and 700 bold
    pub weight: u16,
    /// Inclination of the letters
    pub slant: Slant,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_tags() {
        let show = |tag| LanguageTag::parse(tag).map(|tag| tag.to_string());
        for (tag, expected) in [
            ("ja", Some("ja")),
            ("JA-jp", Some("ja-JP")),
            ("zh-hant-tw", Some("zh-Hant-TW")),
            ("zh_TW", Some("zh-TW")),
            ("es-419", Some("es-419")),
            ("de-CH-1996", Some("de-CH")),
            ("en-x-hant", Some("en")),
            ("none", None),
            ("", None),
        ] {
            assert_eq!(show(tag).as_deref(), expected, "{tag}");
        }
        let tag = LanguageTag::new("zh", Some("auto"), Some("HK"));
        assert_eq!(tag.map(|t| t.to_string()).as_deref(), Some("zh-HK"));
    }

    #[test]
    fn width_classes_are_those_of_opentype() {
        for class in 1..=9 {
            assert_eq!(Stretch::from_width_class(class).width_class(), class);
        }
        assert_eq!(Stretch::from_width_class(0), Stretch::Normal);
        assert_eq!(Stretch::from_width_class(500), Stretch::UltraExpanded);
    }
}
