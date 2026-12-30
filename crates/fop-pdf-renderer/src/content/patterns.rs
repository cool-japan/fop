//! Patterns and shadings (ISO 32000-1, 8.7)

use super::{
    ColorSpace, ContentInterpreter, DrawCommand, Effects, FillRule, Gradient, Matrix, Shader, Sink,
    Tile,
};
use crate::diagnostics::printable;
use crate::error::Result;
use crate::graphics::{ClipPath, Color, GraphicsState};
use crate::parser::{Objects, PdfDictionary, PdfDocument, PdfObject};
use std::sync::Arc;

/// How many colours stand for a function that is not linear
const SAMPLES: usize = 64;

/// Deepest nesting of functions in each other
const MAX_FUNCTION_DEPTH: usize = 8;

/// Most colours of a gradient
const MAX_STOPS: usize = 10_000;

/// The most that is painted by `sh` in one direction, in points
const FAR: f32 = 1.0e6;

impl<'a> ContentInterpreter<'a> {
    /// The pattern with this name. `None`, with a report, if it cannot be used.
    pub(super) fn load_pattern(
        &mut self,
        name: &str,
        sink: &mut Sink<'_>,
    ) -> Result<Option<Shader>> {
        let doc: &'a PdfDocument = self.doc;
        let objects = doc.objects();
        let shown_name = printable(name);
        let pattern = objects
            .dict(self.resources, "Pattern")
            .and_then(|patterns| objects.get(patterns, name));
        let Some(dict) = pattern.and_then(PdfObject::as_dict) else {
            self.diagnostics
                .malformed(format!("pattern {shown_name} is not in the resources"));
            return Ok(None);
        };
        let matrix = self.matrix_of(dict).unwrap_or(Matrix::identity());
        // 8.7.3.1: the coordinates of a pattern are those with which the content stream
        // began that uses it.
        let matrix = matrix.concat(&self.base);
        match (objects.integer(dict, "PatternType"), pattern) {
            (Some(1), Some(PdfObject::Stream(_, raw))) => {
                self.load_tile(&shown_name, dict, raw, matrix, sink)
            }
            (Some(2), _) => {
                if objects.get(dict, "ExtGState").is_some() {
                    self.diagnostics
                        .unsupported("the graphics state of a pattern is ignored");
                }
                let shading = objects.get(dict, "Shading").and_then(PdfObject::as_dict);
                let Some(shading) = shading else {
                    self.diagnostics
                        .malformed(format!("pattern {shown_name} has no shading"));
                    return Ok(None);
                };
                self.gradient(shading, matrix)
            }
            _ => {
                self.diagnostics
                    .malformed(format!("pattern {shown_name} has an unknown type"));
                Ok(None)
            }
        }
    }

    // -----------------------------------------------------------------------
    // Tiling patterns
    // -----------------------------------------------------------------------

