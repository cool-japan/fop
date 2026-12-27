//! Access to TrueType and OpenType fonts through `read-fonts`
//!
//! `read-fonts` gives the tables; the choice of the `cmap` subtable and the
//! composition of outlines are done here.

use crate::glyph::OutlinePathBuilder;
use read_fonts::ps::cff::CffFontRef;
use read_fonts::tables::cmap::{Cmap, CmapSubtable, PlatformId};
use read_fonts::tables::glyf::{
    Anchor, CompositeGlyph, CompositeGlyphFlags, Glyf, Glyph, PointFlags, SimpleGlyph,
};
use read_fonts::tables::hmtx::Hmtx;
use read_fonts::tables::loca::Loca;
use read_fonts::tables::os2::SelectionFlags;
use read_fonts::types::{GlyphId, NameId, Point, Tag};
use read_fonts::{FontRead, FontRef, ReadError, TableProvider, TopLevelTable};

/// Deepest nesting of the components of a composite glyph
pub(crate) const MAX_COMPONENT_DEPTH: usize = 32;

/// `encodingID` of the Windows platform for symbolic fonts
const WINDOWS_SYMBOL: u16 = 0;
/// `encodingID` of the Windows platform for the Basic Multilingual Plane
const WINDOWS_UNICODE_BMP: u16 = 1;
/// `encodingID` of the Windows platform for all of Unicode
const WINDOWS_UNICODE_FULL: u16 = 10;

/// One face of a font file
pub(crate) struct Face<'a> {
    font: FontRef<'a>,
    units_per_em: u16,
    glyph_count: u16,
    /// Offsets and data of TrueType outlines
    outlines: Option<(Loca<'a>, Glyf<'a>)>,
    cmap: Option<Cmap<'a>>,
    metrics: Option<Hmtx<'a>>,
}

/// The data of a glyph is damaged
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InvalidGlyph;

impl<'a> Face<'a> {
    /// Read the face `index` of a font collection, or face 0 of a single font.
    ///
    /// The tables `head`, `hhea` and `maxp` must be there; all others may be
    /// missing, as they are in the font programs of PDF files.
    pub(crate) fn parse(data: &'a [u8], index: u32) -> Result<Self, ReadError> {
        let font = FontRef::from_index(data, index)?;
        let head = font.head()?;
        font.hhea()?;
        let units_per_em = head.units_per_em();
        if !(16..=16384).contains(&units_per_em) {
            return Err(ReadError::MalformedData("unitsPerEm is out of range"));
        }
        let is_long = match head.index_to_loc_format() {
            0 => false,
            1 => true,
            _ => return Err(ReadError::MalformedData("unknown format of loca")),
        };
        let glyph_count = font.maxp()?.num_glyphs();
        if glyph_count == 0 {
            return Err(ReadError::MalformedData("the font has no glyphs"));
        }
        let loca = font.table_data(Loca::TAG).and_then(|data| {
            // Some fonts have padding at the end of the table.
            let entry = if is_long { 4 } else { 2 };
            let data = data.slice(0..data.len() - data.len() % entry)?;
            Loca::read(data, is_long).ok()
        });
        Ok(Self {
            units_per_em,
            glyph_count,
            outlines: loca.zip(font.glyf().ok()),
            cmap: font.cmap().ok(),
            metrics: font.hmtx().ok(),
            font,
        })
    }

    pub(crate) fn units_per_em(&self) -> u16 {
        self.units_per_em
    }

    pub(crate) fn glyph_count(&self) -> u16 {
        self.glyph_count
    }

    pub(crate) fn has_truetype_outlines(&self) -> bool {
        self.outlines.is_some()
    }

    /// Number of entries in the table directory
    pub(crate) fn table_count(&self) -> usize {
        self.font.table_directory().table_records().len()
    }

    /// Number of subtables of `cmap`
    pub(crate) fn cmap_count(&self) -> usize {
        self.cmap
            .as_ref()
            .map_or(0, |cmap| cmap.encoding_records().len())
    }

