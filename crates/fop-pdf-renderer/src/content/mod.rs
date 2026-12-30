//! PDF content stream interpreter
//!
//! Tokenizes a PDF content stream and interprets operators,
//! producing drawing commands for the rasterizer.

mod color;
mod forms;
mod patterns;
mod tokenizer;

pub use crate::graphics::{ClipPath, ClipState, Color, LineCap, LineJoin, Matrix};
pub use crate::image::DecodedImage;
pub use crate::paint::{Effects, Gradient, MaskKind, Shader, SoftMask, Tile};
pub use color::ColorSpace;
pub(crate) use forms::MAX_FORM_DEPTH;
pub(crate) use tokenizer::{Operation, Token, Tokenizer};

use crate::diagnostics::{printable, Diagnostics};
use crate::error::{PdfRenderError, Result};
use crate::font::FontCache;
use crate::graphics::{CurrentPath, GraphicsStateStack, PathSegment};
use crate::parser::{PdfDictionary, PdfDocument, PdfObject};
use crate::text::{decode_string_to_cids, PositionedGlyph};
use std::collections::HashMap;
use std::sync::Arc;

/// Pixels of all images of a page together, as a multiple of the limit for one
const MAX_IMAGE_PIXELS_FACTOR: u64 = 10;

/// Longest dash array. It is copied with every graphics state; PostScript allows
/// 11 elements.
const MAX_DASH_LENGTHS: usize = 256;

// ---------------------------------------------------------------------------
// DrawCommand — output of the interpreter
// ---------------------------------------------------------------------------

/// A drawing command produced by interpreting the content stream.
///
/// Every paintable command carries the [`ClipState`] that was active in the
/// graphics state at the moment it was emitted. Because the interpreter fully
/// resolves `q`/`Q` (and therefore the clip stack) while producing this flat
/// command list, the clip must travel with each command — exactly like the
/// already-resolved color and CTM-transformed path do.
#[derive(Debug)]
pub enum DrawCommand {
    /// Fill a path with the given color
    FillPath {
        path: tiny_skia::Path,
        /// The colour; with a shader, only its opacity counts
        color: Color,
        /// A pattern in place of the colour
        shader: Option<Shader>,
        fill_rule: FillRule,
        effects: Effects,
        /// Clipping region active when this fill was emitted.
        clip: ClipState,
    },
    /// Stroke a path
    StrokePath {
        path: tiny_skia::Path,
        /// The colour; with a shader, only its opacity counts
        color: Color,
        /// A pattern in place of the colour
        shader: Option<Shader>,
        effects: Effects,
        /// Line width in user space; 0 is the thinnest visible line
        width: f32,
        cap: LineCap,
        join: LineJoin,
        miter_limit: f32,
        /// Dash lengths and phase in user space; no lengths for a solid line
        dash: (Vec<f32>, f32),
        /// Maps user space, in which the width is measured, to screen space
        transform: Matrix,
        /// Clipping region active when this stroke was emitted.
        clip: ClipState,
    },
    /// Render a glyph
    DrawGlyph {
        glyph: PositionedGlyph,
        /// A pattern in place of the colour of the glyph
        shader: Option<Shader>,
        effects: Effects,
        /// Clipping region active when this glyph was emitted.
        clip: ClipState,
    },
    /// Render an image
    DrawImage {
        image: Arc<DecodedImage>,
        /// Maps the unit square, with the first image row at the top (y = 1),
        /// to screen space
        transform: Matrix,
        opacity: f32,
        effects: Effects,
        /// Clipping region active when this image was emitted.
        clip: ClipState,
    },
    /// Begin a layer: what follows is painted into it, up to the end of the group or mask
    BeginGroup {
        /// Left, upper, right and lower edge of what can be seen of it, in screen space
        bounds: [f32; 4],
        /// Clipping region that the finished group will be painted in
        clip: ClipState,
    },
    /// Paint the finished layer
    EndGroup {
        opacity: f32,
        effects: Effects,
        clip: ClipState,
    },
    /// Turn the finished layer into a soft mask
    EndMask { mask: Arc<SoftMask>, kind: MaskKind },
    /// Begin the cell of a pattern: what follows is painted into it, in coordinates of its
    /// own
    BeginTile {
        /// Width and height of the cell
        size: (f32, f32),
        /// Maps the cell to screen space
        matrix: Matrix,
    },
    /// The cell is complete
    EndTile { tile: Arc<Tile> },
}

