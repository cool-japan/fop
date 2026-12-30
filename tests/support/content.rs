//! Content-stream interpreter: what a page paints, and where.
//!
//! Coordinates are in default user space (points, origin at the bottom left).

use super::font::Font;
use super::object::{Dict, Document, Lexer, Object, PageObject, Result};
use std::collections::BTreeMap;
use std::rc::Rc;

/// Form XObjects may nest this deep.
const MAX_FORM_DEPTH: usize = 16;

/// `[a b c d e f]` as in ISO 32000-1, 8.3.3.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix(pub [f64; 6]);

impl Matrix {
    pub const IDENTITY: Matrix = Matrix([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]);

    pub fn translation(x: f64, y: f64) -> Self {
        Matrix([1.0, 0.0, 0.0, 1.0, x, y])
    }

    /// `self × other`: apply `self` first.
    pub fn then(self, other: Matrix) -> Matrix {
        let [a, b, c, d, e, f] = self.0;
        let [m, n, o, p, q, r] = other.0;
        Matrix([
            a * m + b * o,
            a * n + b * p,
            c * m + d * o,
            c * n + d * p,
            e * m + f * o + q,
            e * n + f * p + r,
        ])
    }

    pub fn apply(self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.0;
        (a * x + c * y + e, b * x + d * y + f)
    }
}

/// `[x0, y0, x1, y1]` around the transformed rectangle `x y w h`.
fn bounds(ctm: Matrix, [x, y, w, h]: [f64; 4]) -> [f64; 4] {
    bounding_box(&[
        ctm.apply(x, y),
        ctm.apply(x + w, y),
        ctm.apply(x + w, y + h),
        ctm.apply(x, y + h),
    ])
}

fn bounding_box(points: &[(f64, f64)]) -> [f64; 4] {
    points.iter().fold(
        [
            f64::INFINITY,
            f64::INFINITY,
            f64::NEG_INFINITY,
            f64::NEG_INFINITY,
        ],
        |b, &(x, y)| [b[0].min(x), b[1].min(y), b[2].max(x), b[3].max(y)],
    )
}

/// One painted character.
#[derive(Debug, Clone, PartialEq)]
pub struct Glyph {
    pub text: String,
    /// Origin on the baseline.
    pub start: (f64, f64),
    /// End of the advance width, before character and word spacing.
    pub end: (f64, f64),
    /// Extra advance added after the glyph by `Tc` and `Tw`.
    pub spacing: f64,
    /// The middle of the glyph lies outside the clip or below a later fill.
    pub hidden: bool,
}