    /// Advance width in design units
    pub(crate) fn advance(&self, glyph: u16) -> Option<u16> {
        if glyph >= self.glyph_count {
            return None;
        }
        self.metrics.as_ref()?.advance(GlyphId::from(glyph))
    }

    /// Whether `OS/2` calls the face bold
    pub(crate) fn is_bold(&self) -> bool {
        self.selection().contains(SelectionFlags::BOLD)
    }

    /// Whether the face is italic or oblique
    pub(crate) fn is_italic(&self) -> bool {
        self.selection()
            .intersects(SelectionFlags::ITALIC | SelectionFlags::OBLIQUE)
            || self
                .font
                .post()
                .is_ok_and(|post| post.italic_angle().to_f64() != 0.0)
    }

    fn selection(&self) -> SelectionFlags {
        let Ok(os2) = self.font.os2() else {
            return SelectionFlags::empty();
        };
        let mut selection = os2.fs_selection();
        // Bit 9 was reserved before version 4.
        if os2.version() < 4 {
            selection.remove(SelectionFlags::OBLIQUE);
        }
        selection
    }

    /// The family names in all languages, from the Unicode entries of `name`
    pub(crate) fn families(&self) -> Vec<String> {
        let Ok(names) = self.font.name() else {
            return Vec::new();
        };
        names
            .name_record()
            .iter()
            .filter(|record| record.name_id() == NameId::FAMILY_NAME)
            .filter(|record| match record.platform_id() {
                0 => true,
                3 => matches!(record.encoding_id(), WINDOWS_SYMBOL | WINDOWS_UNICODE_BMP),
                _ => false,
            })
            .filter_map(|record| record.string(names.string_data()).ok())
            .map(|name| name.chars().collect())
            .collect()
    }

    fn subtables(&self) -> impl Iterator<Item = (PlatformId, u16, CmapSubtable<'a>)> + '_ {
        self.cmap.iter().flat_map(|cmap| {
            cmap.encoding_records().iter().filter_map(|record| {
                let subtable = record.subtable(cmap.offset_data()).ok()?;
                Some((record.platform_id(), record.encoding_id(), subtable))
            })
        })
    }

    /// Glyph for a Unicode character, from the first `cmap` subtable that has it
    pub(crate) fn glyph_index(&self, character: char) -> Option<u16> {
        self.subtables()
            .filter(|(platform, encoding, subtable)| match platform {
                PlatformId::Unicode => true,
                PlatformId::Windows => match *encoding {
                    WINDOWS_UNICODE_BMP => true,
                    WINDOWS_UNICODE_FULL => matches!(
                        subtable,
                        CmapSubtable::Format12(_) | CmapSubtable::Format13(_)
                    ),
                    _ => false,
                },
                _ => false,
            })
            .find_map(|(.., subtable)| lookup(&subtable, u32::from(character)))
    }

    /// Look up a character code in the (3, 0) or (1, 0) `cmap` subtable that a
    /// symbolic TrueType font has
    pub(crate) fn symbolic_glyph_index(&self, code: u32) -> Option<u16> {
        /// Codes of a (3, 0) subtable are often moved to this private range.
        const SYMBOL_RANGE: u32 = 0xF000;
        self.subtables().find_map(
            |(platform, encoding, subtable)| match (platform, encoding) {
                (PlatformId::Windows, WINDOWS_SYMBOL) => {
                    lookup(&subtable, code).or_else(|| lookup(&subtable, SYMBOL_RANGE + code))
                }
                (PlatformId::Macintosh, 0) => lookup(&subtable, code),
                _ => None,
            },
        )
    }

    /// TrueType description of a glyph; `None` if it has no outline
    pub(crate) fn glyph(&self, glyph: u16) -> Result<Option<Glyph<'a>>, InvalidGlyph> {
        let (loca, glyf) = self.outlines.as_ref().ok_or(InvalidGlyph)?;
        let offset = |index: usize| {
            let offset = loca.get_raw(index).ok_or(InvalidGlyph)?;
            usize::try_from(offset).map_err(|_| InvalidGlyph)
        };
        let index = usize::from(glyph);
        let data = glyf
            .offset_data()
            .slice(offset(index)?..offset(index + 1)?)
            .ok_or(InvalidGlyph)?;
        // A glyph without contours need not have the fields after the header.
        if data.is_empty() || data.read_at::<i16>(0).map_err(|_| InvalidGlyph)? == 0 {
            return Ok(None);
        }
        Glyph::read(data).map(Some).map_err(|_| InvalidGlyph)
    }

