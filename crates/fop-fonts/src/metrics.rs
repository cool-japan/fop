//! Sizes of a font

use fop_types::font_metrics::StandardFont;
use read_fonts::model::Font;
use read_fonts::types::F48Dot16;

/// A line drawn along the text
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decoration {
    /// The upper edge, positive above the baseline
    pub position: i32,
    /// Thickness of the line
    pub thickness: i32,
}

/// Sizes of a font in font units
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FontMetrics {
    /// Font units per em
    pub units_per_em: u16,
    /// Height of a line above the baseline
    pub ascent: i32,
    /// Depth of a line, negative below the baseline
    pub descent: i32,
    /// Additional distance between lines that the font suggests
    pub line_gap: i32,
    /// Height of the letter x
    pub x_height: i32,
    /// Height of capital letters
    pub cap_height: i32,
    /// Degrees counterclockwise from the vertical; negative for italic letters
    pub italic_angle: f32,
    /// Underline
    pub underline: Decoration,
    /// Line through the text
    pub strikeout: Decoration,
    /// Box around all glyphs: left, bottom, right, top
    pub bbox: [i32; 4],
    /// Whether all glyphs have the same width
    pub fixed_pitch: bool,
}

impl Default for FontMetrics {
    /// Usual values, for a font without any
    fn default() -> Self {
        Self::usual(1000)
    }
}

impl FontMetrics {
    fn usual(units_per_em: u16) -> Self {
        let part = |thousandths: i32| i32::from(units_per_em) * thousandths / 1000;
        Self {
            units_per_em,
            ascent: part(800),
            descent: part(-200),
            line_gap: 0,
            x_height: part(500),
            cap_height: part(700),
            italic_angle: 0.0,
            underline: Decoration {
                position: part(-75),
                thickness: part(50),
            },
            strikeout: Self::middle_line(part(500), part(50)),
            bbox: [0, part(-200), part(1000), part(800)],
            fixed_pitch: false,
        }
    }

    /// A line whose centre is at half the height of the x
    fn middle_line(x_height: i32, thickness: i32) -> Decoration {
        Decoration {
            position: (x_height + thickness) / 2,
            thickness,
        }
    }

    /// The numbers of Adobe's AFM files, in thousandths
    pub(crate) fn of_standard(font: StandardFont) -> Self {
        let (centre, thickness) = font.underline();
        let (centre, thickness) = (i32::from(centre), i32::from(thickness));
        let x_height = i32::from(font.x_height());
        Self {
            ascent: font.ascender().into(),
            descent: font.descender().into(),
            x_height,
            cap_height: font.cap_height().into(),
            italic_angle: font.italic_angle(),
            underline: Decoration {
                position: centre + thickness / 2,
                thickness,
            },
            strikeout: Self::middle_line(x_height, thickness),
            bbox: font.bbox().map(i32::from),
            fixed_pitch: font.is_fixed_pitch(),
            ..Self::usual(1000)
        }
    }

    /// The numbers in the tables of a font.
    ///
    /// Ascent and descent are the typographic ones of `OS/2` if the font says so
    /// (`USE_TYPO_METRICS`), else those of `hhea`, which browsers use too. If
    /// both are 0 there, the typographic ones count, then those for Windows.
    ///
    /// Apache FOP (`OpenFont.determineAscDesc`) prefers the typographic ones, or
    /// else `hhea`, whichever is not higher than one em. For Noto Sans CJK that
    /// gives 880 and -120 in place of 1160 and -288. Its choice keeps boxes
    /// around the text small, but the ink of accents and of many scripts is
    /// outside of them.
    pub(crate) fn of_font(font: &Font) -> Self {
        let metrics = font.metrics();
        let style = font.style_metrics();
        let usual = Self::usual(metrics.units_per_em);
        let number = |value: F48Dot16| value.to_i32();
        let line = metrics.h_line();
        // Fonts before version 2 of OS/2 do not tell these heights.
        let height = |given: Option<F48Dot16>, letter: char, usual: i32| {
            given
                .map(number)
                .filter(|&height| height > 0)
                .or_else(|| {
                    let glyph = font.charmap().map_unicode(letter)?;
                    let top = font.glyph_metrics().extents(glyph)?.y_bearing as i32;
                    Some(top).filter(|&top| top > 0)
                })
                .unwrap_or(usual)
        };
        let x_height = height(metrics.x_height, 'x', usual.x_height);
        let decoration = |given: Option<read_fonts::model::metrics::Decoration>| {
            given
                .map(|given| Decoration {
                    position: number(given.position),
                    thickness: number(given.thickness),
                })
                .filter(|given| given.thickness > 0)
        };
        let bounds = metrics.bounds;
        Self {
            units_per_em: metrics.units_per_em,
            ascent: line.map_or(usual.ascent, |line| number(line.ascender)),
            descent: line.map_or(usual.descent, |line| number(line.descender)),
            line_gap: line.map_or(0, |line| number(line.line_gap)),
            x_height,
            cap_height: height(metrics.cap_height, 'H', usual.cap_height),
            italic_angle: style.italic_angle.map_or(0.0, |angle| angle.to_f32()),
            underline: decoration(style.underline).unwrap_or(usual.underline),
            strikeout: decoration(style.strike_through)
                .unwrap_or_else(|| Self::middle_line(x_height, usual.strikeout.thickness)),
            bbox: [bounds.x_min, bounds.y_min, bounds.x_max, bounds.y_max].map(number),
            fixed_pitch: style.is_fixed_pitch.unwrap_or(false),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `Helvetica-Oblique.afm`: Ascender 718, Descender -207, CapHeight 718,
    /// XHeight 523, ItalicAngle -12, FontBBox -170 -225 1116 931,
    /// UnderlinePosition -100 (its centre), UnderlineThickness 50
    #[test]
    fn standard_fonts_have_the_numbers_of_adobe() {
        let metrics = FontMetrics::of_standard(StandardFont::HelveticaOblique);
        let expected = FontMetrics {
            units_per_em: 1000,
            ascent: 718,
            descent: -207,
            line_gap: 0,
            x_height: 523,
            cap_height: 718,
            italic_angle: -12.0,
            underline: Decoration {
                position: -75,
                thickness: 50,
            },
            strikeout: Decoration {
                position: 286,
                thickness: 50,
            },
            bbox: [-170, -225, 1116, 931],
            fixed_pitch: false,
        };
        assert_eq!(metrics, expected);
        assert!(FontMetrics::of_standard(StandardFont::CourierBold).fixed_pitch);
    }
}
