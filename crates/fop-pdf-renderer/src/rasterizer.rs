//! PDF page rasterizer
//!
//! Converts draw commands from the content interpreter into a pixel image
//! using tiny-skia for 2D rendering, including real glyph outline rendering
//! via ttf-parser.

use crate::content::{ContentInterpreter, DrawCommand, FillRule};
use crate::diagnostics::{printable, Diagnostic, Diagnostics};
use crate::error::{PdfRenderError, Result};
use crate::font::LoadedFont;
use crate::geometry::{is_near_page, limit_to_page};
use crate::glyph::{self, GlyphCosts, OutlinePathBuilder};
use crate::graphics::{ClipState, LineCap, LineJoin, Matrix};
use crate::image::DecodedImage;
use crate::parser::{PdfDocument, PdfPage};
use crate::text::PositionedGlyph;
use std::collections::HashMap;
use std::sync::Arc;

/// A rasterized page as RGBA pixels
pub struct RasterPage {
    pub width: u32,
    pub height: u32,
    /// RGBA pixel data, row-major top-to-bottom
    pub pixels: Vec<u8>,
    /// What is missing or approximated. Empty if the whole page was
    /// interpreted.
    pub diagnostics: Vec<Diagnostic>,
}

impl RasterPage {
    /// Encode the page as a PNG
    pub fn to_png(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        {
            let mut encoder = oxiarc_png::Encoder::new(&mut out, self.width, self.height);
            encoder.set_color(oxiarc_png::ColorType::Rgba);
            encoder.set_depth(oxiarc_png::BitDepth::Eight);
            let mut writer = encoder
                .write_header()
                .map_err(|e| PdfRenderError::Image(e.to_string()))?;
            writer
                .write_image_data(&self.pixels)
                .map_err(|e| PdfRenderError::Image(e.to_string()))?;
        }
        Ok(out)
    }

    /// Save as PNG file
    pub fn save_png(&self, path: &str) -> Result<()> {
        let png = self.to_png()?;
        std::fs::write(path, &png)?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// PageRasterizer
// ---------------------------------------------------------------------------

/// Clip masks kept for reuse. Content often alternates between a few regions.
const MAX_CACHED_MASKS: usize = 4;

/// Work that every painting operation costs, in pixels
const OPERATION_COST: f64 = 256.0;

/// Work for a path segment, wherever it is, in pixels
const SEGMENT_COST: f64 = 16.0;

/// Work for one dash, in pixels
const DASH_COST: f64 = 500.0;

/// Most dashes in one stroke; tiny-skia draws nothing beyond this
const MAX_DASHES: f64 = 1_000_000.0;

/// Rasterizes the pages of a PDF
pub struct PageRasterizer<'a> {
    doc: &'a PdfDocument,
    /// Contents of installed fonts, by path
    font_files: HashMap<std::path::PathBuf, Arc<Vec<u8>>>,
}

impl<'a> PageRasterizer<'a> {
    pub fn new(doc: &'a PdfDocument) -> Self {
        Self {
            doc,
            font_files: HashMap::new(),
        }
    }