/// The text painted by one string operand.
#[derive(Debug, Clone, PartialEq)]
pub struct TextRun {
    pub page: usize,
    pub x: f64,
    pub y: f64,
    /// Unicode text recovered through the font's encoding or ToUnicode map.
    pub text: String,
    /// The raw string bytes.
    pub bytes: Vec<u8>,
    pub glyphs: Vec<Glyph>,
    pub font: String,
    /// Font size after the text matrix and the CTM.
    pub size: f64,
    /// Unit vector of the writing direction.
    pub direction: (f64, f64),
    pub fill: [f64; 3],
    /// False for text render modes 3 and 7 and for text starting outside the clip.
    pub visible: bool,
    /// True for text render modes 3 and 7, wherever the text is.
    pub unpainted: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Painted {
    /// A filled axis-aligned rectangle: fill colour and `[x, y, width, height]`,
    /// reduced to the part inside the clip.
    Rect {
        fill: [f64; 3],
        rect: [f64; 4],
        /// Hides what was painted below it: the fill alpha is 1.
        opaque: bool,
    },
    /// Any other filled path, with its bounding box `[x, y, width, height]`.
    Shape {
        fill: [f64; 3],
        rect: [f64; 4],
        /// The corners of a trapezoid with two horizontal or two vertical edges: one side
        /// of a border whose corners are mitred
        side: Option<[(f64, f64); 4]>,
    },
    /// One stroked straight segment, reduced to the part inside the clip if it
    /// is horizontal or vertical.
    Line {
        stroke: [f64; 3],
        from: (f64, f64),
        to: (f64, f64),
        width: f64,
    },
    /// An image XObject and its bounding box `[x, y, width, height]`.
    Image {
        name: String,
        rect: [f64; 4],
    },
    Text(TextRun),
}

#[derive(Debug, Clone)]
struct State {
    ctm: Matrix,
    fill: [f64; 3],
    stroke: [f64; 3],
    fill_alpha: f64,
    line_width: f64,
    clip: Option<[f64; 4]>,
    font: Option<Rc<Font>>,
    size: f64,
    char_spacing: f64,
    word_spacing: f64,
    scale: f64,
    leading: f64,
    rise: f64,
    render_mode: i32,
}

impl State {
    fn new() -> Self {
        Self {
            ctm: Matrix::IDENTITY,
            fill: [0.0; 3],
            stroke: [0.0; 3],
            fill_alpha: 1.0,
            line_width: 1.0,
            clip: None,
            font: None,
            size: 0.0,
            char_spacing: 0.0,
            word_spacing: 0.0,
            scale: 1.0,
            leading: 0.0,
            rise: 0.0,
            render_mode: 0,
        }
    }
}

type Point = (f64, f64);

/// The part of `[x0, y0, x1, y1]` inside the clip, `None` if there is none.
fn clipped(clip: Option<[f64; 4]>, [x0, y0, x1, y1]: [f64; 4]) -> Option<[f64; 4]> {
    let [a, b, c, d] = clip.unwrap_or([
        f64::NEG_INFINITY,
        f64::NEG_INFINITY,
        f64::INFINITY,
        f64::INFINITY,
    ]);
    let part = [x0.max(a), y0.max(b), x1.min(c), y1.min(d)];
    (part[0] <= part[2] && part[1] <= part[3]).then_some(part)
}

fn is_inside(clip: Option<[f64; 4]>, (x, y): Point) -> bool {
    clip.is_none_or(|[x0, y0, x1, y1]| {
        x >= x0 - 0.01 && x <= x1 + 0.01 && y >= y0 - 0.01 && y <= y1 + 0.01
    })
}

struct Interpreter<'a> {
    document: &'a Document,
    page: usize,
    state: State,
    stack: Vec<State>,
    /// Subpaths in user space; curves are kept as their end points and flagged.
    path: Vec<Vec<Point>>,
    curved: bool,
    pending_clip: bool,
    text_matrix: Matrix,
    line_matrix: Matrix,
    in_text: bool,
    painted: Vec<Painted>,
    fonts: BTreeMap<String, Rc<Font>>,
}

/// Everything painted by `page`, in painting order.
pub fn interpret_page(
    document: &Document,
    index: usize,
    page: &PageObject,
) -> Result<Vec<Painted>> {
    let content = document.page_content(page)?;
    interpret_stream(document, index, &content, &page.resources)
}

fn interpret_stream(
    document: &Document,
    page: usize,
    content: &[u8],
    resources: &Dict,
) -> Result<Vec<Painted>> {
    let mut interpreter = Interpreter {
        document,
        page,
        state: State::new(),
        stack: Vec::new(),
        path: Vec::new(),
        curved: false,
        pending_clip: false,
        text_matrix: Matrix::IDENTITY,
        line_matrix: Matrix::IDENTITY,
        in_text: false,
        painted: Vec::new(),
        fonts: BTreeMap::new(),
    };
    interpreter.run(content, resources, 0)?;
    Ok(interpreter.painted)
}

/// The last `N` operands as numbers.
fn take<const N: usize>(operator: &str, operands: &[Object]) -> Result<[f64; N]> {
    let mut out = [0.0; N];
    if operands.len() != N {
        return Err(format!("{operator} expects {N} operands, got {operands:?}"));
    }
    for (slot, operand) in out.iter_mut().zip(operands) {
        *slot = operand
            .as_number()
            .ok_or_else(|| format!("{operator}: {operand:?} is not a number"))?;
    }
    Ok(out)
}

fn cmyk([c, m, y, k]: [f64; 4]) -> [f64; 3] {
    [c, m, y].map(|v| 1.0 - (v + k).min(1.0))
}