    /// Outline of a glyph in design units, y up; `None` if it is empty.
    ///
    /// The effort is not limited: see [`crate::glyph::GlyphCosts`].
    pub(crate) fn outline(&self, glyph: u16) -> Result<Option<tiny_skia::Path>, InvalidGlyph> {
        let mut builder = OutlinePathBuilder {
            builder: tiny_skia::PathBuilder::new(),
        };
        if self.has_truetype_outlines() {
            let mut points = Points::default();
            self.collect(glyph, 0, &mut points)?;
            points.draw(&mut builder);
        } else {
            self.draw_cff(glyph, &mut builder).ok_or(InvalidGlyph)?;
        }
        Ok(builder.builder.finish())
    }

    fn draw_cff(&self, glyph: u16, builder: &mut OutlinePathBuilder) -> Option<()> {
        let data = self.font.table_data(Tag::new(b"CFF "))?;
        let cff = CffFontRef::new_cff(data.as_bytes(), 0, Some(self.units_per_em.into())).ok()?;
        let glyph = GlyphId::from(glyph);
        let subfont = cff.subfont(cff.subfont_index(glyph)?, &[]).ok()?;
        cff.draw(&subfont, glyph, &[], None, builder).ok()?;
        Some(())
    }

    /// Append the points of a glyph
    fn collect(&self, glyph: u16, depth: usize, points: &mut Points) -> Result<(), InvalidGlyph> {
        if depth >= MAX_COMPONENT_DEPTH {
            return Err(InvalidGlyph);
        }
        match self.glyph(glyph)? {
            None => Ok(()),
            Some(Glyph::Simple(simple)) => points.push_simple(&simple),
            Some(Glyph::Composite(composite)) => self.collect_components(&composite, depth, points),
        }
    }

    /// Append the points of all components, each at its place
    /// (OpenType, `glyf`, "Composite glyph description")
    fn collect_components(
        &self,
        composite: &CompositeGlyph<'a>,
        depth: usize,
        points: &mut Points,
    ) -> Result<(), InvalidGlyph> {
        let base = points.points.len();
        let mut is_incomplete = true;
        for component in composite.components() {
            is_incomplete = component
                .flags
                .contains(CompositeGlyphFlags::MORE_COMPONENTS);
            let start = points.points.len();
            self.collect(component_glyph(component.glyph)?, depth + 1, points)?;

            let [xx, yx, xy, yy] = [
                component.transform.xx,
                component.transform.yx,
                component.transform.xy,
                component.transform.yy,
            ]
            .map(|value| value.to_f32());
            for point in &mut points.points[start..] {
                (point.x, point.y) = (xx * point.x + xy * point.y, yx * point.x + yy * point.y);
            }

            let (dx, dy) = match component.anchor {
                Anchor::Offset { x, y } => {
                    let (x, y) = (f32::from(x), f32::from(y));
                    let scaled = CompositeGlyphFlags::SCALED_COMPONENT_OFFSET;
                    let unscaled = CompositeGlyphFlags::UNSCALED_COMPONENT_OFFSET;
                    if component.flags.contains(scaled) && !component.flags.contains(unscaled) {
                        // The offset is given in the coordinates of the component.
                        (x * xx.hypot(xy), y * yy.hypot(yx))
                    } else {
                        (x, y)
                    }
                }
                // Two points are placed on each other. The first number counts
                // the points of this glyph so far.
                Anchor::Point {
                    base: fixed,
                    component: moved,
                } => {
                    let placed = points.points[..start].get(base + usize::from(fixed));
                    let moved = points.points.get(start + usize::from(moved));
                    let (placed, moved) = placed.zip(moved).ok_or(InvalidGlyph)?;
                    (placed.x - moved.x, placed.y - moved.y)
                }
            };
            for point in &mut points.points[start..] {
                point.x += dx;
                point.y += dy;
            }
        }
        // The iterator ends without an error where the data is cut off.
        if is_incomplete {
            return Err(InvalidGlyph);
        }
        Ok(())
    }
}