    /// Paint one cell of a tiling pattern (8.7.3)
    fn load_tile(
        &mut self,
        name: &str,
        dict: &'a PdfDictionary,
        raw: &[u8],
        matrix: Matrix,
        sink: &mut Sink<'_>,
    ) -> Result<Option<Shader>> {
        let doc: &'a PdfDocument = self.doc;
        let objects = doc.objects();
        if objects.integer(dict, "PaintType") == Some(2) {
            self.diagnostics
                .unsupported("patterns without colours of their own are not painted");
            return Ok(None);
        }
        let step = |key| {
            let step = objects.real(dict, key)?.abs() as f32;
            (step.is_finite() && step > 0.0).then_some(step)
        };
        let edges = self.numbers_of(dict, "BBox");
        let (Some([x0, y0, x1, y1]), Some(width), Some(height)) =
            (edges, step("XStep"), step("YStep"))
        else {
            self.diagnostics
                .malformed(format!("pattern {name} has no usable cell"));
            return Ok(None);
        };
        let (left, right) = (x0.min(x1), x0.max(x1));
        let (lower, upper) = (y0.min(y1), y0.max(y1));
        // Numbers in the file are rounded.
        let is_wider = |size: f32, step: f32| size > step * 1.001 + 0.001;
        if is_wider(right - left, width) || is_wider(upper - lower, height) {
            self.diagnostics
                .unsupported("the cells of a pattern overlap; each is cut off at the next one");
        }
        let Some(content) = self.open_form(name, dict, raw)? else {
            return Ok(None);
        };
        // The cell reaches from the lower left corner of the box one step to the right and
        // one step up. Its own coordinates begin in its upper left corner and go down.
        let top = lower + height;
        let from_cell = Matrix {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: -1.0,
            e: left,
            f: top,
        };
        let to_screen = from_cell.concat(&matrix.flip_y(self.page_height));
        let mut state = GraphicsState {
            ctm: Matrix {
                e: -left,
                f: self.page_height - top,
                ..Matrix::identity()
            },
            ..GraphicsState::default()
        };
        let corners = [
            (0.0, top - upper),
            (right - left, top - upper),
            (right - left, top - lower),
            (0.0, top - lower),
        ];
        let mut path = tiny_skia::PathBuilder::new();
        path.move_to(corners[0].0, corners[0].1);
        for (x, y) in &corners[1..] {
            path.line_to(*x, *y);
        }
        path.close();
        if let Some(path) = path.finish() {
            let even_odd = false;
            state.clip.intersect(ClipPath { path, even_odd });
        }
        let resources = objects.dict(dict, "Resources").unwrap_or(self.resources);
        sink(DrawCommand::BeginTile {
            size: (width, height),
            matrix: to_screen,
        })?;
        self.run_stream(&content, resources, state, false, sink)?;
        self.open_forms.pop();
        let tile = Arc::new(Tile::default());
        sink(DrawCommand::EndTile {
            tile: Arc::clone(&tile),
        })?;
        Ok(Some(Shader::Tiles {
            tile,
            matrix: to_screen,
        }))
    }

    // -----------------------------------------------------------------------
    // Shadings
    // -----------------------------------------------------------------------

    /// Paint a shading everywhere within the clipping region (`sh`)
    pub(super) fn paint_shading(&mut self, name: &str, sink: &mut Sink<'_>) -> Result<()> {
        let doc: &'a PdfDocument = self.doc;
        let objects = doc.objects();
        let shading = objects
            .dict(self.resources, "Shading")
            .and_then(|shadings| objects.get(shadings, name)?.as_dict());
        let Some(shading) = shading else {
            self.diagnostics.malformed(format!(
                "shading {} is not in the resources",
                printable(name)
            ));
            return Ok(());
        };
        let everywhere = tiny_skia::Rect::from_ltrb(-FAR, -FAR, FAR, FAR);
        let shader = self.gradient(shading, self.gs_stack.current().ctm)?;
        let state = self.gs_stack.current();
        if let Some((shader, everywhere)) = shader.zip(everywhere) {
            self.check_blending();
            sink(DrawCommand::FillPath {
                path: tiny_skia::PathBuilder::from_rect(everywhere),
                color: Color::BLACK.with_alpha(state.fill_alpha),
                shader: Some(shader),
                fill_rule: FillRule::NonZero,
                effects: Effects::clone(&state.effects),
                clip: state.clip.clone(),
            })?;
        }
        Ok(())
    }

