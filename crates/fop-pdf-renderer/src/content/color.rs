//! Colour spaces of the content stream operators (ISO 32000-1 §8.6)

use super::Token;
use crate::diagnostics::{printable, Diagnostics};
use crate::graphics::Color;
use crate::parser::{Objects, PdfDictionary, PdfObject};

/// How colour operands are converted to RGB
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ColorSpace {
    #[default]
    Gray,
    Rgb,
    Cmyk,
    /// Separation: one tint, approximated as an amount of black ink
    Tint,
    /// Pattern: the operand names a pattern
    Pattern,
    /// Colours are not converted; black is used
    Unsupported,
}

impl ColorSpace {
    /// Select a colour space by name (`cs`, `CS`), reporting approximations
    pub(crate) fn from_name(
        objects: &Objects,
        resources: &PdfDictionary,
        name: &str,
        diagnostics: &Diagnostics,
    ) -> Self {
        if let Some(space) = Self::device(name) {
            return space;
        }
        let definition = objects
            .dict(resources, "ColorSpace")
            .and_then(|spaces| objects.get(spaces, name));
        if definition.is_none() {
            diagnostics.malformed(format!(
                "colour space {} is not in the resources",
                printable(name)
            ));
            return Self::Unsupported;
        }
        Self::from_definition(objects, definition, diagnostics)
    }

    fn device(name: &str) -> Option<Self> {
        match name {
            "DeviceGray" => Some(Self::Gray),
            "DeviceRGB" => Some(Self::Rgb),
            "DeviceCMYK" => Some(Self::Cmyk),
            "Pattern" => Some(Self::Pattern),
            _ => None,
        }
    }

    /// The colour space that an object describes, reporting approximations
    pub(crate) fn from_definition(
        objects: &Objects,
        definition: Option<&PdfObject>,
        diagnostics: &Diagnostics,
    ) -> Self {
        let (family, parameters) = match definition {
            Some(PdfObject::Name(family)) => (family.as_str(), None),
            Some(PdfObject::Array(items)) => (
                items
                    .first()
                    .and_then(|family| objects.resolve(family)?.as_name())
                    .unwrap_or("?"),
                items.get(1).and_then(|item| objects.resolve(item)),
            ),
            _ => ("?", None),
        };
        if let Some(space) = Self::device(family) {
            return space;
        }
        let components = parameters
            .and_then(PdfObject::as_dict)
            .and_then(|stream| objects.integer(stream, "N"));
        let space = match (family, components) {
            ("CalGray", _) | ("ICCBased", Some(1)) => Self::Gray,
            ("CalRGB", _) | ("ICCBased", Some(3)) => Self::Rgb,
            ("ICCBased", Some(4)) => Self::Cmyk,
            ("Separation", _) => Self::Tint,
            _ => Self::Unsupported,
        };
        let family = printable(family);
        diagnostics.unsupported(match space {
            Self::Unsupported => format!("colour space {family}; black is used"),
            Self::Tint => format!("colour space {family}; tints are shown in gray"),
            _ => format!("colour space {family}; the device colour space is used"),
        });
        space
    }

    /// Number of components of a colour
    pub(crate) fn components(self) -> Option<usize> {
        match self {
            Self::Gray | Self::Tint => Some(1),
            Self::Rgb => Some(3),
            Self::Cmyk => Some(4),
            Self::Pattern | Self::Unsupported => None,
        }
    }

    /// Convert operands; `None` if their number or type does not fit
    pub(crate) fn color(self, operands: &[Token]) -> Option<Color> {
        let values: Vec<f32> = operands
            .iter()
            .map(|operand| match operand {
                // Values outside of 0..1 are clamped (§8.6.4).
                Token::Number(value) => Some(value.clamp(0.0, 1.0) as f32),
                _ => None,
            })
            .collect::<Option<_>>()?;
        self.convert(&values)
    }

    /// Convert components from 0 to 1; `None` if their number does not fit
    pub(crate) fn convert(self, values: &[f32]) -> Option<Color> {
        match (self, values) {
            (Self::Gray, [.., gray]) => Some(Color::gray(*gray)),
            (Self::Rgb, [.., r, g, b]) => Some(Color::rgb(*r, *g, *b)),
            (Self::Cmyk, [.., c, m, y, k]) => Some(Color::cmyk(*c, *m, *y, *k)),
            (Self::Tint, [.., tint]) => Some(Color::gray(1.0 - *tint)),
            _ => None,
        }
    }
}