/// Glyph number of a component in the range that `maxp` allows
pub(crate) fn component_glyph(glyph: GlyphId) -> Result<u16, InvalidGlyph> {
    u16::try_from(glyph.to_u32()).map_err(|_| InvalidGlyph)
}

/// Glyph for a character code; glyph 0 stands for a missing character
fn lookup(subtable: &CmapSubtable<'_>, code: u32) -> Option<u16> {
    let glyph = subtable.map_codepoint(code)?;
    u16::try_from(glyph.to_u32())
        .ok()
        .filter(|&glyph| glyph != 0)
}

/// Points of TrueType contours
#[derive(Default)]
struct Points {
    points: Vec<Point<f32>>,
    flags: Vec<PointFlags>,
    /// Index after the last point of each contour
    ends: Vec<usize>,
}

impl Points {
    fn push_simple(&mut self, glyph: &SimpleGlyph<'_>) -> Result<(), InvalidGlyph> {
        let start = self.points.len();
        let end = start + glyph.num_points();
        for last in glyph.end_pts_of_contours() {
            let contour_end = start + usize::from(last.get()) + 1;
            if contour_end > end || contour_end <= self.ends.last().map_or(0, |&end| end) {
                return Err(InvalidGlyph);
            }
            self.ends.push(contour_end);
        }
        self.points.resize(end, Point::default());
        self.flags.resize(end, PointFlags::default());
        glyph
            .read_points_fast(&mut self.points[start..], &mut self.flags[start..])
            .map_err(|_| InvalidGlyph)
    }

    fn draw(&self, builder: &mut OutlinePathBuilder) {
        let mut start = 0;
        for &end in &self.ends {
            draw_contour(&self.points[start..end], &self.flags[start..end], builder);
            start = end;
        }
    }
}

/// Draw a closed contour of quadratic curves. Between two control points that
/// follow each other lies an implied point on the curve.
fn draw_contour(points: &[Point<f32>], flags: &[PointFlags], builder: &mut OutlinePathBuilder) {
    // A single point encloses nothing; some fonts use it as an anchor.
    let ([first, second, ..], [first_flags, second_flags, ..]) = (points, flags) else {
        return;
    };
    // The curve starts at the first point that is on it, and `skipped` points
    // before that one are its end.
    let (origin, skipped) = if first_flags.is_on_curve() {
        (*first, 1)
    } else if second_flags.is_on_curve() {
        (*second, 2)
    } else {
        (middle(*first, *second), 1)
    };
    let (head, tail) = points.split_at(skipped);
    let (head_flags, tail_flags) = flags.split_at(skipped);
    // Without the origin, if that is a point of its own
    let head_length = usize::from(!first_flags.is_on_curve());
    let rest = tail
        .iter()
        .zip(tail_flags)
        .chain(head.iter().zip(head_flags).take(head_length));

    builder.move_to(origin.x, origin.y);
    let mut control: Option<Point<f32>> = None;
    for (&point, flags) in rest {
        match (control, flags.is_on_curve()) {
            (Some(c), true) => {
                builder.quad_to(c.x, c.y, point.x, point.y);
                control = None;
            }
            (Some(c), false) => {
                let implied = middle(c, point);
                builder.quad_to(c.x, c.y, implied.x, implied.y);
                control = Some(point);
            }
            (None, true) => builder.line_to(point.x, point.y),
            (None, false) => control = Some(point),
        }
    }
    match control {
        Some(c) => builder.quad_to(c.x, c.y, origin.x, origin.y),
        None => builder.line_to(origin.x, origin.y),
    }
    builder.close();
}

fn middle(a: Point<f32>, b: Point<f32>) -> Point<f32> {
    Point::new(a.x + 0.5 * (b.x - a.x), a.y + 0.5 * (b.y - a.y))
}

#[cfg(test)]
mod tests;