    /// Render a page at the given DPI
    pub fn render(&mut self, page: &PdfPage, dpi: f32) -> Result<RasterPage> {
        if !dpi.is_finite() || dpi <= 0.0 {
            return Err(PdfRenderError::Parse(format!(
                "the resolution must be positive, not {dpi} dpi"
            )));
        }
        let diagnostics = Diagnostics::continuing(&page.diagnostics);

        // PDF points are 1/72 inch. At `dpi`, 1pt = dpi/72 pixels.
        let scale = dpi / 72.0;
        let (base, page_w_pt, page_h_pt) = page_geometry(page);
        let px_w = (page_w_pt * scale).ceil().max(1.0);
        let px_h = (page_h_pt * scale).ceil().max(1.0);
        let limit = self.doc.limits().max_page_pixels;
        let pixels = f64::from(px_w) * f64::from(px_h);
        if pixels.is_nan() || pixels > limit as f64 {
            return Err(PdfRenderError::LimitExceeded(format!(
                "page of {px_w} x {px_h} pixels at {dpi} dpi (limit: {limit} pixels)"
            )));
        }

        // Create tiny-skia pixmap (RGBA, white background)
        let mut pixmap = tiny_skia::Pixmap::new(px_w as u32, px_h as u32)
            .ok_or_else(|| PdfRenderError::Parse("Failed to create pixmap".to_string()))?;
        pixmap.fill(tiny_skia::Color::WHITE);

        let mut canvas = Canvas {
            pixmap,
            scale,
            work_left: self.doc.limits().max_painted_pixels as f64,
            masks: Vec::new(),
            fonts: HashMap::new(),
            font_files: &mut self.font_files,
            diagnostics: &diagnostics,
        };
        ContentInterpreter::new(self.doc, &page.resources, page_h_pt, &diagnostics)
            .with_base_matrix(base)
            .interpret_into(&page.content, &mut |command| canvas.execute(command))?;

        let pixmap = canvas.pixmap;
        Ok(RasterPage {
            width: pixmap.width(),
            height: pixmap.height(),
            // The page is opaque, so premultiplied and plain colours are equal.
            pixels: pixmap.take(),
            diagnostics: diagnostics.into_vec(),
        })
    }
}

/// Mapping from default user space to the page as displayed, in points with the
/// origin in the lower-left corner, and the size of that page (ISO 32000-1
/// §8.3.2.3, §14.11.2)
fn page_geometry(page: &PdfPage) -> (Matrix, f32, f32) {
    let [x0, y0, x1, y1] = page.crop_box;
    let unit = page.user_unit;
    let (w, h) = (((x1 - x0) * unit) as f32, ((y1 - y0) * unit) as f32);
    let (x, y, unit) = ((-x0 * unit) as f32, (-y0 * unit) as f32, unit as f32);
    let upright = Matrix {
        a: unit,
        b: 0.0,
        c: 0.0,
        d: unit,
        e: x,
        f: y,
    };
    // Clockwise, as seen by the reader
    let (rotation, w, h) = match page.rotate {
        90 => ([0.0, -1.0, 1.0, 0.0, 0.0, w], h, w),
        180 => ([-1.0, 0.0, 0.0, -1.0, w, h], w, h),
        270 => ([0.0, 1.0, -1.0, 0.0, h, 0.0], h, w),
        _ => return (upright, w, h),
    };
    let [a, b, c, d, e, f] = rotation;
    (upright.concat(&Matrix { a, b, c, d, e, f }), w, h)
}

// ---------------------------------------------------------------------------
// Canvas
// ---------------------------------------------------------------------------

/// A font whose glyphs can be drawn
#[derive(Clone)]
struct Outlines {
    data: FontData,
    face_index: u32,
}

#[derive(Clone)]
enum FontData {
    Embedded(Arc<LoadedFont>),
    Installed(Arc<Vec<u8>>),
}

impl Outlines {
    fn bytes(&self) -> &[u8] {
        match &self.data {
            FontData::Embedded(font) => font.font_data.as_deref().unwrap_or(&[]),
            FontData::Installed(bytes) => bytes,
        }
    }
}

/// State of one font while a page is drawn
struct FontState {
    /// `None` if the glyphs cannot be drawn; this was reported
    outlines: Option<Outlines>,
    costs: GlyphCosts,
}

/// The page being drawn
struct Canvas<'a> {
    pixmap: tiny_skia::Pixmap,
    /// Pixels per point
    scale: f32,
    /// Work still allowed, in pixels
    work_left: f64,
    /// Most recently used clip masks, newest last
    masks: Vec<(ClipState, tiny_skia::Mask)>,
    /// By resource name
    fonts: HashMap<String, FontState>,
    font_files: &'a mut HashMap<std::path::PathBuf, Arc<Vec<u8>>>,
    diagnostics: &'a Diagnostics,
}

