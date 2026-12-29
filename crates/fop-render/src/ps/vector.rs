//! The parts of SVG images as programs

use super::page::{PagePainter, PsPage};
use crate::paint::{
    concat, factor, number, upwards, Abilities, Brush, Frame, Gradient, Line, Matrix, Segment,
    TileUse,
};
use fop_resources::ImageId;
use fop_types::Color;
use std::fmt::Write;

/// Pixels for a point of a part that has to become pixels
const RESOLUTION: f64 = 300.0 / 72.0;

/// Tokens in one procedure, which can have 65535 elements
const MAX_TOKENS: usize = 20_000;

pub(super) const ABILITIES: Abilities = Abilities {
    vectors: true,
    masks: false,
    transparency: true,
    blend: |mode| mode == usvg::BlendMode::Normal,
    tiles: TileUse::WithoutPictures,
    is_raster: false,
    resolution: RESOLUTION,
};

/// The cell of a pattern
#[derive(Debug, Default)]
pub(super) struct Cell {
    /// The commands of the page while the cell is painted, and then those of the cell
    commands: Vec<String>,
    size: (f64, f64),
    matrix: Matrix,
}

fn list(values: &[f64]) -> String {
    let values: Vec<String> = values.iter().copied().map(factor).collect();
    format!("[{}]", values.join(" "))
}

/// The function for the colours of stops from 0 to 1, mixed with white
fn function(stops: &[(f64, Color)], opacities: &[f64]) -> String {
    let color = |number: usize| {
        let (color, opacity) = (stops[number].1, opacities[number]);
        let part = |part: u8| f64::from(part) / 255.0 * opacity + 1.0 - opacity;
        list(&[color.r, color.g, color.b].map(part))
    };
    // A sudden change has no function of its own.
    let pieces: Vec<usize> = (1..stops.len())
        .filter(|&number| stops[number - 1].0 < stops[number].0)
        .collect();
    let functions: Vec<String> = pieces
        .iter()
        .map(|&number| {
            let (from, to) = (color(number - 1), color(number));
            format!("<< /FunctionType 2 /Domain [0 1] /C0 {from} /C1 {to} /N 1 >>")
        })
        .collect();
    if let [one] = functions.as_slice() {
        return one.clone();
    }
    let starts = pieces.iter().skip(1).map(|&number| stops[number - 1].0);
    let starts: Vec<f64> = starts.collect();
    format!(
        "<< /FunctionType 3 /Domain [0 1] /Bounds {}\n/Encode {}\n/Functions [\n{}\n] >>",
        list(&starts),
        list(&[0.0, 1.0].repeat(functions.len())),
        functions.join("\n")
    )
}

impl PsPage {
    fn path(&self, path: &[Segment]) -> String {
        let mut out = "NP".to_string();
        for segment in path {
            // Writing to a string cannot fail.
            let _ = match *segment {
                Segment::Move(p) => write!(out, " {} M", self.point(p)),
                Segment::Line(p) => write!(out, "\n{} L", self.point(p)),
                Segment::Curve(a, b, p) => {
                    let [a, b, p] = [a, b, p].map(|p| self.point(p));
                    write!(out, "\n{a} {b} {p} C")
                }
                Segment::Close => write!(out, " CP"),
            };
        }
        out
    }

    /// Makes a gradient the colour. Returns false if nothing of it is visible.
    fn set_gradient(&mut self, gradient: &Gradient, matrix: Matrix, area: Frame) -> bool {
        let unrolled = gradient.unrolled(matrix, area);
        let stops = unrolled.stops.iter();
        let opacities: Vec<f64> = stops
            .map(|(_, color)| self.opacity(color.a).unwrap_or(0.0))
            .collect();
        if opacities.iter().all(|opacity| *opacity <= 0.0) {
            return false;
        }
        self.has_transparency |= opacities.contains(&0.0);
        let ([x0, y0, r0], [x1, y1, r1]) = (unrolled.from, unrolled.to);
        let (kind, places) = if r0 == 0.0 && r1 == 0.0 {
            (2, list(&[x0, y0, x1, y1]))
        } else {
            (3, list(&[x0, y0, r0, x1, y1, r1]))
        };
        let matrix = concat(matrix, [1.0, 0.0, 0.0, -1.0, 0.0, self.height]);
        self.push(format!(
            "<< /PatternType 2 /Shading << /ShadingType {kind} /ColorSpace /DeviceRGB\n\
             /Coords {places} /Extend [true true] /Function\n{} >> >>\n\
             {} makepattern setpattern",
            function(&unrolled.stops, &opacities),
            list(&matrix)
        ));
        true
    }

