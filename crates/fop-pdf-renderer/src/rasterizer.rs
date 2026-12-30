//! PDF page rasterizer
//!
//! Converts draw commands from the content interpreter into a pixel image
//! using tiny-skia for 2D rendering, including the outlines of glyphs.

mod layers;

use crate::cff::CffFace;
use crate::content::{ContentInterpreter, DrawCommand, Effects, FillRule, Shader};
use crate::diagnostics::{printable, Diagnostic, Diagnostics};
use crate::error::{PdfRenderError, Result};
use crate::face::{Face, InvalidGlyph};
use crate::font::LoadedFont;
use crate::geometry::{is_near_page, limit_to_page};
use crate::glyph::{self, GlyphCosts};
use crate::graphics::{ClipState, LineCap, LineJoin, Matrix};
use crate::image::DecodedImage;
use crate::paint::Memory;
use crate::parser::{PdfDocument, PdfPage};
use crate::text::PositionedGlyph;
use layers::{Brush, Target, PICTURE_COST};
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

/// Work that every painting operation costs, in pixels
const OPERATION_COST: f64 = 256.0;

/// Work for a path segment, wherever it is, in pixels
const SEGMENT_COST: f64 = 16.0;

/// Work for a byte of a CFF charstring, in pixels
const CHARSTRING_COST: f64 = 64.0;

/// Work for one dash, in pixels
const DASH_COST: f64 = 500.0;

/// Most dashes in one stroke; tiny-skia draws nothing beyond this
const MAX_DASHES: f64 = 1_000_000.0;

/// Rasterizes the pages of a PDF
pub struct PageRasterizer<'a> {
    doc: &'a PdfDocument,
    /// Contents of installed fonts, by path
    font_files: HashMap<std::path::PathBuf, Arc<Vec<u8>>>,
    pub without_system_fonts: bool,
}