    /// An axial or radial shading (8.7.4.5.3 and 8.7.4.5.4). `matrix` leads from its
    /// coordinates to those of the page. `None`, with a report, if it cannot be painted.
    fn gradient(&mut self, dict: &PdfDictionary, matrix: Matrix) -> Result<Option<Shader>> {
        let objects = self.doc.objects();
        let malformed = |what: &str| self.diagnostics.malformed(format!("a shading {what}"));
        let kind = objects.integer(dict, "ShadingType");
        let ends = match kind {
            Some(2) => {
                let ends = self.numbers_of(dict, "Coords");
                ends.map(|[x0, y0, x1, y1]| ([x0, y0, 0.0], [x1, y1, 0.0]))
            }
            Some(3) => {
                let ends = self.numbers_of(dict, "Coords");
                ends.map(|[x0, y0, r0, x1, y1, r1]| ([x0, y0, r0], [x1, y1, r1]))
            }
            _ => {
                self.diagnostics
                    .unsupported("only axial and radial shadings are painted");
                return Ok(None);
            }
        };
        let Some((from, to)) = ends else {
            malformed("has no usable /Coords");
            return Ok(None);
        };
        let is_true = |value| matches!(objects.resolve(value), Some(PdfObject::Boolean(true)));
        let extends = objects.array(dict, "Extend").unwrap_or(&[]);
        if extends.len() != 2 || !extends.iter().all(is_true) {
            self.diagnostics
                .unsupported("a shading that ends is painted beyond its ends");
        }
        for key in ["BBox", "Background"] {
            if objects.get(dict, key).is_some() {
                self.diagnostics
                    .unsupported(format!("/{key} of a shading is ignored"));
            }
        }
        let space = objects.get(dict, "ColorSpace");
        let space = ColorSpace::from_definition(objects, space, self.diagnostics);
        let Some(components) = space.components() else {
            return Ok(None);
        };
        let domain = self.numbers_of(dict, "Domain").unwrap_or([0.0, 1.0]);
        let function = objects.get(dict, "Function");
        let functions = match function {
            Some(PdfObject::Array(functions)) => functions.as_slice(),
            Some(function) => std::slice::from_ref(function),
            None => {
                malformed("has no function");
                return Ok(None);
            }
        };
        let mut left = MAX_STOPS;
        let Some(functions) = functions
            .iter()
            .take(components)
            .map(|function| Function::read(objects, objects.resolve(function)?, 0, &mut left))
            .collect::<Option<Vec<_>>>()
        else {
            self.diagnostics
                .unsupported("a shading has a function that is not linear or exponential");
            return Ok(None);
        };
        let mut stops = Vec::new();
        for place in places(&functions, domain) {
            let at = |x: f64| {
                let values: Vec<f32> = functions
                    .iter()
                    .flat_map(|function| function.value(x, place.is_end))
                    .map(|value| value.clamp(0.0, 1.0) as f32)
                    .collect();
                space
                    .convert(&values)
                    .filter(|_| values.len() == components)
            };
            match at(place.x) {
                Some(color) => stops.push((place.offset, color)),
                None => {
                    malformed("has a function that does not fit its colour space");
                    return Ok(None);
                }
            }
        }
        self.count_operations(stops.len() as u64)?;
        Ok(Some(Shader::Gradient(Arc::new(Gradient {
            from,
            to,
            is_radial: kind == Some(3),
            stops,
            matrix: matrix.flip_y(self.page_height),
        }))))
    }
}

// ---------------------------------------------------------------------------
// Functions
// ---------------------------------------------------------------------------

/// A function of one number (ISO 32000-1, 7.10)
enum Function {
    /// Type 2
    Exponential {
        from: Vec<f64>,
        to: Vec<f64>,
        exponent: f64,
    },
    /// Type 3
    Stitching {
        domain: [f64; 2],
        bounds: Vec<f64>,
        /// The functions, and what the ends of their intervals become
        parts: Vec<(Function, [f64; 2])>,
    },
}