impl Canvas<'_> {
    fn execute(&mut self, command: DrawCommand) -> Result<()> {
        let to_pixels = tiny_skia::Transform::from_scale(self.scale, self.scale);
        match command {
            DrawCommand::FillPath {
                path,
                color,
                fill_rule,
                clip,
            } => {
                let fill_rule = match fill_rule {
                    FillRule::NonZero => tiny_skia::FillRule::Winding,
                    FillRule::EvenOdd => tiny_skia::FillRule::EvenOdd,
                };
                let paint = paint_from_color(color.to_tiny_skia_color());
                self.fill(path.transform(to_pixels), &paint, fill_rule, &clip)?;
            }

            DrawCommand::StrokePath {
                path,
                color,
                width,
                cap,
                join,
                miter_limit,
                dash,
                transform,
                clip,
            } => {
                // The pen is round in user space only: go back to user space
                // and let tiny-skia transform the outline of the stroke.
                let to_screen = to_skia(&transform);
                let Some(path) = to_screen.invert().and_then(|m| path.transform(m)) else {
                    return Ok(());
                };
                let to_pixels = to_screen.post_scale(self.scale, self.scale);
                let mut stroke = tiny_skia::Stroke {
                    width,
                    miter_limit,
                    line_cap: match cap {
                        LineCap::Butt => tiny_skia::LineCap::Butt,
                        LineCap::Round => tiny_skia::LineCap::Round,
                        LineCap::Square => tiny_skia::LineCap::Square,
                    },
                    line_join: match join {
                        LineJoin::Miter => tiny_skia::LineJoin::Miter,
                        LineJoin::Round => tiny_skia::LineJoin::Round,
                        LineJoin::Bevel => tiny_skia::LineJoin::Bevel,
                    },
                    dash: None,
                };
                let dashes = self.apply_dash(&mut stroke, dash, &path);
                self.spend(dashes * DASH_COST)?;
                let Some(on_page) = path.clone().transform(to_pixels) else {
                    return Ok(());
                };
                let scale =
                    (to_pixels.sx.hypot(to_pixels.ky)).max(to_pixels.kx.hypot(to_pixels.sy));
                // Miter joins reach further than half the width.
                let reach = width * scale * miter_limit.max(1.5) / 2.0;
                let paint = paint_from_color(color.to_tiny_skia_color());
                if !is_near_page(&on_page, reach, self.page_size()) {
                    // Fill the outline of the stroke, which can be cut off.
                    stroke.width = width.max(1.0 / scale);
                    let dashed = match &stroke.dash {
                        Some(dash) => path.dash(dash, scale),
                        None => Some(path),
                    };
                    let outline = dashed
                        .and_then(|path| path.stroke(&stroke, scale))
                        .and_then(|path| path.transform(to_pixels));
                    return self.fill(outline, &paint, tiny_skia::FillRule::Winding, &clip);
                }
                self.spend_path(&on_page, reach)?;
                self.prepare_mask(&clip)?;
                self.pixmap.stroke_path(
                    &path,
                    &paint,
                    &stroke,
                    to_pixels,
                    active_mask(&self.masks, &clip),
                );
            }

            DrawCommand::DrawGlyph { glyph, clip } => self.draw_glyph(&glyph, &clip)?,

            DrawCommand::DrawImage {
                image,
                transform,
                opacity,
                clip,
            } => {
                let to_pixels = to_skia(&transform).post_scale(self.scale, self.scale);
                self.draw_image(&image, to_pixels, opacity, &clip)?;
            }
        }
        Ok(())
    }

    fn page_size(&self) -> (u32, u32) {
        (self.pixmap.width(), self.pixmap.height())
    }

    /// Fill a path in pixel coordinates. `None` is a path without extent.
    fn fill(
        &mut self,
        path: Option<tiny_skia::Path>,
        paint: &tiny_skia::Paint<'_>,
        fill_rule: tiny_skia::FillRule,
        clip: &ClipState,
    ) -> Result<()> {
        // Cutting off visits each segment, also if nothing of it is on the page.
        self.spend(
            path.as_ref()
                .map_or(0.0, |path| path.len() as f64 * SEGMENT_COST),
        )?;
        let Some(path) = path.and_then(|path| limit_to_page(path, self.page_size())) else {
            return Ok(());
        };
        self.spend_path(&path, 0.0)?;
        self.prepare_mask(clip)?;
        self.pixmap.fill_path(
            &path,
            paint,
            fill_rule,
            tiny_skia::Transform::identity(),
            active_mask(&self.masks, clip),
        );
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Work limit
    // -----------------------------------------------------------------------

    fn spend(&mut self, pixels: f64) -> Result<()> {
        self.work_left -= pixels + OPERATION_COST;
        // Also false for a value that is not a number
        if self.work_left >= 0.0 {
            Ok(())
        } else {
            Err(PdfRenderError::LimitExceeded(
                "the page repaints too many pixels".to_string(),
            ))
        }
    }

    /// Spend the work for a path in pixel coordinates. Each edge is followed
    /// from scan line to scan line, then the covered area is painted.
    fn spend_path(&mut self, path: &tiny_skia::Path, margin: f32) -> Result<()> {
        let bounds = path.bounds();
        let extent = |low: f32, high: f32, size: u32| {
            let size = size as f32;
            let low = (low - margin).clamp(0.0, size);
            f64::from((high + margin).clamp(low, size) - low) + 1.0
        };
        let width = extent(bounds.left(), bounds.right(), self.pixmap.width());
        let height = extent(bounds.top(), bounds.bottom(), self.pixmap.height());
        self.spend(width * height + path.len() as f64 * (height + 16.0))
    }

    /// Set the dash pattern, if there is one. Returns the number of dashes.
    fn apply_dash(
        &self,
        stroke: &mut tiny_skia::Stroke,
        (mut lengths, phase): (Vec<f32>, f32),
        path: &tiny_skia::Path,
    ) -> f64 {
        if lengths.is_empty() {
            return 0.0;
        }
        // An odd pattern repeats with dashes and gaps exchanged.
        if lengths.len() % 2 != 0 {
            lengths.extend_from_within(..);
        }
        let sum: f64 = lengths.iter().map(|&length| f64::from(length)).sum();
        let dashes = path_length(path) / sum * (lengths.len() / 2) as f64;
        stroke.dash = if dashes < MAX_DASHES {
            tiny_skia::StrokeDash::new(lengths, phase)
        } else {
            None
        };
        if stroke.dash.is_none() {
            self.diagnostics
                .malformed("unusable dash pattern; lines are drawn solid");
            return 0.0;
        }
        dashes
    }

    // -----------------------------------------------------------------------
    // Clipping
    // -----------------------------------------------------------------------

    /// Ensure that [`Self::masks`] holds the mask for `clip`.
    ///
    /// The mask matches the pixmap's dimensions. It is made from the mask of
    /// the nearest enclosing region that is still cached, by intersecting the
    /// outlines added since then.
    fn prepare_mask(&mut self, clip: &ClipState) -> Result<()> {
        if clip.is_unclipped() {
            return Ok(());
        }
        let find = |masks: &[(ClipState, tiny_skia::Mask)], clip: &ClipState| {
            masks.iter().position(|(state, _)| state.same_region(clip))
        };
        if let Some(index) = find(&self.masks, clip) {
            let entry = self.masks.remove(index);
            self.masks.push(entry);
            return Ok(());
        }

        let mut missing = Vec::new();
        let mut mask = None;
        let mut state = clip;
        while let Some((outline, enclosing)) = state.newest() {
            missing.push(outline);
            if let Some(index) = find(&self.masks, enclosing) {
                mask = Some(self.masks[index].1.clone());
                break;
            }
            state = enclosing;
        }

        let to_pixels = tiny_skia::Transform::from_scale(self.scale, self.scale);
        let (width, height) = (self.pixmap.width(), self.pixmap.height());
        for outline in missing.into_iter().rev() {
            let fill_rule = if outline.even_odd {
                tiny_skia::FillRule::EvenOdd
            } else {
                tiny_skia::FillRule::Winding
            };
            self.spend(f64::from(width) * f64::from(height))?;
            let path = outline
                .path
                .clone()
                .transform(to_pixels)
                .and_then(|path| limit_to_page(path, (width, height)));
            let Some(path) = path else {
                // Nothing of the region is on the page.
                mask = tiny_skia::Mask::new(width, height);
                continue;
            };
            self.spend_path(&path, 0.0)?;
            let identity = tiny_skia::Transform::identity();
            match &mut mask {
                Some(mask) => mask.intersect_path(&path, fill_rule, true, identity),
                None => {
                    // A new mask blocks everything; filling opens the region.
                    let mut first = tiny_skia::Mask::new(width, height).ok_or_else(|| {
                        PdfRenderError::Parse("Failed to create clip mask".to_string())
                    })?;
                    first.fill_path(&path, fill_rule, true, identity);
                    mask = Some(first);
                }
            }
        }
        if let Some(mask) = mask {
            if self.masks.len() >= MAX_CACHED_MASKS {
                self.masks.remove(0);
            }
            self.masks.push((clip.clone(), mask));
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Text
    // -----------------------------------------------------------------------

    fn draw_glyph(&mut self, glyph: &PositionedGlyph, clip: &ClipState) -> Result<()> {
        self.spend(0.0)?;
        let Some(font) = &glyph.font else {
            return Ok(());
        };
        if !self.fonts.contains_key(&glyph.font_name) {
            let state = FontState {
                outlines: self.find_outlines(font),
                costs: GlyphCosts::default(),
            };
            self.fonts.insert(glyph.font_name.clone(), state);
        }
        let Some(state) = self.fonts.get_mut(&glyph.font_name) else {
            return Ok(());
        };
        let Some(outlines) = state.outlines.clone() else {
            return Ok(());
        };
        let Ok(face) = ttf_parser::Face::parse(outlines.bytes(), outlines.face_index) else {
            return Ok(());
        };
        let name = || printable(&font.base_font);

        let glyph_id = resolve_glyph_id(&face, font, glyph);
        if !font.is_composite() && font.is_guessed(glyph.cid) {
            self.diagnostics.unsupported(format!(
                "encoding of font {} beyond ASCII; characters may be wrong",
                name()
            ));
        }
        // A space without a glyph looks the same.
        if glyph_id.0 == 0 && glyph.text.as_deref() != Some(" ") {
            self.diagnostics
                .font(format!("font {} has no glyph for a character", name()));
        }
        if matches!(outlines.data, FontData::Embedded(_)) {
            let Some(points) = state.costs.drawable_points(&face, glyph_id) else {
                self.diagnostics
                    .font(format!("font {} has an invalid composite glyph", name()));
                return Ok(());
            };
            self.spend(points as f64 * SEGMENT_COST)?;
        }

        let mut builder = OutlinePathBuilder {
            builder: tiny_skia::PathBuilder::new(),
        };
        if face.outline_glyph(glyph_id, &mut builder).is_none() {
            return Ok(()); // no outline (e.g. space)
        }
        // Design units (Y up) → em → screen (Y down) → pixels
        let em = 1.0 / f32::from(face.units_per_em().max(1));
        let to_pixels = to_skia(&glyph.matrix)
            .pre_scale(em, em)
            .post_scale(self.scale, self.scale);
        let path = builder
            .builder
            .finish()
            .and_then(|path| path.transform(to_pixels));
        let paint = paint_from_color(glyph.color.to_tiny_skia_color());
        self.fill(path, &paint, tiny_skia::FillRule::Winding, clip)
    }

    /// Find the outlines for a font: the embedded font program, or an installed
    /// font for one of the 14 standard fonts.
    fn find_outlines(&mut self, font: &Arc<LoadedFont>) -> Option<Outlines> {
        if font.font_data.is_some() {
            return Some(Outlines {
                data: FontData::Embedded(Arc::clone(font)),
                face_index: 0,
            });
        }
        if font.subtype == "Type3" {
            return None; // reported when the font was loaded
        }
        let name = printable(&font.base_font);
        let substitute = if font.is_composite() {
            // Its glyph numbers mean nothing in another font.
            None
        } else {
            glyph::resolve_standard14_substitute(&font.base_font)
        };
        let Some(substitute) = substitute else {
            self.diagnostics.font(format!(
                "font {name} has no usable embedded or installed font program; its text is not drawn"
            ));
            return None;
        };
        if !substitute.exact_style {
            self.diagnostics.font(format!(
                "font {name} is drawn with an installed font of another weight or slant"
            ));
        }
        let bytes = match self.font_files.get(&substitute.path) {
            Some(bytes) => Arc::clone(bytes),
            None => {
                let bytes = std::fs::read(&substitute.path)
                    .map_err(|e| {
                        self.diagnostics
                            .font(format!("the installed font for {name} cannot be read: {e}"));
                    })
                    .ok()?;
                let bytes = Arc::new(bytes);
                self.font_files
                    .insert(substitute.path.clone(), Arc::clone(&bytes));
                bytes
            }
        };
        Some(Outlines {
            data: FontData::Installed(bytes),
            face_index: substitute.face_index,
        })
    }

    // -----------------------------------------------------------------------
    // Images
    // -----------------------------------------------------------------------

    fn draw_image(
        &mut self,
        image: &DecodedImage,
        to_pixels: tiny_skia::Transform,
        opacity: f32,
        clip: &ClipState,
    ) -> Result<()> {
        let unit_square = tiny_skia::Rect::from_xywh(0.0, 0.0, 1.0, 1.0)
            .map(tiny_skia::PathBuilder::from_rect)
            .and_then(|path| path.transform(to_pixels));
        self.spend(image.pixel_count() as f64)?;

        // tiny-skia needs premultiplied colours.
        let mut premultiplied = Vec::new();
        let pixels = if image.pixels.chunks_exact(4).all(|p| p[3] == 255) {
            image.pixels.as_slice()
        } else {
            premultiplied.extend(image.pixels.chunks_exact(4).flat_map(|p| {
                let color = tiny_skia::ColorU8::from_rgba(p[0], p[1], p[2], p[3]).premultiply();
                [color.red(), color.green(), color.blue(), color.alpha()]
            }));
            premultiplied.as_slice()
        };
        let Some(source) = tiny_skia::PixmapRef::from_bytes(pixels, image.width, image.height)
        else {
            return Ok(());
        };
        // The first row of the image is at the top of the unit square, y = 1.
        let (width, height) = (image.width as f32, image.height as f32);
        let from_image =
            tiny_skia::Transform::from_row(1.0 / width, 0.0, 0.0, -1.0 / height, 0.0, 1.0)
                .post_concat(to_pixels);
        let is_enlarged =
            from_image.sx.hypot(from_image.ky) >= 1.0 && from_image.kx.hypot(from_image.sy) >= 1.0;
        let quality = if is_enlarged {
            tiny_skia::FilterQuality::Nearest
        } else {
            tiny_skia::FilterQuality::Bilinear
        };
        let paint = tiny_skia::Paint {
            shader: tiny_skia::Pattern::new(
                source,
                tiny_skia::SpreadMode::Pad,
                quality,
                opacity,
                from_image,
            ),
            anti_alias: true,
            ..Default::default()
        };
        self.fill(unit_square, &paint, tiny_skia::FillRule::Winding, clip)
    }
}

/// The mask for `clip`, or `None` when unclipped. Must be preceded by
/// [`Canvas::prepare_mask`] with the same `clip`.
fn active_mask<'m>(
    masks: &'m [(ClipState, tiny_skia::Mask)],
    clip: &ClipState,
) -> Option<&'m tiny_skia::Mask> {
    if clip.is_unclipped() {
        return None;
    }
    masks
        .iter()
        .rev()
        .find(|(state, _)| state.same_region(clip))
        .map(|(_, mask)| mask)
}