#[derive(Debug, Clone, Copy)]
pub enum FillRule {
    NonZero,
    EvenOdd,
}

/// Receives the draw commands; an error stops the interpreter.
type Sink<'s> = dyn FnMut(DrawCommand) -> Result<()> + 's;

// ---------------------------------------------------------------------------
// Interpreter
// ---------------------------------------------------------------------------

/// Interprets a PDF content stream, producing draw commands
pub struct ContentInterpreter<'a> {
    doc: &'a PdfDocument,
    resources: &'a PdfDictionary,
    diagnostics: &'a Diagnostics,
    gs_stack: GraphicsStateStack,
    path: CurrentPath,
    /// Pending clip request set by `W`/`W*`. Per PDF spec §8.5.4 the current
    /// path becomes part of the clip only *after* the next path-painting
    /// operator runs; `Some(even_odd)` records the requested fill rule until
    /// then. `None` means no clip is pending.
    pending_clip: Option<bool>,
    fonts: FontCache,
    /// Decoded images by the address of their dictionary; `None` for one that cannot be used
    images: HashMap<usize, Option<Arc<DecodedImage>>>,
    /// Decoded content of forms, by the address of their dictionary
    forms: HashMap<usize, Arc<Vec<u8>>>,
    /// Bytes of all forms decoded so far
    form_bytes: usize,
    /// The forms and patterns whose content is being interpreted
    open_forms: Vec<usize>,
    /// The matrix with which the current content stream began
    base: Matrix,
    /// Whether the content belongs to a group that is not isolated
    in_open_group: bool,
    /// Pixels in `images`
    cached_pixels: u64,
    /// Pixels of all images decoded so far
    decoded_pixels: u64,
    /// Operators and glyphs still allowed
    operations_left: u64,
    /// Nesting depth of `BX`/`EX`, within which unknown operators are allowed
    compatibility_depth: usize,
    /// Page height for Y-flip (PDF Y=0 is bottom, screen Y=0 is top)
    pub page_height: f32,
}

impl<'a> ContentInterpreter<'a> {
    pub fn new(
        doc: &'a PdfDocument,
        resources: &'a PdfDictionary,
        page_height: f32,
        diagnostics: &'a Diagnostics,
    ) -> Self {
        report_default_spaces(doc, resources, diagnostics);
        Self {
            doc,
            resources,
            diagnostics,
            gs_stack: GraphicsStateStack::default(),
            path: CurrentPath::default(),
            pending_clip: None,
            fonts: FontCache::default(),
            images: HashMap::new(),
            forms: HashMap::new(),
            form_bytes: 0,
            open_forms: Vec::new(),
            base: Matrix::identity(),
            in_open_group: false,
            cached_pixels: 0,
            decoded_pixels: 0,
            operations_left: doc.limits().max_operators,
            compatibility_depth: 0,
            page_height,
        }
    }

    /// Set the mapping from default user space to a page whose lower-left
    /// corner is the origin, with Y pointing up
    pub fn with_base_matrix(mut self, matrix: Matrix) -> Self {
        self.gs_stack.current_mut().ctm = matrix;
        self.base = matrix;
        self
    }

    /// Interpret the content stream, returning draw commands
    pub fn interpret(&mut self, content: &[u8]) -> Result<Vec<DrawCommand>> {
        let mut commands = Vec::new();
        self.interpret_into(content, &mut |command| {
            commands.push(command);
            Ok(())
        })?;
        Ok(commands)
    }

    /// Interpret the content stream, passing each draw command to `sink`
    pub fn interpret_into(&mut self, content: &[u8], sink: &mut Sink<'_>) -> Result<()> {
        let mut tokenizer = Tokenizer::new(content);
        while let Some(operation) = tokenizer.next_operation() {
            self.count_operation()?;
            if !operation.has_valid_operands() {
                self.diagnostics.malformed(format!(
                    "operator {} is ignored: its operands are missing or invalid",
                    printable(&operation.operator)
                ));
                continue;
            }
            self.execute_operation(&operation, sink)?;
        }
        tokenizer.report_problems(self.diagnostics);
        if self.gs_stack.depth() > 0 {
            self.diagnostics
                .malformed("the content stream has more q than Q operators");
        }
        Ok(())
    }