    fn set_cell(&mut self, cell: &Cell) {
        let ((width, height), top) = (cell.size, self.height);
        let mut parts = vec![String::new()];
        let mut tokens = 0;
        for command in &cell.commands {
            let count = command.split_ascii_whitespace().count();
            if tokens + count > MAX_TOKENS && tokens > 0 {
                parts.push(String::new());
                tokens = 0;
            }
            tokens += count;
            if let Some(part) = parts.last_mut() {
                part.push_str(command);
                part.push('\n');
            }
        }
        let content = match parts.as_slice() {
            [one] => one.clone(),
            parts => {
                let parts = parts.iter().map(|part| format!("{{ {part} }} exec\n"));
                parts.collect()
            }
        };
        let edges = [0.0, top - height, width, top].map(factor).join(" ");
        let (across, down) = (factor(width), factor(height));
        let matrix = list(&upwards(cell.matrix, self.height));
        self.push(format!(
            "<< /PatternType 1 /PaintType 1 /TilingType 1 /BBox [{edges}]\n\
             /XStep {across} /YStep {down} /Procs FopProcs\n\
             /PaintProc {{ /Procs get begin gsave\n{content}grestore end }} >>\n\
             {matrix} makepattern setpattern"
        ));
    }

    /// Makes a brush the colour. Returns false if nothing would be visible.
    fn set_brush(&mut self, brush: Brush<'_>, cell: Option<&Cell>) -> bool {
        match brush {
            Brush::Color(color) => {
                let opacity = self.opacity(color.a);
                if let Some(opacity) = opacity {
                    self.set_color(color, opacity);
                }
                opacity.is_some()
            }
            Brush::Gradient(gradient, matrix, area) => self.set_gradient(gradient, matrix, area),
            Brush::Tile => {
                let Some(cell) = cell else {
                    return false;
                };
                self.set_cell(cell);
                true
            }
        }
    }

    fn set_line(&mut self, line: &Line) {
        let cap = match line.cap {
            usvg::LineCap::Butt => 0,
            usvg::LineCap::Round => 1,
            usvg::LineCap::Square => 2,
        };
        let join = match line.join {
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => 0,
            usvg::LineJoin::Round => 1,
            usvg::LineJoin::Bevel => 2,
        };
        let mut command = format!(
            "{} setlinewidth {cap} setlinecap {join} setlinejoin {} setmiterlimit",
            number(line.width),
            number(line.miter_limit)
        );
        // Lengths that are all written as 0 are an error.
        if line.dashes.iter().any(|dash| number(*dash) != "0") {
            let dashes: Vec<String> = line.dashes.iter().copied().map(number).collect();
            let start = line.offset.rem_euclid(line.dashes.iter().sum());
            let _ = write!(command, " [{}] {} setdash", dashes.join(" "), number(start));
        }
        self.push(command);
    }
}

impl PagePainter<'_> {
    pub(super) fn fill_path(&mut self, path: &[Segment], is_even_odd: bool, brush: Brush<'_>) {
        if self.page.set_brush(brush, self.cell.as_ref()) {
            let path = self.page.path(path);
            let operator = if is_even_odd { "eofill" } else { "fill" };
            self.page.push(format!("{path}\n{operator}"));
        }
    }

    pub(super) fn stroke_path(&mut self, path: &[Segment], line: &Line, brush: Brush<'_>) {
        self.page.push("gsave");
        if self.page.set_brush(brush, self.cell.as_ref()) {
            self.page.set_line(line);
            let path = self.page.path(path);
            self.page.push(format!("{path}\nstroke"));
        }
        self.page.push("grestore");
    }

    pub(super) fn clip_path(&mut self, path: &[Segment], is_even_odd: bool) {
        let path = self.page.path(path);
        let operator = if is_even_odd { "eoclip" } else { "clip" };
        self.page.push(format!("gsave {path}\n{operator} NP"));
    }

    pub(super) fn open_tile(&mut self, size: (f64, f64), matrix: Matrix) {
        self.open.push(Cell {
            commands: std::mem::take(&mut self.page.commands),
            size,
            matrix,
        });
    }

    pub(super) fn close_tile(&mut self) {
        if let Some(mut cell) = self.open.pop() {
            std::mem::swap(&mut cell.commands, &mut self.page.commands);
            self.cell = Some(cell);
        }
    }

    /// Paints a picture without the pixels that cannot be seen.
    pub(super) fn picture(&mut self, image: ImageId, frame: Frame) {
        let sides = [frame.width, frame.height].map(number);
        if self.error.is_some() || sides.iter().any(|side| side == "0") {
            return;
        }
        let found = match self.images.find_cut_out(image) {
            Ok(None) => return,
            Ok(Some(None)) => return self.whole_image(image, frame),
            Ok(Some(Some(found))) => found,
            Err(error) => {
                self.error.get_or_insert(error);
                return;
            }
        };
        let Some(opacity) = self.page.opacity(255) else {
            return;
        };
        self.page.has_images = true;
        self.page.has_transparency |= found.is_translucent();
        self.place(frame, &found.program(opacity));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sudden_changes_have_no_function() {
        let stops = [
            (0.0, Color::BLACK),
            (0.25, Color::WHITE),
            (0.25, Color::BLACK),
            (1.0, Color::BLACK),
        ];
        let written = function(&stops, &[1.0, 1.0, 0.5, 1.0]);
        assert_eq!(written.matches("/FunctionType 2").count(), 2);
        assert!(
            written.contains("/Bounds [0.25]\n/Encode [0 1 0 1]"),
            "{written}"
        );
        // Half of black on white
        assert!(
            written.contains("/C0 [0.5 0.5 0.5] /C1 [0 0 0]"),
            "{written}"
        );
    }
}