impl Interpreter<'_> {
    fn run(&mut self, content: &[u8], resources: &Dict, depth: usize) -> Result<()> {
        // Resource names are local to the resource dictionary.
        let outer_fonts = std::mem::take(&mut self.fonts);
        let base = self.stack.len();
        let mut lexer = Lexer::new(content, 0);
        let mut operands: Vec<Object> = Vec::new();
        while let Some(token) = lexer.next()? {
            match token {
                Object::Keyword(operator) => {
                    if operator == "BI" {
                        return Err("inline images are not supported by the harness".into());
                    }
                    self.execute(&operator, &operands, resources, depth, base)?;
                    operands.clear();
                }
                operand => operands.push(operand),
            }
        }
        if !operands.is_empty() {
            return Err(format!("operands without an operator: {operands:?}"));
        }
        if self.stack.len() != base {
            return Err("unbalanced q in content stream".into());
        }
        if self.in_text {
            return Err("BT without ET".into());
        }
        self.fonts = outer_fonts;
        Ok(())
    }

    fn execute(
        &mut self,
        operator: &str,
        operands: &[Object],
        resources: &Dict,
        depth: usize,
        base: usize,
    ) -> Result<()> {
        match operator {
            "q" => self.stack.push(self.state.clone()),
            "Q" => {
                if self.stack.len() <= base {
                    return Err("unbalanced Q in content stream".into());
                }
                if let Some(state) = self.stack.pop() {
                    self.state = state;
                }
            }
            "cm" => self.state.ctm = Matrix(take(operator, operands)?).then(self.state.ctm),
            "w" => self.state.line_width = take::<1>(operator, operands)?[0],
            "g" => self.state.fill = [take::<1>(operator, operands)?[0]; 3],
            "G" => self.state.stroke = [take::<1>(operator, operands)?[0]; 3],
            "rg" => self.state.fill = take(operator, operands)?,
            "RG" => self.state.stroke = take(operator, operands)?,
            "k" => self.state.fill = cmyk(take(operator, operands)?),
            "K" => self.state.stroke = cmyk(take(operator, operands)?),
            "cs" => self.state.fill = [0.0; 3],
            "CS" => self.state.stroke = [0.0; 3],
            "sc" | "scn" => self.state.fill = colour(operator, operands)?,
            "SC" | "SCN" => self.state.stroke = colour(operator, operands)?,
            "m" => {
                let [x, y] = take(operator, operands)?;
                let point = self.state.ctm.apply(x, y);
                self.path.push(vec![point]);
            }
            "l" => {
                let [x, y] = take(operator, operands)?;
                self.extend(operator, x, y)?;
            }
            "c" => {
                let [_, _, _, _, x, y] = take(operator, operands)?;
                self.curved = true;
                self.extend(operator, x, y)?;
            }
            "v" | "y" => {
                let [_, _, x, y] = take(operator, operands)?;
                self.curved = true;
                self.extend(operator, x, y)?;
            }
            "h" => self.close(),
            "re" => {
                let [x, y, w, h] = take(operator, operands)?;
                let ctm = self.state.ctm;
                let corners = [(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)];
                self.path
                    .push(corners.iter().map(|&(x, y)| ctm.apply(x, y)).collect());
            }
            "S" => self.paint(false, true),
            "s" => {
                self.close();
                self.paint(false, true);
            }
            "f*" if self.ring() => {}
            "f" | "F" | "f*" => self.paint(true, false),
            "B" | "B*" => self.paint(true, true),
            "b" | "b*" => {
                self.close();
                self.paint(true, true);
            }
            "n" => self.paint(false, false),
            "W" | "W*" => self.pending_clip = true,
            "BT" => {
                if self.in_text {
                    return Err("nested BT".into());
                }
                self.in_text = true;
                self.text_matrix = Matrix::IDENTITY;
                self.line_matrix = Matrix::IDENTITY;
            }
            "ET" => {
                if !self.in_text {
                    return Err("ET without BT".into());
                }
                self.in_text = false;
            }
            "Tc" => self.state.char_spacing = take::<1>(operator, operands)?[0],
            "Tw" => self.state.word_spacing = take::<1>(operator, operands)?[0],
            "Tz" => self.state.scale = take::<1>(operator, operands)?[0] / 100.0,
            "TL" => self.state.leading = take::<1>(operator, operands)?[0],
            "Ts" => self.state.rise = take::<1>(operator, operands)?[0],
            "Tr" => self.state.render_mode = take::<1>(operator, operands)?[0] as i32,
            "Tf" => {
                let [Object::Name(name), Object::Number(size)] = operands else {
                    return Err(format!("malformed Tf operands {operands:?}"));
                };
                self.state.font = Some(self.font(name, resources)?);
                self.state.size = *size;
            }
            "Td" => {
                let [x, y] = take(operator, operands)?;
                self.move_line(x, y);
            }
            "TD" => {
                let [x, y] = take(operator, operands)?;
                self.state.leading = -y;
                self.move_line(x, y);
            }
            "Tm" => {
                self.line_matrix = Matrix(take(operator, operands)?);
                self.text_matrix = self.line_matrix;
            }
            "T*" => self.move_line(0.0, -self.state.leading),
            "Tj" => self.show(operator, operands)?,
            "'" => {
                self.move_line(0.0, -self.state.leading);
                self.show(operator, operands)?;
            }
            "\"" => {
                let [Object::Number(word), Object::Number(char), text] = operands else {
                    return Err(format!("malformed \" operands {operands:?}"));
                };
                self.state.word_spacing = *word;
                self.state.char_spacing = *char;
                self.move_line(0.0, -self.state.leading);
                self.show(operator, std::slice::from_ref(text))?;
            }
            "TJ" => {
                let [Object::Array(items)] = operands else {
                    return Err(format!("malformed TJ operands {operands:?}"));
                };
                for item in items {
                    match item {
                        Object::Number(n) => {
                            let shift = -n / 1000.0 * self.state.size * self.state.scale;
                            self.text_matrix =
                                Matrix::translation(shift, 0.0).then(self.text_matrix);
                        }
                        text => self.show(operator, std::slice::from_ref(text))?,
                    }
                }
            }
            "Do" => {
                let [Object::Name(name)] = operands else {
                    return Err(format!("malformed Do operands {operands:?}"));
                };
                self.x_object(name, resources, depth)?;
            }
            "gs" => {
                let [Object::Name(name)] = operands else {
                    return Err(format!("malformed gs operands {operands:?}"));
                };
                self.graphics_state(name, resources)?;
            }
            // State and structure without influence on what the harness reports.
            "d" | "i" | "j" | "J" | "M" | "ri" | "sh" | "BDC" | "BMC" | "EMC" | "MP" | "DP"
            | "BX" | "EX" => {}
            _ => return Err(format!("unknown operator {operator:?}")),
        }
        Ok(())
    }

    fn extend(&mut self, operator: &str, x: f64, y: f64) -> Result<()> {
        let point = self.state.ctm.apply(x, y);
        self.path
            .last_mut()
            .ok_or_else(|| format!("{operator} without a current point"))?
            .push(point);
        Ok(())
    }

    fn close(&mut self) {
        if let Some(subpath) = self.path.last_mut() {
            if let Some(&first) = subpath.first() {
                if subpath.last() != Some(&first) {
                    subpath.push(first);
                }
            }
        }
    }

    /// Paints the path if it is a rectangle with a rectangular hole, such as the border of a
    /// box: four rectangles, each with the corners at its ends.
    fn ring(&mut self) -> bool {
        let [outer, inner] = &self.path[..] else {
            return false;
        };
        let is_plain = !self.curved && !self.pending_clip;
        if !is_plain || !is_rectangle(outer) || !is_rectangle(inner) {
            return false;
        }
        let ([x0, y0, x1, y1], [left, low, right, high]) =
            (bounding_box(outer), bounding_box(inner));
        if left < x0 || low < y0 || right > x1 || high > y1 {
            return false;
        }
        self.path.clear();
        for side in [
            [x0, high, x1, y1],
            [right, y0, x1, y1],
            [x0, y0, x1, low],
            [x0, y0, left, y1],
        ] {
            let Some([x0, y0, x1, y1]) = clipped(self.state.clip, side) else {
                continue;
            };
            self.painted.push(Painted::Rect {
                fill: self.state.fill,
                rect: [x0, y0, x1 - x0, y1 - y0],
                opaque: self.state.fill_alpha >= 1.0,
            });
        }
        true
    }

    fn paint(&mut self, fill: bool, stroke: bool) {
        let path = std::mem::take(&mut self.path);
        let curved = std::mem::take(&mut self.curved);
        if fill {
            for subpath in path.iter().filter(|p| p.len() > 1) {
                let Some([x0, y0, x1, y1]) = clipped(self.state.clip, bounding_box(subpath)) else {
                    continue;
                };
                let rect = [x0, y0, x1 - x0, y1 - y0];
                let fill = self.state.fill;
                self.painted.push(if !curved && is_rectangle(subpath) {
                    let opaque = self.state.fill_alpha >= 1.0;
                    Painted::Rect { fill, rect, opaque }
                } else {
                    let side = trapezoid(subpath).filter(|_| !curved);
                    Painted::Shape { fill, rect, side }
                });
            }
        }
        if stroke && !curved {
            let [a, b, c, d, ..] = self.state.ctm.0;
            let width = self.state.line_width * (a * d - b * c).abs().sqrt();
            for segment in path.iter().flat_map(|p| p.windows(2)) {
                let (mut from, mut to) = (segment[0], segment[1]);
                let Some([x0, y0, x1, y1]) = clipped(self.state.clip, bounding_box(segment)) else {
                    continue;
                };
                if from.0 == to.0 || from.1 == to.1 {
                    let limit = |(x, y): Point| (x.clamp(x0, x1), y.clamp(y0, y1));
                    (from, to) = (limit(from), limit(to));
                }
                self.painted.push(Painted::Line {
                    stroke: self.state.stroke,
                    from,
                    to,
                    width,
                });
            }
        }
        if std::mem::take(&mut self.pending_clip) {
            let points: Vec<Point> = path.concat();
            let new = if points.is_empty() {
                [0.0; 4]
            } else {
                bounding_box(&points)
            };
            self.restrict_clip(new);
        }
    }

    fn restrict_clip(&mut self, new: [f64; 4]) {
        self.state.clip = Some(match self.state.clip {
            None => new,
            Some(old) => [
                old[0].max(new[0]),
                old[1].max(new[1]),
                old[2].min(new[2]),
                old[3].min(new[3]),
            ],
        });
    }

    /// The only entry of a graphics state dictionary that matters here is the
    /// fill alpha.
    fn graphics_state(&mut self, name: &str, resources: &Dict) -> Result<()> {
        let dict = self
            .document
            .get_dict(resources, "ExtGState")
            .and_then(|states| self.document.get_dict(states, name))
            .ok_or_else(|| format!("graphics state /{name} is not in the resources"))?;
        if let Some(alpha) = self.document.get(dict, "ca") {
            self.state.fill_alpha = alpha.as_number().ok_or("/ca is not a number")?;
        }
        Ok(())
    }

    fn font(&mut self, name: &str, resources: &Dict) -> Result<Rc<Font>> {
        if let Some(font) = self.fonts.get(name) {
            return Ok(Rc::clone(font));
        }
        let dict = self
            .document
            .get_dict(resources, "Font")
            .and_then(|fonts| self.document.get_dict(fonts, name))
            .ok_or_else(|| format!("font /{name} is not in the page resources"))?;
        let font = Rc::new(Font::load(self.document, dict)?);
        self.fonts.insert(name.into(), Rc::clone(&font));
        Ok(font)
    }

    fn move_line(&mut self, x: f64, y: f64) {
        self.line_matrix = Matrix::translation(x, y).then(self.line_matrix);
        self.text_matrix = self.line_matrix;
    }

    /// ISO 32000-1, 9.4.3 and 9.4.4.
    fn show(&mut self, operator: &str, operands: &[Object]) -> Result<()> {
        let [Object::String(bytes)] = operands else {
            return Err(format!("malformed {operator} operands {operands:?}"));
        };
        if !self.in_text {
            return Err(format!("{operator} outside BT/ET"));
        }
        let state = self.state.clone();
        let font = state.font.as_ref().ok_or("text shown before Tf")?;
        let mut glyphs = Vec::new();
        let start = self.text_matrix.then(state.ctm);
        let [a, b, c, d, ..] = start.0;
        for code in font.decode(bytes)? {
            let trm = self.text_matrix.then(state.ctm);
            let advance = code.width / 1000.0 * state.size * state.scale;
            let mut spacing = state.char_spacing;
            if code.is_word_space {
                spacing += state.word_spacing;
            }
            let spacing = spacing * state.scale;
            let middle = trm.apply(advance / 2.0, state.rise + 0.3 * state.size);
            glyphs.push(Glyph {
                text: code.text,
                hidden: !is_inside(state.clip, middle),
                start: trm.apply(0.0, state.rise),
                end: trm.apply(advance, state.rise),
                spacing: spacing * a.hypot(b),
            });
            self.text_matrix = Matrix::translation(advance + spacing, 0.0).then(self.text_matrix);
        }
        let (x, y) = start.apply(0.0, state.rise);
        let is_unpainted = matches!(state.render_mode, 3 | 7);
        let length = a.hypot(b).max(f64::MIN_POSITIVE);
        self.painted.push(Painted::Text(TextRun {
            page: self.page,
            x,
            y,
            text: glyphs.iter().map(|g| g.text.as_str()).collect(),
            bytes: bytes.clone(),
            glyphs,
            font: font.name.clone(),
            size: state.size * c.hypot(d),
            direction: (a / length, b / length),
            fill: state.fill,
            visible: !is_unpainted && is_inside(state.clip, (x, y)),
            unpainted: is_unpainted,
        }));
        Ok(())
    }

    fn x_object(&mut self, name: &str, resources: &Dict, depth: usize) -> Result<()> {
        let object = self
            .document
            .get_dict(resources, "XObject")
            .and_then(|objects| self.document.get(objects, name))
            .ok_or_else(|| format!("XObject /{name} is not in the resources"))?;
        let dict = object
            .as_dict()
            .ok_or_else(|| format!("XObject /{name} is not a stream"))?;
        match self.document.get(dict, "Subtype").and_then(Object::as_name) {
            Some("Image") => {
                let [x0, y0, x1, y1] = bounds(self.state.ctm, [0.0, 0.0, 1.0, 1.0]);
                self.painted.push(Painted::Image {
                    name: name.into(),
                    rect: [x0, y0, x1 - x0, y1 - y0],
                });
                Ok(())
            }
            Some("Form") if depth < MAX_FORM_DEPTH => {
                let content = self.document.stream_data(object)?;
                let saved = self.state.clone();
                if let Some(matrix) = dict.get("Matrix").and_then(|m| self.document.numbers(m)) {
                    let matrix: [f64; 6] = matrix
                        .try_into()
                        .map_err(|m| format!("malformed form /Matrix {m:?}"))?;
                    self.state.ctm = Matrix(matrix).then(self.state.ctm);
                }
                let [x0, y0, x1, y1] = dict
                    .get("BBox")
                    .and_then(|b| self.document.numbers(b))
                    .and_then(|b| <[f64; 4]>::try_from(b).ok())
                    .ok_or_else(|| format!("form /{name} without a valid /BBox"))?;
                self.restrict_clip(bounds(self.state.ctm, [x0, y0, x1 - x0, y1 - y0]));
                let own = self.document.get_dict(dict, "Resources").cloned();
                self.run(&content, own.as_ref().unwrap_or(resources), depth + 1)?;
                self.state = saved;
                Ok(())
            }
            other => Err(format!("XObject /{name}: cannot interpret {other:?}")),
        }
    }
}