impl<'a> PageRasterizer<'a> {
    pub fn new(doc: &'a PdfDocument) -> Self {
        Self {
            doc,
            font_files: HashMap::new(),
            without_system_fonts: false,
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

        let limits = self.doc.limits();
        let memory = Memory::new(pixels as u64 + limits.max_page_pixels.saturating_mul(2));
        let mut canvas = Canvas {
            target: Target::page(px_w as u32, px_h as u32, scale, &memory)?,
            outer: Vec::new(),
            memory,
            work_left: limits.max_painted_pixels as f64,
            fonts: HashMap::new(),
            font_files: &mut self.font_files,
            without_system_fonts: self.without_system_fonts,
            diagnostics: &diagnostics,
        };
        let mut interpreter =
            ContentInterpreter::new(self.doc, &page.resources, page_h_pt, &diagnostics)
                .with_base_matrix(base);
        let mut sink = |command| canvas.execute(command);
        interpreter.interpret_into(&page.content, &mut sink)?;
        interpreter.draw_annotations(self.doc.annotations(page.index), &mut sink)?;

        // ISO 32000-1, 11.4.7: the page is a group of its own, which is then painted on
        // white paper.
        let mut pixels = canvas.target.pixmap.data().to_vec();
        for pixel in pixels.chunks_exact_mut(4) {
            let light = 255 - pixel[3];
            pixel.iter_mut().for_each(|value| *value += light);
        }
        Ok(RasterPage {
            width: px_w as u32,
            height: px_h as u32,
            pixels,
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
    /// Keeps the font, whose address is its key, in memory
    _font: Arc<LoadedFont>,
    /// `None` if the glyphs cannot be drawn; this was reported
    outlines: Option<Outlines>,
    costs: GlyphCosts,
}

/// A font program that is ready for drawing
enum Program<'a> {
    Sfnt(Face<'a>),
    /// CFF without the tables around it
    Cff(CffFace<'a>),
}

impl<'a> Program<'a> {
    fn parse(outlines: &'a Outlines) -> Option<Self> {
        let bytes = outlines.bytes();
        match &outlines.data {
            FontData::Embedded(font) if font.is_bare_cff => {
                CffFace::parse(bytes, None).ok().map(Self::Cff)
            }
            _ => Face::parse(bytes, outlines.face_index).ok().map(Self::Sfnt),
        }
    }

    fn units_per_em(&self) -> u16 {
        match self {
            Self::Sfnt(face) => face.units_per_em(),
            Self::Cff(face) => face.units_per_em(),
        }
    }
}

/// The page being drawn
struct Canvas<'a> {
    /// What is painted into now
    target: Target,
    /// What is painted into after that, the page first
    outer: Vec<Target>,
    /// Pixels that further layers may have
    memory: Memory,
    /// Work still allowed, in pixels
    work_left: f64,
    /// By the address of the font
    fonts: HashMap<usize, FontState>,
    font_files: &'a mut HashMap<std::path::PathBuf, Arc<Vec<u8>>>,
    without_system_fonts: bool,
    diagnostics: &'a Diagnostics,
}

impl Canvas<'_> {
    fn execute(&mut self, command: DrawCommand) -> Result<()> {
        let screen_to_pixels = self.target.to_pixels;
        match command {
            DrawCommand::FillPath {
                path,
                color,
                shader,
                fill_rule,
                effects,
                clip,
            } => {
                let fill_rule = match fill_rule {
                    FillRule::NonZero => tiny_skia::FillRule::Winding,
                    FillRule::EvenOdd => tiny_skia::FillRule::EvenOdd,
                };
                let path = path.transform(screen_to_pixels);
                if let Some(brush) = self.brush(color, shader.as_ref(), &effects)? {
                    self.fill(path, &brush, fill_rule, &effects, &clip)?;
                }
            }

            DrawCommand::StrokePath {
                path,
                color,
                shader,
                effects,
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
                let to_pixels = to_screen.post_concat(screen_to_pixels);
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
                let Some(brush) = self.brush(color, shader.as_ref(), &effects)? else {
                    return Ok(());
                };
                if shader.is_some() || !is_near_page(&on_page, reach, self.page_size()) {
                    // Fill the outline of the stroke, which can be cut off. tiny-skia would
                    // also move a pattern together with the path.
                    stroke.width = width.max(1.0 / scale);
                    let dashed = match &stroke.dash {
                        Some(dash) => path.dash(dash, scale),
                        None => Some(path),
                    };
                    let outline = dashed
                        .and_then(|path| path.stroke(&stroke, scale))
                        .and_then(|path| path.transform(to_pixels));
                    let rule = tiny_skia::FillRule::Winding;
                    return self.fill(outline, &brush, rule, &effects, &clip);
                }
                self.spend_path(&on_page, reach, brush.pixel_cost)?;
                self.prepare_mask(&clip, &effects)?;
                let Target { pixmap, masks, .. } = &mut self.target;
                let mask = masks.active(&clip, &effects);
                pixmap.stroke_path(&path, &brush.paint, &stroke, to_pixels, mask);
            }

            DrawCommand::DrawGlyph {
                glyph,
                shader,
                effects,
                clip,
            } => self.draw_glyph(&glyph, shader.as_ref(), &effects, &clip)?,

            DrawCommand::DrawImage {
                image,
                transform,
                opacity,
                effects,
                clip,
            } => {
                let to_pixels = to_skia(&transform).post_concat(screen_to_pixels);
                self.draw_image(&image, to_pixels, opacity, &effects, &clip)?;
            }

            DrawCommand::BeginGroup { bounds, clip } => self.begin_group(bounds, &clip)?,
            DrawCommand::EndGroup {
                opacity,
                effects,
                clip,
            } => self.end_group(opacity, &effects, &clip)?,
            DrawCommand::EndMask { mask, kind } => self.end_mask(&mask, &kind)?,
            DrawCommand::BeginTile { size, matrix } => self.begin_tile(size, &matrix)?,
            DrawCommand::EndTile { tile } => self.end_tile(&tile)?,
        }
        Ok(())
    }

    fn page_size(&self) -> (u32, u32) {
        (self.target.pixmap.width(), self.target.pixmap.height())
    }

    /// Fill a path in pixel coordinates. `None` is a path without extent.
    fn fill(
        &mut self,
        path: Option<tiny_skia::Path>,
        brush: &Brush<'_>,
        fill_rule: tiny_skia::FillRule,
        effects: &Effects,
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
        self.spend_path(&path, 0.0, brush.pixel_cost)?;
        self.prepare_mask(clip, effects)?;
        let Target { pixmap, masks, .. } = &mut self.target;
        let mask = masks.active(clip, effects);
        let identity = tiny_skia::Transform::identity();
        pixmap.fill_path(&path, &brush.paint, fill_rule, identity, mask);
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
    fn spend_path(&mut self, path: &tiny_skia::Path, margin: f32, pixel_cost: f64) -> Result<()> {
        let bounds = path.bounds();
        let extent = |low: f32, high: f32, size: u32| {
            let size = size as f32;
            let low = (low - margin).clamp(0.0, size);
            f64::from((high + margin).clamp(low, size) - low) + 1.0
        };
        let width = extent(bounds.left(), bounds.right(), self.target.pixmap.width());
        let height = extent(bounds.top(), bounds.bottom(), self.target.pixmap.height());
        self.spend(width * height * pixel_cost + path.len() as f64 * (height + 16.0))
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
    // Text
    // -----------------------------------------------------------------------

    fn draw_glyph(
        &mut self,
        glyph: &PositionedGlyph,
        shader: Option<&Shader>,
        effects: &Effects,
        clip: &ClipState,
    ) -> Result<()> {
        self.spend(0.0)?;
        let Some(font) = &glyph.font else {
            return Ok(());
        };
        let key = Arc::as_ptr(font) as usize;
        if !self.fonts.contains_key(&key) {
            let state = FontState {
                _font: Arc::clone(font),
                outlines: self.find_outlines(font),
                costs: GlyphCosts::default(),
            };
            self.fonts.insert(key, state);
        }
        let Some(outlines) = self.fonts.get(&key).and_then(|font| font.outlines.clone()) else {
            return Ok(());
        };
        let Some(program) = Program::parse(&outlines) else {
            return Ok(());
        };
        let name = || printable(&font.base_font);

        let glyph_id = resolve_glyph_id(&program, font, glyph);
        if !font.is_composite() && font.is_guessed(glyph.cid) {
            self.diagnostics.unsupported(format!(
                "encoding of font {} beyond ASCII; characters may be wrong",
                name()
            ));
        }
        // A space without a glyph looks the same.
        if glyph_id == 0 && glyph.text.as_deref() != Some(" ") {
            self.diagnostics
                .font(format!("font {} has no glyph for a character", name()));
        }
        let outline = match &program {
            Program::Sfnt(face) if face.has_truetype_outlines() => {
                if matches!(outlines.data, FontData::Embedded(_)) {
                    let costs = self.fonts.get_mut(&key).map(|state| &mut state.costs);
                    let points = costs.and_then(|costs| costs.drawable_points(face, glyph_id));
                    let Some(points) = points else {
                        let what = match face.glyph(glyph_id) {
                            Ok(_) => "an invalid composite glyph",
                            Err(InvalidGlyph) => "a damaged glyph",
                        };
                        self.diagnostics.font(format!("font {} has {what}", name()));
                        return Ok(());
                    };
                    self.spend(points as f64 * SEGMENT_COST)?;
                }
                face.outline(glyph_id)
            }
            _ => {
                let outline = match &program {
                    Program::Sfnt(face) => face.cff_outline(glyph_id),
                    Program::Cff(face) => face.outline(glyph_id),
                };
                if let Ok(outline) = &outline {
                    self.spend(outline.work as f64 * CHARSTRING_COST)?;
                }
                outline.map(|outline| outline.path)
            }
        };
        let outline = match outline {
            Ok(Some(outline)) => outline,
            Ok(None) => return Ok(()), // e.g. space
            Err(InvalidGlyph) => {
                // As much effort as the largest glyph that is drawn
                self.spend(crate::cff::MAX_CHARSTRING_BYTES as f64 * CHARSTRING_COST)?;
                self.diagnostics
                    .font(format!("font {} has a damaged glyph", name()));
                return Ok(());
            }
        };
        // Design units (Y up) → em → screen (Y down) → pixels
        let em = 1.0 / f32::from(program.units_per_em());
        let to_pixels = to_skia(&glyph.matrix)
            .pre_scale(em, em)
            .post_concat(self.target.to_pixels);
        let path = outline.transform(to_pixels);
        let Some(brush) = self.brush(glyph.color, shader, effects)? else {
            return Ok(());
        };
        let rule = tiny_skia::FillRule::Winding;
        self.fill(path, &brush, rule, effects, clip)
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
        let substitute = if self.without_system_fonts || font.is_composite() {
            // Its glyph numbers mean nothing in another font.
            None
        } else {
            glyph::resolve_standard14_substitute(&font.base_font)
        };
        let Some(substitute) = substitute else {
            if self.without_system_fonts {
                self.diagnostics.font(format!(
                    "font {name} is not embedded, and installed fonts are not to be used; its \
                     text is not drawn"
                ));
                return None;
            }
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
        effects: &Effects,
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
            blend_mode: effects.blend,
            ..Default::default()
        };
        let rule = tiny_skia::FillRule::Winding;
        let brush = Brush {
            paint,
            pixel_cost: PICTURE_COST,
        };
        self.fill(unit_square, &brush, rule, effects, clip)
    }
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

/// Determine the number of the glyph to render for a positioned glyph. 0 is the
/// glyph for missing characters.
fn resolve_glyph_id(program: &Program<'_>, font: &LoadedFont, glyph: &PositionedGlyph) -> u16 {
    if font.is_composite() {
        // CID → GID via /CIDToGIDMap (or identity), or the charset of a CFF program
        let count = match program {
            Program::Sfnt(face) => face.glyph_count(),
            Program::Cff(face) => face.glyph_count(),
        };
        let gid = font.cid_to_gid.gid(glyph.cid);
        return if gid < count { gid } else { 0 };
    }
    let Program::Sfnt(face) = program else {
        return 0; // simple fonts of this kind are not loaded
    };
    if let Some(code) = font.standard14.and_then(|standard| {
        // The fonts of URW that stand in for Symbol and ZapfDingbats have the codes of
        // those fonts in place of Unicode.
        let known = standard.known_character()?;
        let code = u32::from(u8::try_from(glyph.cid).ok()?);
        let is_redefined = font.differences.contains_key(&(code as u8));
        (!is_redefined && face.glyph_index(known).is_none()).then_some(code)
    }) {
        let glyph = char::from_u32(code).and_then(|code| face.glyph_index(code));
        return glyph.unwrap_or(0);
    }
    // Simple font: character → glyph index (ISO 32000-1 §9.6.6.4)
    glyph
        .character
        .and_then(|character| face.glyph_index(character))
        .or_else(|| {
            // Not for a glyph name that /Differences gives but nobody knows
            let is_redefined =
                u8::try_from(glyph.cid).is_ok_and(|code| font.differences.contains_key(&code));
            (!is_redefined).then(|| face.symbolic_glyph_index(glyph.cid))?
        })
        .unwrap_or(0)
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests;