    fn count_operation(&mut self) -> Result<()> {
        self.count_operations(1)
    }

    fn count_operations(&mut self, count: u64) -> Result<()> {
        self.operations_left = self.operations_left.checked_sub(count).ok_or_else(|| {
            PdfRenderError::LimitExceeded(format!(
                "a page has more than {} operators and glyphs",
                self.doc.limits().max_operators
            ))
        })?;
        Ok(())
    }

    fn execute_operation(&mut self, operation: &Operation, sink: &mut Sink<'_>) -> Result<()> {
        let op = operation.operator.as_str();
        match op {
            // --------------- Graphics state ---------------
            "q" => {
                let limit = self.doc.limits().max_graphics_state_depth;
                if self.gs_stack.depth() >= limit {
                    return Err(PdfRenderError::LimitExceeded(format!(
                        "q operators are nested deeper than {limit}"
                    )));
                }
                self.gs_stack.push();
            }
            "Q" => {
                if !self.gs_stack.pop() {
                    self.diagnostics.malformed("Q without a matching q");
                }
            }
            "cm" => self.gs_stack.concat_ctm(matrix(operation)),
            "w" => {
                let [width] = operation.numbers();
                self.gs_stack.current_mut().line_width = width.abs();
            }
            "J" => {
                let [style] = operation.numbers();
                self.set_line_cap(style);
            }
            "j" => {
                let [style] = operation.numbers();
                self.set_line_join(style);
            }
            "M" => {
                let [limit] = operation.numbers();
                self.gs_stack.current_mut().miter_limit = limit;
            }
            "d" => {
                let [phase] = operation.numbers();
                let lengths = operation
                    .array()
                    .iter()
                    .take(MAX_DASH_LENGTHS + 1)
                    .map(|token| match token {
                        Token::Number(length) => Some(*length as f32),
                        _ => None,
                    });
                self.set_dash(lengths.collect(), phase);
            }
            // Rendering intent and flatness only fine-tune the output.
            "ri" | "i" => {}
            "gs" => self.apply_ext_gstate(operation.name(), sink)?,

            // --------------- Color ---------------
            "g" | "rg" | "k" | "G" | "RG" | "K" => {
                let space = match op {
                    "g" | "G" => ColorSpace::Gray,
                    "rg" | "RG" => ColorSpace::Rgb,
                    _ => ColorSpace::Cmyk,
                };
                self.set_color_space(op.starts_with(char::is_uppercase), space);
                self.set_color(op.starts_with(char::is_uppercase), operation, sink)?;
            }
            "cs" | "CS" => {
                let space = ColorSpace::from_name(
                    self.doc.objects(),
                    self.resources,
                    operation.name(),
                    self.diagnostics,
                );
                self.set_color_space(op == "CS", space);
            }
            "sc" | "scn" => self.set_color(false, operation, sink)?,
            "SC" | "SCN" => self.set_color(true, operation, sink)?,

            // --------------- Path construction ---------------
            "m" => {
                let [x, y] = operation.numbers();
                let (x, y) = self.to_screen(x, y);
                self.path.move_to(x, y);
            }
            "re" => {
                // Corners in the order of §8.5.2.1: the direction matters for
                // the nonzero winding rule.
                let [x, y, w, h] = operation.numbers();
                let (sx, sy) = self.to_screen(x, y);
                self.path.move_to(sx, sy);
                for (x, y) in [(x + w, y), (x + w, y + h), (x, y + h)] {
                    let (x, y) = self.to_screen(x, y);
                    self.path.line_to(x, y);
                }
                self.path.close();
            }
            "l" | "c" | "v" | "y" | "h" if self.path.is_empty() => {
                self.diagnostics
                    .malformed("a path segment has no current point; it is ignored");
            }
            "l" => {
                let [x, y] = operation.numbers();
                let (x, y) = self.to_screen(x, y);
                self.path.line_to(x, y);
            }
            "c" | "v" | "y" => {
                let current = (self.path.current_x, self.path.current_y);
                let [x1, y1, x2, y2, x3, y3] = operation.numbers();
                let end = self.to_screen(x3, y3);
                // `v` and `y` have four operands, the last ones here. `v` starts
                // with the current point, `y` ends with a double end point.
                let (first, second) = match op {
                    "c" => (self.to_screen(x1, y1), self.to_screen(x2, y2)),
                    "v" => (current, self.to_screen(x2, y2)),
                    _ => (self.to_screen(x2, y2), end),
                };
                self.path
                    .curve_to(first.0, first.1, second.0, second.1, end.0, end.1);
            }
            "h" => self.path.close(),

            // --------------- Path painting ---------------
            "S" => self.paint_path(None, true, sink)?,
            "s" => {
                self.path.close();
                self.paint_path(None, true, sink)?;
            }
            "f" | "F" => self.paint_path(Some(FillRule::NonZero), false, sink)?,
            "f*" => self.paint_path(Some(FillRule::EvenOdd), false, sink)?,
            "B" => self.paint_path(Some(FillRule::NonZero), true, sink)?,
            "B*" => self.paint_path(Some(FillRule::EvenOdd), true, sink)?,
            "b" => {
                self.path.close();
                self.paint_path(Some(FillRule::NonZero), true, sink)?;
            }
            "b*" => {
                self.path.close();
                self.paint_path(Some(FillRule::EvenOdd), true, sink)?;
            }
            "n" => self.paint_path(None, false, sink)?,
            "W" => {
                // Mark the current path as a nonzero-winding clip; it takes
                // effect after the following path-painting operator.
                self.pending_clip = Some(false);
            }
            "W*" => {
                // Mark the current path as an even-odd clip.
                self.pending_clip = Some(true);
            }

            // --------------- Text ---------------
            "BT" => self.gs_stack.current_mut().text.begin_text(),
            "ET" => {}
            "Tf" => {
                let [size] = operation.numbers();
                self.set_font(operation.name(), size)?;
            }
            "Tc" | "Tw" | "Tz" | "TL" | "Ts" | "Tr" => {
                let [value] = operation.numbers();
                let text = &mut self.gs_stack.current_mut().text;
                match op {
                    "Tc" => text.char_spacing = value,
                    "Tw" => text.word_spacing = value,
                    "Tz" => text.horiz_scale = value,
                    "TL" => text.leading = value,
                    "Ts" => text.text_rise = value,
                    _ => text.rendering_mode = value as u8,
                }
            }
            "Td" => {
                let [tx, ty] = operation.numbers();
                self.gs_stack.current_mut().text.td(tx, ty);
            }
            "TD" => {
                let [tx, ty] = operation.numbers();
                self.gs_stack.current_mut().text.capital_td(tx, ty);
            }
            "Tm" => {
                let Matrix { a, b, c, d, e, f } = matrix(operation);
                self.gs_stack.current_mut().text.tm(a, b, c, d, e, f);
            }
            "T*" => self.gs_stack.current_mut().text.t_star(),
            "Tj" => self.show_string(operation.string(), sink)?,
            "TJ" => {
                for item in operation.array() {
                    match item {
                        Token::StringBytes(bytes) => self.show_string(bytes, sink)?,
                        Token::Number(adjustment) => {
                            let text = &mut self.gs_stack.current_mut().text;
                            text.adjust(*adjustment as f32);
                        }
                        _ => self
                            .diagnostics
                            .malformed("a TJ array contains other than strings and numbers"),
                    }
                }
            }
            "'" => {
                self.gs_stack.current_mut().text.t_star();
                self.show_string(operation.string(), sink)?;
            }
            "\"" => {
                let text = &mut self.gs_stack.current_mut().text;
                if let [Token::Number(word), Token::Number(character), _] =
                    operation.operands[operation.operands.len() - 3..]
                {
                    text.word_spacing = word as f32;
                    text.char_spacing = character as f32;
                }
                text.t_star();
                self.show_string(operation.string(), sink)?;
            }
            "d0" | "d1" => self
                .diagnostics
                .malformed("a Type 3 glyph operator occurs in page content"),

            // --------------- XObjects, images, shadings ---------------
            "Do" => self.draw_xobject(operation.name(), sink)?,
            "ID" => self.diagnostics.unsupported("inline images are not drawn"),
            "BI" | "EI" => {}
            "sh" => self.paint_shading(operation.name(), sink)?,

            // --------------- Marked content ---------------
            "BDC" => {
                if operation.name() == "OC" {
                    self.diagnostics.unsupported(
                        "optional content is always drawn, even if the document hides it",
                    );
                }
            }
            "BMC" | "EMC" | "MP" | "DP" => {}

            // --------------- Compatibility ---------------
            "BX" => self.compatibility_depth += 1,
            "EX" => self.compatibility_depth = self.compatibility_depth.saturating_sub(1),
            _ if self.compatibility_depth > 0 => {}
            _ => self
                .diagnostics
                .malformed(format!("unknown operator {}", printable(op))),
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Graphics state
    // -----------------------------------------------------------------------

    fn set_line_cap(&mut self, style: f32) {
        self.gs_stack.current_mut().line_cap = match style as i32 {
            0 => LineCap::Butt,
            1 => LineCap::Round,
            2 => LineCap::Square,
            _ => return self.diagnostics.malformed("invalid line cap style"),
        };
    }

    fn set_line_join(&mut self, style: f32) {
        self.gs_stack.current_mut().line_join = match style as i32 {
            0 => LineJoin::Miter,
            1 => LineJoin::Round,
            2 => LineJoin::Bevel,
            _ => return self.diagnostics.malformed("invalid line join style"),
        };
    }

    /// Set the dash pattern (§8.4.3.6); `None` if a length is not a number
    fn set_dash(&mut self, lengths: Option<Vec<f32>>, phase: f32) {
        let lengths = lengths
            .filter(|lengths| lengths.len() <= MAX_DASH_LENGTHS)
            .filter(|lengths| lengths.iter().all(|&length| length >= 0.0))
            .filter(|lengths| lengths.is_empty() || lengths.iter().sum::<f32>() > 0.0);
        if lengths.is_none() {
            self.diagnostics
                .malformed("invalid dash pattern; lines are drawn solid");
        }
        self.gs_stack.current_mut().dash_pattern = (lengths.unwrap_or_default(), phase);
    }

    /// Apply a graphics state parameter dictionary (§8.4.5)
    fn apply_ext_gstate(&mut self, name: &str, sink: &mut Sink<'_>) -> Result<()> {
        let doc: &'a PdfDocument = self.doc;
        let objects = doc.objects();
        let Some(dict) = objects
            .dict(self.resources, "ExtGState")
            .and_then(|states| objects.dict(states, name))
        else {
            self.diagnostics.malformed(format!(
                "graphics state {} is not in the resources",
                printable(name)
            ));
            return Ok(());
        };
        self.count_operations(dict.0.len() as u64)?;
        let mut keys: Vec<&str> = dict.0.keys().map(String::as_str).collect();
        keys.sort_unstable();
        for key in keys {
            let Some(value) = objects.get(dict, key) else {
                continue;
            };
            let number = value.as_real().map(|value| value as f32);
            match (key, number) {
                ("ca", Some(alpha)) => {
                    self.gs_stack.current_mut().fill_alpha = alpha.clamp(0.0, 1.0);
                }
                ("CA", Some(alpha)) => {
                    self.gs_stack.current_mut().stroke_alpha = alpha.clamp(0.0, 1.0);
                }
                ("LW", Some(width)) => self.gs_stack.current_mut().line_width = width.abs(),
                ("LC", Some(style)) => self.set_line_cap(style),
                ("LJ", Some(style)) => self.set_line_join(style),
                ("ML", Some(limit)) => self.gs_stack.current_mut().miter_limit = limit,
                ("D", _) => {
                    let lengths = value
                        .as_array()
                        .and_then(|dash| objects.resolve(dash.first()?)?.as_array())
                        .and_then(|lengths| {
                            let number = |l| objects.resolve(l).and_then(PdfObject::as_real);
                            lengths
                                .iter()
                                .take(MAX_DASH_LENGTHS + 1)
                                .map(|l| number(l).map(|l| l as f32))
                                .collect()
                        });
                    let phase = value
                        .as_array()
                        .and_then(|dash| objects.resolve(dash.get(1)?)?.as_real())
                        .unwrap_or(0.0);
                    self.set_dash(lengths, phase as f32);
                }
                ("BM", _) => self.set_blend_mode(value),
                ("SMask", _) => self.set_soft_mask(value, sink)?,
                ("AIS", _) if matches!(value, PdfObject::Boolean(true)) => self
                    .diagnostics
                    .unsupported("the opacities of a graphics state are not taken as shapes"),
                ("OP" | "op", _) if matches!(value, PdfObject::Boolean(false)) => {}
                // These have no effect on their own, or only fine-tune output.
                ("Type" | "OPM" | "RI" | "FL" | "SM" | "SA" | "AIS" | "TK", _) => {}
                _ => self.diagnostics.unsupported(format!(
                    "graphics state parameter {} is ignored",
                    printable(key)
                )),
            }
        }
        Ok(())
    }

    fn set_color_space(&mut self, stroke: bool, space: ColorSpace) {
        let state = self.gs_stack.current_mut();
        // 8.7.2: the first pattern after `cs` is one that paints nothing.
        let color = match space {
            ColorSpace::Pattern => Color::BLACK.with_alpha(0.0),
            _ => Color::BLACK,
        };
        if stroke {
            (state.stroke_space, state.stroke_color) = (space, color);
            state.stroke_shader = None;
        } else {
            (state.fill_space, state.fill_color) = (space, color);
            state.fill_shader = None;
        }
    }

    fn set_color(
        &mut self,
        stroke: bool,
        operation: &Operation,
        sink: &mut Sink<'_>,
    ) -> Result<()> {
        let state = self.gs_stack.current();
        let space = if stroke {
            state.stroke_space
        } else {
            state.fill_space
        };
        if space == ColorSpace::Pattern {
            let shader = self.load_pattern(operation.name(), sink)?;
            let state = self.gs_stack.current_mut();
            // A pattern that cannot be used was reported; nothing is painted with it.
            let color = Color::BLACK.with_alpha(if shader.is_some() { 1.0 } else { 0.0 });
            if stroke {
                (state.stroke_shader, state.stroke_color) = (shader, color);
            } else {
                (state.fill_shader, state.fill_color) = (shader, color);
            }
            return Ok(());
        }
        let state = self.gs_stack.current_mut();
        match space.color(&operation.operands) {
            Some(color) if stroke => state.stroke_color = color,
            Some(color) => state.fill_color = color,
            // This was reported when the colour space was selected.
            None if space == ColorSpace::Unsupported => {}
            None => self.diagnostics.malformed(format!(
                "operator {} is ignored: its operands do not fit the colour space",
                operation.operator
            )),
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Paths
    // -----------------------------------------------------------------------

    fn to_screen(&self, x: f32, y: f32) -> (f32, f32) {
        let ctm = &self.gs_stack.current().ctm;
        let (tx, ty) = ctm.transform_point(x, y);
        // Flip Y: PDF Y=0 is bottom, screen Y=0 is top
        (tx, self.page_height - ty)
    }

    fn build_path(&self) -> Option<tiny_skia::Path> {
        // The segments are already in screen space, see `to_screen`.
        let mut pb = tiny_skia::PathBuilder::new();
        for segment in &self.path.segments {
            match *segment {
                PathSegment::MoveTo(x, y) => pb.move_to(x, y),
                PathSegment::LineTo(x, y) => pb.line_to(x, y),
                PathSegment::CurveTo(x1, y1, x2, y2, x3, y3) => {
                    pb.cubic_to(x1, y1, x2, y2, x3, y3);
                }
                PathSegment::Close => pb.close(),
            }
        }
        pb.finish()
    }

    /// Finish the current path with a path-painting operator: paint it, apply
    /// any pending `W`/`W*` clip, then clear it. The clip takes effect *after*
    /// the paint, per PDF §8.5.4.
    fn paint_path(
        &mut self,
        fill: Option<FillRule>,
        stroke: bool,
        sink: &mut Sink<'_>,
    ) -> Result<()> {
        let path = self.build_path();
        if path.is_some() && (fill.is_some() || stroke) {
            self.check_blending();
        }
        if let Some(path) = &path {
            let state = self.gs_stack.current();
            if let Some(fill_rule) = fill {
                sink(DrawCommand::FillPath {
                    path: path.clone(),
                    color: state.fill_color.times_alpha(state.fill_alpha),
                    shader: state.fill_shader.clone(),
                    fill_rule,
                    effects: state.effects.clone(),
                    clip: state.clip.clone(),
                })?;
            }
            if stroke {
                sink(DrawCommand::StrokePath {
                    path: path.clone(),
                    color: state.stroke_color.times_alpha(state.stroke_alpha),
                    shader: state.stroke_shader.clone(),
                    effects: state.effects.clone(),
                    width: state.line_width,
                    cap: state.line_cap,
                    join: state.line_join,
                    miter_limit: state.miter_limit,
                    dash: state.dash_pattern.clone(),
                    transform: state.ctm.flip_y(self.page_height),
                    clip: state.clip.clone(),
                })?;
            }
        }
        let is_finite = |segment: &PathSegment| match *segment {
            PathSegment::MoveTo(x, y) | PathSegment::LineTo(x, y) => (x + y).is_finite(),
            PathSegment::CurveTo(a, b, c, d, e, f) => (a + b + c + d + e + f).is_finite(),
            _ => true,
        };
        if path.is_none() && !self.path.segments.iter().all(is_finite) {
            self.diagnostics
                .malformed("a path with excessive coordinates is not drawn");
        }
        if let Some(even_odd) = self.pending_clip.take() {
            if !self.path.is_empty() {
                // A path without extent clips everything.
                let path = path.or_else(empty_path);
                if let Some(path) = path {
                    let clip = &mut self.gs_stack.current_mut().clip;
                    clip.intersect(ClipPath { path, even_odd });
                }
            }
        }
        self.path.clear();
        Ok(())
    }

    // -----------------------------------------------------------------------
    // Text
    // -----------------------------------------------------------------------

    fn set_font(&mut self, name: &str, size: f32) -> Result<()> {
        let font = self
            .fonts
            .get(self.doc, self.resources, name, self.diagnostics)?;
        let text = &mut self.gs_stack.current_mut().text;
        text.font_name = name.to_string();
        text.font_size = size;
        text.font = font;
        Ok(())
    }

    fn show_string(&mut self, bytes: &[u8], sink: &mut Sink<'_>) -> Result<()> {
        let font = self.gs_stack.current().text.font.clone();
        let Some(font) = font else {
            // A missing resource was already reported by `Tf`.
            if self.gs_stack.current().text.font_name.is_empty() {
                self.diagnostics.malformed("text is shown without a font");
            }
            return Ok(());
        };
        let is_composite = font.is_composite();
        if is_composite && !bytes.len().is_multiple_of(2) {
            self.diagnostics
                .malformed("a string in a composite font has an odd number of bytes");
        }
        let state = self.gs_stack.current();
        let mode = state.text.rendering_mode;
        let (color, shader) = match mode {
            1 | 5 => (
                state.stroke_color.times_alpha(state.stroke_alpha),
                state.stroke_shader.clone(),
            ),
            _ => (
                state.fill_color.times_alpha(state.fill_alpha),
                state.fill_shader.clone(),
            ),
        };
        let effects = state.effects.clone();
        // Mode 3 is invisible text, as under a scanned page.
        let is_painted = !matches!(mode, 3 | 7);
        if mode != 0 && mode != 3 {
            self.diagnostics.unsupported(format!(
                "text rendering mode {mode}; the text is only filled"
            ));
        }
        let ctm = state.ctm.flip_y(self.page_height);
        let clip = state.clip.clone();
        if is_painted {
            self.check_blending();
        }

        for cid in decode_string_to_cids(bytes, is_composite) {
            self.count_operation()?;
            let text = &mut self.gs_stack.current_mut().text;
            let advance_units = font.advance_width(cid);
            if font.lacks_metrics(cid) {
                self.diagnostics.font(format!(
                    "the width of a character in font {} is unknown; 0 is used",
                    printable(&font.base_font)
                ));
            }
            if is_painted {
                let matrix = text.glyph_matrix(&ctm);
                sink(DrawCommand::DrawGlyph {
                    glyph: PositionedGlyph {
                        x: matrix.e,
                        y: matrix.f,
                        font_size: matrix.c.hypot(matrix.d),
                        matrix,
                        character: u8::try_from(cid)
                            .ok()
                            .filter(|_| !is_composite)
                            .and_then(|code| font.encoded_char(code)),
                        text: font.text(cid),
                        cid,
                        font_name: text.font_name.clone(),
                        font: Some(Arc::clone(&font)),
                        advance: advance_units / 1000.0 * text.font_size,
                        color,
                    },
                    shader: shader.clone(),
                    effects: effects.clone(),
                    clip: clip.clone(),
                })?;
            }
            // Word spacing applies to the single-byte code 32 only (§9.3.3).
            text.advance(advance_units, !is_composite && cid == 32);
        }
        Ok(())
    }

    // -----------------------------------------------------------------------
    // XObjects
    // -----------------------------------------------------------------------

    fn draw_xobject(&mut self, name: &str, sink: &mut Sink<'_>) -> Result<()> {
        let doc: &'a PdfDocument = self.doc;
        let shown_name = printable(name);
        let Some((dict, data)) = doc.get_xobject(self.resources, name) else {
            self.diagnostics
                .malformed(format!("XObject {shown_name} is not in the resources"));
            return Ok(());
        };
        match doc.objects().name(dict, "Subtype") {
            Some("Image") => {}
            Some("Form") => return self.draw_form(&shown_name, dict, data, sink),
            _ => {
                self.diagnostics
                    .malformed(format!("XObject {shown_name} has an unknown type"));
                return Ok(());
            }
        }
        let key = std::ptr::from_ref(dict) as usize;
        let image = match self.images.get(&key) {
            Some(image) => image.clone(),
            None => self.load_image(key, &shown_name, dict, data)?,
        };
        if let Some(image) = image {
            self.check_blending();
            let state = self.gs_stack.current();
            sink(DrawCommand::DrawImage {
                image,
                transform: state.ctm.flip_y(self.page_height),
                opacity: state.fill_alpha,
                effects: state.effects.clone(),
                clip: state.clip.clone(),
            })?;
        }
        Ok(())
    }

    /// Decode an image XObject. `None`, with a report, if it cannot be drawn.
    fn load_image(
        &mut self,
        key: usize,
        shown_name: &str,
        dict: &PdfDictionary,
        data: &[u8],
    ) -> Result<Option<Arc<DecodedImage>>> {
        if self.doc.objects().get(dict, "OC").is_some() {
            self.diagnostics
                .unsupported("optional content is always drawn, even if the document hides it");
        }
        let limit = self.doc.limits().max_image_pixels;
        let mut work = 0;
        let result = DecodedImage::from_xobject(self.doc, dict, data, self.diagnostics, &mut work);
        // An image with few pixels can have a lot of data.
        self.decoded_pixels += work as u64 / 4;
        let image = match result {
            Ok(image) => {
                self.decoded_pixels += image.pixel_count();
                Some(Arc::new(image))
            }
            Err(e) => {
                // The size is unknown, but decoding may have been as expensive
                // as for a large image.
                self.decoded_pixels += limit / 16;
                self.diagnostics
                    .image(format!("image {shown_name} is not drawn: {e}"));
                None
            }
        };
        if self.decoded_pixels > limit.saturating_mul(MAX_IMAGE_PIXELS_FACTOR) {
            return Err(PdfRenderError::LimitExceeded(
                "the images of a page have too many pixels".to_string(),
            ));
        }
        // Do not let many large images fill the memory.
        let pixels = image.as_ref().map_or(0, |image| image.pixel_count());
        if self.cached_pixels + pixels <= limit {
            self.cached_pixels += pixels;
            self.images.insert(key, image.clone());
        }
        Ok(image)
    }
}

/// 8.6.5.6: these take the place of the device colour spaces in the content that has the
/// resources.
fn report_default_spaces(doc: &PdfDocument, resources: &PdfDictionary, diagnostics: &Diagnostics) {
    let Some(spaces) = doc.objects().dict(resources, "ColorSpace") else {
        return;
    };
    for name in ["DefaultGray", "DefaultRGB", "DefaultCMYK"] {
        if spaces.get(name).is_some() {
            diagnostics.unsupported(format!("colour space {name} is ignored"));
        }
    }
}

/// The six operands of `cm` or `Tm`
fn matrix(operation: &Operation) -> Matrix {
    let [a, b, c, d, e, f] = operation.numbers();
    Matrix { a, b, c, d, e, f }
}

/// A path that covers nothing
fn empty_path() -> Option<tiny_skia::Path> {
    let rect = tiny_skia::Rect::from_xywh(0.0, 0.0, 0.0, 0.0)?;
    Some(tiny_skia::PathBuilder::from_rect(rect))
}

#[cfg(test)]
mod tests;
