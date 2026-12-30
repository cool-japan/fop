//! What the backends have in common: walking over the areas of a page and working out what
//! has to be painted where.
//!
//! All positions are in points from the top left corner of the page. A backend implements
//! [`Painter`] and never looks at the areas itself, which [`PageWalker`] does, so that the
//! formats cannot drift apart.

mod background;
mod glyphs;
mod held;
mod outline;
mod page;
mod shape;
mod text;
mod vector;

pub(crate) use background::Tiles;
#[cfg(feature = "raster")]
pub(crate) use glyphs::MAX_REPORTED;
pub(crate) use glyphs::{items, items_in, readable, win_ansi_char, FontProblems, Item, LineOrder};
pub(crate) use held::{late_places, waits_for_none, without_content, CompletePage, HeldPages};
pub(crate) use outline::{outline_of, Drawing};
pub(crate) use page::{
    apply, bounds, concat, intersection, inverse, is_visible, late_in_late, upwards, LateContent,
    Matrix, PageWalker, Surroundings, IDENTITY,
};
pub(crate) use shape::{end_of_dots, Dash, Segment, Shape};
#[cfg(feature = "raster")]
pub(crate) use text::TextSource;
pub(crate) use text::{compatible_families, decoration_bars, other_fonts, Decoration, TextRun};

pub(crate) use vector::{
    is_vector, Abilities, Brush, Course, Gradient, Group, Line, Placed, Spread, TileUse, Vectors,
};

use crate::engine::{Conversion, Engine};
use fop_context::{CollectSink, Context, Event, EventId, Severity};
use fop_core::FoTree;
use fop_fonts::{
    FontError, FontKey, FontPolicy, FontRequest, FontSet, GlyphId, LoadedFace, ShapedLine,
    StandardFonts, TextStyle,
};
use fop_layout::area::{PageNode, PageNodeKind};
use fop_resources::ImageId;
use fop_types::font_metrics::StandardFont;
use fop_types::{FopError, Length, Result};
use std::sync::Arc;

/// `fox:alt-text` of the image that an area shows, or what an SVG picture in the document says
/// about itself
pub(crate) fn alternative_text<'t>(fo: &'t FoTree, node: &PageNode) -> Option<&'t str> {
    if !matches!(node.kind, PageNodeKind::Image(_)) {
        return None;
    }
    let access = fo.get(node.node?)?.accessibility.as_deref()?;
    access.alternative_text.as_deref()
}

/// The error if a standard font has to be drawn and no font can stand in for it
pub(crate) fn font_missing(font: StandardFont) -> FopError {
    let name = font.name();
    let similar = match name {
        _ if name.starts_with("Helvetica") => "Liberation Sans",
        _ if name.starts_with("Times") => "Liberation Serif",
        _ if name.starts_with("Courier") => "Liberation Mono",
        "Symbol" => "Standard Symbols PS",
        _ => "D050000L",
    };
    FopError::FontMissing {
        font: name,
        similar,
    }
}

/// A font that is not one of the standard ones and has this character
pub(crate) fn face_with(set: &Arc<FontSet>, c: char) -> Result<Option<(Arc<LoadedFace>, GlyphId)>> {
    // An outline is no copy of a font, so its licence does not matter.
    let policy = FontPolicy {
        need_embedding: false,
        standard_fonts: StandardFonts::MustEmbed,
    };
    // Quietly: the caller knows what else to do.
    let context = Context::builder().sink(Arc::new(CollectSink::default()));
    let context = context.build().unwrap_or_default();
    let conversion = Engine::new(Arc::clone(set)).conversion(context, policy);
    let services = conversion.services();
    let shape = |family: &str| {
        let style = TextStyle::new(FontRequest::new(family), Length::from_pt(12.0));
        let text = c.to_string();
        services.fonts.shape_line(services.ctx, &text, &style)
    };
    // The font without a name is Helvetica, for which there may be no other.
    let line = match shape("") {
        Err(FontError::MustEmbed(_)) => match set.families().next() {
            Some(family) => shape(family)?,
            None => return Ok(None),
        },
        line => line?,
    };
    let glyph = line.positions().find(|glyph| !glyph.missing);
    Ok(glyph.and_then(|glyph| match glyph.font {
        FontKey::Face(id) => Some((set.face(id)?, glyph.glyph)),
        FontKey::Standard(_) => None,
    }))
}