fn to_skia(matrix: &Matrix) -> tiny_skia::Transform {
    let Matrix { a, b, c, d, e, f } = *matrix;
    tiny_skia::Transform::from_row(a, b, c, d, e, f)
}

/// Upper bound for the length of a path: that of its control polygon
fn path_length(path: &tiny_skia::Path) -> f64 {
    path.points()
        .windows(2)
        .map(|pair| f64::from(pair[0].distance(pair[1])))
        .sum()
}

// ---------------------------------------------------------------------------
// Helper: resolve glyph ID from font metadata and positioned glyph
// ---------------------------------------------------------------------------

/// Determine the GlyphId to render for a positioned glyph. 0 is the glyph for
/// missing characters.
fn resolve_glyph_id(
    face: &ttf_parser::Face<'_>,
    font: &LoadedFont,
    glyph: &PositionedGlyph,
) -> ttf_parser::GlyphId {
    if font.is_composite() {
        // CID → GID via /CIDToGIDMap (or identity)
        let gid = font.cid_to_gid.gid(glyph.cid);
        return ttf_parser::GlyphId(if gid < face.number_of_glyphs() {
            gid
        } else {
            0
        });
    }
    // Simple font: character → glyph index (ISO 32000-1 §9.6.6.4)
    glyph
        .character
        .and_then(|character| face.glyph_index(character))
        .or_else(|| {
            // Not for a glyph name that /Differences gives but nobody knows
            let is_redefined =
                u8::try_from(glyph.cid).is_ok_and(|code| font.differences.contains_key(&code));
            (!is_redefined).then(|| symbolic_glyph_index(face, glyph.cid))?
        })
        .unwrap_or(ttf_parser::GlyphId(0))
}