/// `sc`/`scn` in a device-like colour space, by component count.
fn colour(operator: &str, operands: &[Object]) -> Result<[f64; 3]> {
    match operands.len() {
        1 => Ok([take::<1>(operator, operands)?[0]; 3]),
        3 => take(operator, operands),
        4 => Ok(cmyk(take(operator, operands)?)),
        _ => Err(format!("{operator}: unsupported colour {operands:?}")),
    }
}

fn trapezoid(subpath: &[Point]) -> Option<[Point; 4]> {
    let [a, b, c, d, e] = *subpath else {
        return None;
    };
    let is_level = |p: Point, q: Point| p.0 == q.0 || p.1 == q.1;
    let is_side = (is_level(a, b) && is_level(c, d)) || (is_level(b, c) && is_level(d, a));
    (a == e && is_side).then_some([a, b, c, d])
}

fn is_rectangle(subpath: &[Point]) -> bool {
    let mut points = subpath.to_vec();
    if points.first() == points.last() {
        points.pop();
    }
    if points.len() != 4 {
        return false;
    }
    let near = |a: f64, b: f64| (a - b).abs() < 1e-6;
    let [x0, y0, x1, y1] = bounding_box(&points);
    points
        .iter()
        .all(|&(x, y)| (near(x, x0) || near(x, x1)) && (near(y, y0) || near(y, y1)))
        && points.windows(2).all(|w| {
            // Consecutive corners share exactly one coordinate.
            near(w[0].0, w[1].0) != near(w[0].1, w[1].1)
        })
}