/// A rectangle in points; `x` and `y` are its top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Frame {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Frame {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

/// Where a link leads
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Target<'a> {
    /// The object with this id
    Id(&'a str),
    Uri(&'a str),
}

/// A link. What is painted until its end belongs to it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LinkArea<'a> {
    pub target: Target<'a>,
    /// Whether `show-destination` asks for a new window
    pub is_new: bool,
    /// What can be clicked. `None` if that is what is painted.
    pub frame: Option<Frame>,
    /// The part of it that is visible, in the coordinates of the page
    pub visible: Option<Frame>,
}

/// A link that is not in the output, because the format has no such links
pub(crate) const LINK_LEFT_OUT: EventId = EventId::new("render.link-left-out");

/// A colour in CMYK that is not written as such
const CMYK_AS_RGB: EventId = EventId::new("render.cmyk-as-rgb");

/// Reports the first colour in CMYK, for a format that could have such colours.
///
/// # Errors
///
/// If the event stops the job
pub(crate) fn report_cmyk(fo: &FoTree, context: &Context) -> Result<()> {
    if let Some((value, place)) = &fo.first_cmyk {
        let message = format!(
            "the colour \"{value}\" is written as RGB, like all colours in CMYK; the output has \
             no CMYK separations of them"
        );
        let event = Event::new(CMYK_AS_RGB, Severity::Warning, message);
        context.report(event.at(*place).with_param("value", value.as_str()))?;
    }
    Ok(())
}