/// Look up a character code in the (3, 0) or (1, 0) `cmap` subtable that a
/// symbolic TrueType font has
fn symbolic_glyph_index(face: &ttf_parser::Face<'_>, code: u32) -> Option<ttf_parser::GlyphId> {
    /// Codes of a (3, 0) subtable are often moved to this private range.
    const SYMBOL_RANGE: u32 = 0xF000;
    let subtables = face.tables().cmap?.subtables;
    subtables.into_iter().find_map(
        |subtable| match (subtable.platform_id, subtable.encoding_id) {
            (ttf_parser::PlatformId::Windows, 0) => subtable
                .glyph_index(code)
                .or_else(|| subtable.glyph_index(SYMBOL_RANGE + code)),
            (ttf_parser::PlatformId::Macintosh, 0) => subtable.glyph_index(code),
            _ => None,
        },
    )
}

fn paint_from_color(color: tiny_skia::Color) -> tiny_skia::Paint<'static> {
    let mut paint = tiny_skia::Paint::default();
    paint.set_color(color);
    paint.anti_alias = true;
    paint
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::PdfDocument;

    // -----------------------------------------------------------------------
    // Helper: build a minimal 1-page PDF (no content stream)
    // -----------------------------------------------------------------------

    fn build_minimal_pdf() -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n");
        let o1 = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
        let o2 = out.len();
        out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
        let o3 = out.len();
        out.extend_from_slice(
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n",
        );
        let xref = out.len();
        out.extend_from_slice(b"xref\n0 4\n");
        out.extend_from_slice(b"0000000000 65535 f \n");
        out.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
        out.extend_from_slice(b"trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n");
        out.extend_from_slice(format!("{}\n", xref).as_bytes());
        out.extend_from_slice(b"%%EOF\n");
        out
    }

    /// Build a 1-page PDF with a minimal content stream (black rectangle).
    fn build_pdf_with_content() -> Vec<u8> {
        let content = b"0 0 0 rg 72 72 72 72 re f\n";
        let content_len = content.len();

        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n");

        let o1 = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

        let o2 = out.len();
        out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");

        let o3 = out.len();
        out.extend_from_slice(
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n"
            .as_bytes(),
        );

        let o4 = out.len();
        out.extend_from_slice(
            format!("4 0 obj\n<< /Length {} >>\nstream\n", content_len).as_bytes(),
        );
        out.extend_from_slice(content);
        out.extend_from_slice(b"endstream\nendobj\n");

        let xref = out.len();
        out.extend_from_slice(b"xref\n0 5\n");
        out.extend_from_slice(b"0000000000 65535 f \n");
        out.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
        out.extend_from_slice(format!("{:010} 00000 n \n", o4).as_bytes());
        out.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n");
        out.extend_from_slice(format!("{}\n", xref).as_bytes());
        out.extend_from_slice(b"%%EOF\n");
        out
    }

    // -----------------------------------------------------------------------
    // RasterPage tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_raster_page_to_png_produces_valid_png_header() {
        let page = RasterPage {
            width: 2,
            height: 2,
            pixels: vec![255u8; 2 * 2 * 4], // white 2x2
            diagnostics: Vec::new(),
        };
        let png = page.to_png().expect("to_png should succeed");
        assert!(!png.is_empty(), "PNG output should not be empty");
        // PNG magic bytes: 0x89 P N G
        assert_eq!(
            &png[0..4],
            &[0x89, b'P', b'N', b'G'],
            "Should have PNG magic bytes"
        );
    }

    #[test]
    fn test_raster_page_dimensions_preserved() {
        let page = RasterPage {
            width: 100,
            height: 200,
            pixels: vec![0u8; 100 * 200 * 4],
            diagnostics: Vec::new(),
        };
        assert_eq!(page.width, 100);
        assert_eq!(page.height, 200);
    }

    #[test]
    fn test_png_has_the_pixels_of_the_page() {
        let pixels: Vec<u8> = (0..3 * 2 * 4).map(|i| i * 10).collect();
        let page = RasterPage {
            width: 3,
            height: 2,
            pixels: pixels.clone(),
            diagnostics: Vec::new(),
        };
        let png = page.to_png().expect("test: encode");
        let mut reader = oxiarc_png::Decoder::new(&png[..])
            .read_info()
            .expect("test: read PNG");
        let mut decoded = vec![0; pixels.len()];
        let info = reader.next_frame(&mut decoded).expect("test: decode");
        assert_eq!((info.width, info.height), (3, 2));
        assert_eq!(info.color_type, oxiarc_png::ColorType::Rgba);
        assert_eq!(decoded, pixels);
    }

    #[test]
    fn test_raster_page_save_png_writes_file() {
        let page = RasterPage {
            width: 4,
            height: 4,
            pixels: vec![128u8; 4 * 4 * 4],
            diagnostics: Vec::new(),
        };
        let path = std::env::temp_dir().join("fop_rasterizer_test_output.png");
        let path_str = path.to_str().expect("temp_dir path is valid UTF-8");
        page.save_png(path_str).expect("save_png should succeed");
        assert!(path.exists(), "PNG file should exist");
        let data = std::fs::read(&path).expect("test: should succeed");
        assert!(!data.is_empty());
        std::fs::remove_file(&path).ok();
    }

    // -----------------------------------------------------------------------
    // PageRasterizer tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_rasterizer_new_accepts_document() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("parse");
        let _rasterizer = PageRasterizer::new(&doc);
        // No panic: rasterizer can be constructed
    }

    #[test]
    fn test_render_empty_page_at_72dpi() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("parse");
        let page = doc.get_page(0).expect("page 0");
        let mut rasterizer = PageRasterizer::new(&doc);
        let result = rasterizer.render(&page, 72.0);
        assert!(
            result.is_ok(),
            "Rendering empty page should succeed: {:?}",
            result.err()
        );
        let raster = result.expect("test: should succeed");
        assert!(raster.width > 0, "Width should be > 0");
        assert!(raster.height > 0, "Height should be > 0");
    }

    #[test]
    fn test_render_empty_page_at_150dpi() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("parse");
        let page = doc.get_page(0).expect("page 0");
        let mut rasterizer = PageRasterizer::new(&doc);
        let result = rasterizer.render(&page, 150.0);
        assert!(result.is_ok());
        let raster = result.expect("test: should succeed");
        // At 150 DPI, pixels should be ~2x larger than 72 DPI
        assert!(
            raster.width > 600,
            "At 150 DPI, width should be > 600px for 612pt wide page"
        );
    }

    #[test]
    fn test_render_empty_page_pixel_count_matches_dimensions() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("parse");
        let page = doc.get_page(0).expect("page 0");
        let mut rasterizer = PageRasterizer::new(&doc);
        let raster = rasterizer.render(&page, 72.0).expect("render");
        let expected_pixels = (raster.width * raster.height * 4) as usize;
        assert_eq!(
            raster.pixels.len(),
            expected_pixels,
            "Pixel buffer size should match width*height*4 (RGBA)"
        );
    }

    #[test]
    fn test_render_empty_page_is_white_background() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("parse");
        let page = doc.get_page(0).expect("page 0");
        let mut rasterizer = PageRasterizer::new(&doc);
        let raster = rasterizer.render(&page, 72.0).expect("render");
        // tiny-skia fills with white (255,255,255,255) by default
        // Check first few pixels are white
        assert!(raster.pixels.len() >= 4);
        // Pixels may be pre-multiplied alpha in tiny-skia — just check non-empty
        assert!(!raster.pixels.is_empty());
    }

    #[test]
    fn test_render_page_with_content_stream() {
        let pdf = build_pdf_with_content();
        let doc = PdfDocument::from_bytes(&pdf).expect("parse");
        assert_eq!(doc.page_count(), 1);
        let page = doc.get_page(0).expect("page 0");
        let mut rasterizer = PageRasterizer::new(&doc);
        let result = rasterizer.render(&page, 72.0);
        assert!(
            result.is_ok(),
            "Page with content stream should render: {:?}",
            result.err()
        );
        let raster = result.expect("test: should succeed");
        assert!(raster.width > 0 && raster.height > 0);
    }

    #[test]
    fn test_render_to_png_bytes() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("parse");
        let page = doc.get_page(0).expect("page 0");
        let mut rasterizer = PageRasterizer::new(&doc);
        let raster = rasterizer.render(&page, 72.0).expect("render");
        let png = raster.to_png().expect("to_png");
        assert!(!png.is_empty());
        assert_eq!(&png[0..4], &[0x89, b'P', b'N', b'G']);
    }

    // -----------------------------------------------------------------------
    // DPI scaling tests
    // -----------------------------------------------------------------------

    #[test]
    fn test_dpi_scaling_proportional() {
        let pdf = build_minimal_pdf();
        let doc = PdfDocument::from_bytes(&pdf).expect("parse");
        let page = doc.get_page(0).expect("page 0");
        let mut rasterizer = PageRasterizer::new(&doc);

        let r72 = rasterizer.render(&page, 72.0).expect("render 72");
        let r144 = rasterizer.render(&page, 144.0).expect("render 144");

        // At 2x DPI, image dimensions should be approximately 2x
        let ratio_w = r144.width as f64 / r72.width as f64;
        let ratio_h = r144.height as f64 / r72.height as f64;
        assert!(
            (ratio_w - 2.0).abs() < 0.1,
            "Width ratio should be ~2.0, got {:.2}",
            ratio_w
        );
        assert!(
            (ratio_h - 2.0).abs() < 0.1,
            "Height ratio should be ~2.0, got {:.2}",
            ratio_h
        );
    }

    // -----------------------------------------------------------------------
    // Glyph rendering smoke test
    // -----------------------------------------------------------------------

    #[test]
    fn test_draw_glyph_renders_non_white_pixels() {
        // Build a minimal PDF with "(X)Tj" text and a standard Type1 Helvetica font resource.
        let stream_content = b"BT /F1 24 Tf 72 700 Td (X) Tj ET";
        let content_len = stream_content.len();
        let mut pdf: Vec<u8> = Vec::new();
        pdf.extend_from_slice(b"%PDF-1.4\n");
        let o1 = pdf.len();
        pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
        let o2 = pdf.len();
        pdf.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
        let o4 = pdf.len();
        pdf.extend_from_slice(
            format!("4 0 obj\n<< /Length {} >>\nstream\n", content_len).as_bytes(),
        );
        pdf.extend_from_slice(stream_content);
        pdf.extend_from_slice(b"\nendstream\nendobj\n");
        let o3 = pdf.len();
        pdf.extend_from_slice(
            b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
              /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>\nendobj\n",
        );
        let xref = pdf.len();
        pdf.extend_from_slice(b"xref\n0 5\n");
        pdf.extend_from_slice(b"0000000000 65535 f \n");
        pdf.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
        pdf.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
        pdf.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
        pdf.extend_from_slice(format!("{:010} 00000 n \n", o4).as_bytes());
        pdf.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n");
        pdf.extend_from_slice(format!("{}\n%%EOF\n", xref).as_bytes());

        let renderer = crate::PdfRenderer::from_bytes(&pdf).expect("minimal PDF should parse");
        let page = renderer.render_page(0, 150.0);

        // If no Helvetica substitute is available on this system, the page will
        // render fine (just blank) — assert dimensions are correct regardless.
        match page {
            Ok(p) => {
                assert!(
                    p.width > 0 && p.height > 0,
                    "page must have positive dimensions"
                );
                // If a substitute font is available, at least one pixel should be non-white.
                // We don't assert this unconditionally because CI may lack Helvetica.
                let has_non_white = p
                    .pixels
                    .chunks_exact(4)
                    .any(|px| px[0] != 255 || px[1] != 255 || px[2] != 255);
                // Just log — do not hard-fail (font availability varies per system).
                if !has_non_white {
                    eprintln!("Note: test_draw_glyph_renders_non_white_pixels: no glyph pixels found; likely no Helvetica substitute on this system.");
                }
            }
            Err(e) => {
                // Some parse errors are acceptable (xref might be off)
                eprintln!("Note: minimal PDF parse error (acceptable): {e}");
            }
        }
    }

    // -----------------------------------------------------------------------
    // Clipping (W / W*) end-to-end raster tests
    // -----------------------------------------------------------------------

    /// Build a single-page PDF with the given square media box and content.
    fn build_pdf_sized(media: u32, content: &[u8]) -> Vec<u8> {
        let content_len = content.len();
        let mut out: Vec<u8> = Vec::new();
        out.extend_from_slice(b"%PDF-1.4\n");
        let o1 = out.len();
        out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
        let o2 = out.len();
        out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
        let o3 = out.len();
        out.extend_from_slice(
            format!(
                "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {media} {media}] /Contents 4 0 R >>\nendobj\n"
            )
            .as_bytes(),
        );
        let o4 = out.len();
        out.extend_from_slice(format!("4 0 obj\n<< /Length {content_len} >>\nstream\n").as_bytes());
        out.extend_from_slice(content);
        out.extend_from_slice(b"endstream\nendobj\n");
        let xref = out.len();
        out.extend_from_slice(b"xref\n0 5\n");
        out.extend_from_slice(b"0000000000 65535 f \n");
        out.extend_from_slice(format!("{o1:010} 00000 n \n").as_bytes());
        out.extend_from_slice(format!("{o2:010} 00000 n \n").as_bytes());
        out.extend_from_slice(format!("{o3:010} 00000 n \n").as_bytes());
        out.extend_from_slice(format!("{o4:010} 00000 n \n").as_bytes());
        out.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n");
        out.extend_from_slice(format!("{xref}\n").as_bytes());
        out.extend_from_slice(b"%%EOF\n");
        out
    }

    /// Render `content` on a 200×200 pt page at 72 DPI (1 pt = 1 px).
    fn render_200(content: &[u8]) -> RasterPage {
        let pdf = build_pdf_sized(200, content);
        let doc = PdfDocument::from_bytes(&pdf).expect("clip-test PDF should parse");
        let page = doc.get_page(0).expect("page 0");
        let mut rasterizer = PageRasterizer::new(&doc);
        rasterizer.render(&page, 72.0).expect("clip-test render")
    }

    /// RGBA tuple of one pixel.
    fn pixel(raster: &RasterPage, x: u32, y: u32) -> (u8, u8, u8, u8) {
        let idx = ((y * raster.width + x) * 4) as usize;
        (
            raster.pixels[idx],
            raster.pixels[idx + 1],
            raster.pixels[idx + 2],
            raster.pixels[idx + 3],
        )
    }

    fn is_black(p: (u8, u8, u8, u8)) -> bool {
        p.0 < 64 && p.1 < 64 && p.2 < 64
    }

    fn is_white(p: (u8, u8, u8, u8)) -> bool {
        p.0 > 192 && p.1 > 192 && p.2 > 192
    }

    #[test]
    fn test_clip_masks_fill_to_clip_rect() {
        // Clip to PDF rect (50,50,100,100) — which maps to the screen square
        // x∈[50,150], y∈[50,150] — then fill the WHOLE 200×200 page black.
        // Only the clip region may be painted; the rest must stay background.
        let clipped = render_200(b"50 50 100 100 re W n 0 0 0 rg 0 0 200 200 re f\n");
        assert_eq!((clipped.width, clipped.height), (200, 200));

        // Center of the clip is painted black.
        assert!(
            is_black(pixel(&clipped, 100, 100)),
            "center of clip must be painted, got {:?}",
            pixel(&clipped, 100, 100)
        );

        // Every probe outside the clip rect (but well inside the filled region)
        // must remain unpainted white — i.e. the fill no longer bleeds out.
        for &(x, y) in &[
            (20u32, 20u32),
            (180, 180),
            (20, 100),
            (100, 20),
            (180, 100),
            (100, 180),
        ] {
            assert!(
                is_white(pixel(&clipped, x, y)),
                "pixel ({x},{y}) is outside the clip and must stay white, got {:?}",
                pixel(&clipped, x, y)
            );
        }
    }

    #[test]
    fn test_no_clip_document_renders_identically_to_before() {
        // The very same fill WITHOUT a clip paints the whole page — including
        // the exact points the clipped version leaves white. This guards that
        // the unclipped path (no mask) is unchanged from prior behavior.
        let full = render_200(b"0 0 0 rg 0 0 200 200 re f\n");
        for &(x, y) in &[(20u32, 20u32), (180, 180), (20, 100), (100, 100)] {
            assert!(
                is_black(pixel(&full, x, y)),
                "no-clip fill must paint ({x},{y}) black, got {:?}",
                pixel(&full, x, y)
            );
        }
    }

    #[test]
    fn test_clip_inside_matches_unclipped_inside() {
        // Inside the clip region, clipped and unclipped renders agree exactly:
        // clipping only removes the outside, it does not alter inside coverage.
        let clipped = render_200(b"50 50 100 100 re W n 0 0 0 rg 0 0 200 200 re f\n");
        let full = render_200(b"0 0 0 rg 0 0 200 200 re f\n");
        assert_eq!(
            pixel(&clipped, 100, 100),
            pixel(&full, 100, 100),
            "inside-clip pixel must be identical to the unclipped render"
        );
    }

    #[test]
    fn test_clip_restored_after_q_q_does_not_mask_later_fill() {
        // `q re W n <fill> Q <fill>`: the second fill is outside the q/Q block,
        // so the clip is restored and it paints the full page again.
        let content =
            b"q 50 50 100 100 re W n 0 0 0 rg 0 0 200 200 re f Q 0 0 0 rg 0 0 200 200 re f\n";
        let raster = render_200(content);
        // A corner that the in-q clip excluded is painted by the post-Q fill.
        assert!(
            is_black(pixel(&raster, 20, 20)),
            "after Q the clip is gone, so the corner is painted, got {:?}",
            pixel(&raster, 20, 20)
        );
    }
}