impl Function {
    /// `None` for a function of another type, or one that is not complete
    /// `left` is how many functions may still be read: they can refer to each other.
    fn read(
        objects: &Objects,
        function: &PdfObject,
        depth: usize,
        left: &mut usize,
    ) -> Option<Self> {
        *left = left.checked_sub(1)?;
        let dict = function.as_dict().filter(|_| depth < MAX_FUNCTION_DEPTH)?;
        let numbers = |key| {
            let values = objects.array(dict, key)?.iter().take(MAX_STOPS);
            let number = |value| objects.resolve(value)?.as_real();
            values.map(number).collect::<Option<Vec<f64>>>()
        };
        if objects.get(dict, "Range").is_some() {
            return None;
        }
        match objects.integer(dict, "FunctionType")? {
            2 => {
                let from = numbers("C0").unwrap_or_else(|| vec![0.0]);
                let to = numbers("C1").unwrap_or_else(|| vec![1.0]);
                let exponent = objects.real(dict, "N")?;
                (from.len() == to.len() && exponent > 0.0).then_some(Self::Exponential {
                    from,
                    to,
                    exponent,
                })
            }
            3 => {
                let functions = objects.array(dict, "Functions")?;
                let (bounds, encode) = (numbers("Bounds")?, numbers("Encode")?);
                let domain = numbers("Domain")?;
                let is_complete = functions.len() == bounds.len() + 1
                    && bounds.is_sorted()
                    && encode.len() == functions.len() * 2;
                let parts = functions.iter().zip(encode.chunks_exact(2));
                let parts = parts.map(|(function, encode)| {
                    let function = objects.resolve(function)?;
                    let function = Self::read(objects, function, depth + 1, left)?;
                    Some((function, [encode[0], encode[1]]))
                });
                let domain = [*domain.first()?, *domain.get(1)?];
                let parts = parts.collect::<Option<Vec<_>>>()?;
                is_complete.then_some(Self::Stitching {
                    domain,
                    bounds,
                    parts,
                })
            }
            _ => None,
        }
    }

    fn is_linear(&self) -> bool {
        matches!(self, Self::Exponential { exponent, .. } if *exponent == 1.0)
    }

    /// The first and last place of an interval of a stitching function
    fn interval(domain: [f64; 2], bounds: &[f64], part: usize) -> [f64; 2] {
        let before = part.checked_sub(1).and_then(|part| bounds.get(part));
        let first = before.copied().unwrap_or(domain[0]);
        [first, bounds.get(part).copied().unwrap_or(domain[1])]
    }

    /// The value at a place. Where two functions meet, `is_end` asks for the first one.
    fn value(&self, x: f64, is_end: bool) -> Vec<f64> {
        match self {
            Self::Exponential { from, to, exponent } => {
                let factor = x.max(0.0).powf(*exponent);
                let ends = from.iter().zip(to);
                ends.map(|(from, to)| from + factor * (to - from)).collect()
            }
            Self::Stitching {
                domain,
                bounds,
                parts,
            } => {
                let x = x.max(domain[0]).min(domain[1]);
                let is_before = |bound: &f64| if is_end { *bound < x } else { *bound <= x };
                let part = bounds.partition_point(is_before);
                let [first, last] = Self::interval(*domain, bounds, part);
                let Some((function, [start, end])) = parts.get(part) else {
                    return Vec::new();
                };
                let share = if last > first {
                    (x - first) / (last - first)
                } else {
                    0.0
                };
                function.value(start + share * (end - start), is_end)
            }
        }
    }
}

/// A place where the colour of a gradient is taken
struct Place {
    x: f64,
    /// From 0 at the beginning of the gradient to 1 at its end
    offset: f32,
    /// Whether an interval ends here, not begins
    is_end: bool,
}

/// Where to take the colours so that they can be connected by straight lines
fn places(functions: &[Function], domain: [f32; 2]) -> Vec<Place> {
    let [first, last] = domain.map(f64::from);
    let place = |x: f64, is_end| Place {
        x,
        offset: if last > first {
            ((x - first) / (last - first)) as f32
        } else {
            0.0
        },
        is_end,
    };
    let even = |[from, to]: [f64; 2], count: usize| {
        (0..=count).map(move |i| {
            let x = from + (to - from) * i as f64 / count as f64;
            place(x, i == count)
        })
    };
    match functions {
        [function] if function.is_linear() => even([first, last], 1).collect(),
        [Function::Stitching {
            domain: own,
            bounds,
            parts,
        }] if *own == [first, last] => {
            let mut places = Vec::new();
            for (i, (part, _)) in parts.iter().enumerate() {
                let count = if part.is_linear() { 1 } else { SAMPLES };
                places.extend(even(Function::interval(*own, bounds, i), count));
            }
            places
        }
        _ => even([first, last], SAMPLES).collect(),
    }
}