/// The operations an output format has to offer. `begin_*` and `end_*` calls
/// are always properly nested.
pub(crate) trait Painter {
    fn begin_clip(&mut self, frame: Frame);
    fn end_clip(&mut self);
    /// Up to `end_transform` the matrix leads from the coordinates of everything to those
    /// before.
    fn begin_transform(&mut self, matrix: Matrix);
    fn end_transform(&mut self);
    /// Everything up to `end_opacity` is painted as one group.
    fn begin_opacity(&mut self, opacity: f64);
    fn end_opacity(&mut self);
    fn begin_link(&mut self, link: &LinkArea<'_>);
    fn end_link(&mut self);
    fn shape(&mut self, shape: &Shape);
    fn text(&mut self, run: &TextRun<'_>);
    /// Paint an image, stretched to the frame.
    fn image(&mut self, image: ImageId, frame: Frame);
    /// Paint the image of a background.
    fn background(&mut self, image: ImageId, tiles: &Tiles) {
        if tiles.is_inside() {
            self.image(image, tiles.first);
        } else if (tiles.columns, tiles.rows) == (1, 1) {
            self.begin_clip(tiles.area);
            self.image(image, tiles.first);
            self.end_clip();
        } else {
            self.tiles(image, tiles);
        }
    }
    /// Paint an image side by side.
    fn tiles(&mut self, image: ImageId, tiles: &Tiles);
    /// Content for the place comes when later pages are known.
    fn late(&mut self, _place: u32, _around: &Surroundings) {}
    /// The next area on a finished page that is in no other one
    fn begin_part(&mut self, _node: &PageNode) {}
    /// What follows belongs to this area, up to the next one or to its `leave`. `inside` are
    /// the areas in it, which come next.
    fn enter(&mut self, _node: &PageNode, _inside: &[PageNode]) {}
    fn leave(&mut self) {}
    /// Everything up to `end_column` is read before what follows.
    fn begin_column(&mut self) {}
    fn end_column(&mut self) {}

    // The rest is for SVG images. A format without them shows nothing of it.

    fn abilities(&self) -> Abilities {
        Abilities::NONE
    }
    /// The lines that the next image has, which is the one with this number
    fn fonts(&mut self, _conversion: &Conversion, _image: ImageId, _lines: &[ShapedLine]) {}
    /// Everything up to `end_picture` is that image in this frame. If this returns `false`,
    /// it is on the page already and must not be painted; `end_picture` is not called then.
    fn begin_picture(&mut self, _image: ImageId, _frame: Frame) -> bool {
        true
    }
    fn end_picture(&mut self) {}
    /// Fill a path by one of the two rules.
    fn fill(&mut self, _path: &[Segment], _is_even_odd: bool, _brush: Brush<'_>) {}
    fn stroke(&mut self, _path: &[Segment], _line: &Line, _brush: Brush<'_>) {}
    /// Up to `end_clip` only what is in the path can be seen.
    fn begin_clip_path(&mut self, _path: &[Segment], _is_even_odd: bool) {
        self.begin_clip(Frame::new(0.0, 0.0, 0.0, 0.0));
    }
    fn begin_group(&mut self, _group: &Group) {}
    fn end_group(&mut self) {}
    /// Up to `end_mask` a mask is painted instead, in shades of gray. The next group gets
    /// it, and shows as much of itself as the mask is white.
    fn begin_mask(&mut self) {}
    fn end_mask(&mut self) {}
    /// Up to `end_tile` the cell of a pattern is painted, whose corner is at (0, 0). The
    /// next [`Brush::Tile`] has it. The matrix leads to the coordinates of that shape.
    fn begin_tile(&mut self, _size: (f64, f64), _matrix: Matrix) {}
    fn end_tile(&mut self) {}
    /// Paint a picture of an SVG image, or a part of one that had to become pixels.
    fn pixels(&mut self, image: ImageId, frame: Frame) {
        self.image(image, frame);
    }
}

/// A number with at most three decimals and without trailing zeros.
pub(crate) fn number(value: f64) -> String {
    let mut out = String::new();
    push_number(&mut out, value);
    out
}

/// A factor of a matrix with at most six decimals; three would show on a large page.
pub(crate) fn factor(value: f64) -> String {
    let text = format!("{value:.6}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text == "-0" { "0" } else { text }.to_string()
}

/// Adds a [`number`]. Outlines have very many of them, so this avoids the exact but slow
/// formatting of `f64` where the result is certain.
pub(crate) fn push_number(out: &mut String, value: f64) {
    let thousandths = value.abs() * 1000.0;
    let rounded = thousandths.round();
    let is_tie = ((thousandths - rounded).abs() - 0.5).abs() < 1e-4;
    if thousandths.is_nan() || thousandths >= 1e12 || is_tie {
        let text = format!("{value:.3}");
        let text = text.trim_end_matches('0').trim_end_matches('.');
        out.push_str(if text == "-0" { "0" } else { text });
        return;
    }
    // Below the limit, so it fits.
    let rounded = rounded as u64;
    if value < 0.0 && rounded > 0 {
        out.push('-');
    }
    // From the last digit to the first one
    let (mut digits, mut start) = ([0; 16], 16);
    let (mut rest, mut place) = (rounded, 0);
    let mut push = |byte: u8| {
        start -= 1;
        digits[start] = byte;
    };
    let mut is_shown = false;
    while rest > 0 || place < 4 {
        let digit = (rest % 10) as u8;
        is_shown |= digit != 0 || place >= 3;
        if place == 3 && !rounded.is_multiple_of(1000) {
            push(b'.');
        }
        if is_shown {
            push(b'0' + digit);
        }
        rest /= 10;
        place += 1;
    }
    out.extend(digits[start..].iter().map(|&byte| char::from(byte)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_short() {
        assert_eq!(number(12.0), "12");
        assert_eq!(number(841.8898), "841.89");
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(100.0), "100");
        assert_eq!(number(-0.0001), "0");
        assert_eq!(number(-2.25), "-2.25");
    }

    /// The fast way gives what the formatting of the standard library gives.
    #[test]
    fn numbers_are_rounded_exactly() {
        let exact = |value: f64| {
            let text = format!("{value:.3}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            if text == "-0" { "0" } else { text }.to_string()
        };
        let mut seed = 7_u64;
        let mut values = vec![0.0, -0.0, 0.0005, 0.0015, 1.0005, 1e9, 1e15, -0.0005];
        values.extend((0..3000).map(|n| f64::from(n) * 0.0005));
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let digits = [1e3, 1e6, 1e9, 1e13][(seed >> 60) as usize % 4];
            values.push((seed >> 20) as f64 / digits);
        }
        for value in values {
            assert_eq!(number(value), exact(value), "{value:?}");
            assert_eq!(number(-value), exact(-value), "{value:?}");
        }
        assert_eq!(number(f64::INFINITY), "inf");
    }
}
