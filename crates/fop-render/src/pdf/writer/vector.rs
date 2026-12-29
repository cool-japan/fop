//! The parts of SVG images as operators

use super::page::PagePainter;
use super::text::Num;
use crate::paint::{
    concat, upwards, Abilities, Brush, Frame, Gradient, Group, Line, Matrix, Segment, TileUse,
};
use crate::pdf::document::{FormKind, ShadingUse};
use fop_resources::ImageId;
use std::collections::HashMap;
use std::io::Write;

/// Pixels for a point of a part that has to become pixels
const RESOLUTION: f64 = 300.0 / 72.0;

pub(super) const ABILITIES: Abilities = Abilities {
    vectors: true,
    masks: true,
    transparency: true,
    blend: |mode| mode_name(mode).is_some(),
    tiles: TileUse::All,
    is_raster: false,
    resolution: RESOLUTION,
};

/// The name of a mode (ISO 32000-1, 11.3.5)
fn mode_name(mode: usvg::BlendMode) -> Option<&'static str> {
    Some(match mode {
        usvg::BlendMode::Normal => "Normal",
        usvg::BlendMode::Multiply => "Multiply",
        usvg::BlendMode::Screen => "Screen",
        usvg::BlendMode::Overlay => "Overlay",
        usvg::BlendMode::Darken => "Darken",
        usvg::BlendMode::Lighten => "Lighten",
        usvg::BlendMode::ColorDodge => "ColorDodge",
        usvg::BlendMode::ColorBurn => "ColorBurn",
        usvg::BlendMode::HardLight => "HardLight",
        usvg::BlendMode::SoftLight => "SoftLight",
        usvg::BlendMode::Difference => "Difference",
        usvg::BlendMode::Exclusion => "Exclusion",
        usvg::BlendMode::Hue => "Hue",
        usvg::BlendMode::Saturation => "Saturation",
        usvg::BlendMode::Color => "Color",
        usvg::BlendMode::Luminosity => "Luminosity",
        usvg::BlendMode::PlusLighter => return None,
    })
}

/// The SVG images that the document has already, by their sizes in units of 1/10000 point
pub(super) type Pictures = HashMap<(ImageId, i64, i64), PictureUse>;

/// How an SVG image is in the document
#[derive(Debug, Clone)]
pub(super) enum PictureUse {
    /// Only where it was painted
    Once,
    /// In a form with this name, for a frame whose upper left corner is this far from the
    /// lower left one of the page: pages can have different heights.
    Form { name: String, corner: (f64, f64) },
}

/// What is painted into a stream of its own, with what follows it
#[derive(Debug)]
pub(super) struct Aside {
    /// The content around it
    around: String,
    of: AsideKind,
}

#[derive(Debug)]
enum AsideKind {
    Group { group: Group, mask: Option<String> },
    Mask,
    Tile { size: (f64, f64), matrix: Matrix },
    Picture((ImageId, i64, i64), Frame),
}

/// The last cell of a pattern
#[derive(Debug)]
pub(super) struct Cell {
    content: String,
    size: (f64, f64),
    matrix: Matrix,
}

/// Makes the page as large as a frame. What is seen of a group counts from the page, but
/// that has no meaning for something that is painted in many places.
fn whole(frame: Frame, (width, height): (f64, f64)) -> Matrix {
    let (across, down) = (width / frame.width, height / frame.height);
    [across, 0.0, 0.0, down, -frame.x * across, -frame.y * down]
}

fn key(image: ImageId, frame: Frame) -> (ImageId, i64, i64) {
    let round = |side: f64| (side * 10_000.0).round() as i64;
    (image, round(frame.width), round(frame.height))
}

impl<W: Write> PagePainter<'_, W> {
    /// Begins a stream in the coordinates that are used now.
    fn step_aside(&mut self, of: AsideKind) {
        let around = std::mem::take(&mut self.content);
        self.asides.push(Aside { around, of });
        self.enter_stream();
    }

    /// Ends the stream. Its content is left, and the matrices are those that it had.
    fn step_back(&mut self) -> Option<(String, AsideKind)> {
        let aside = self.asides.pop()?;
        let content = std::mem::replace(&mut self.content, aside.around);
        Some((content, aside.of))
    }

    fn path(&mut self, path: &[Segment]) {
        for segment in path {
            match *segment {
                Segment::Move(to) => {
                    self.point(to);
                    self.content.push_str("m\n");
                }
                Segment::Line(to) => {
                    self.point(to);
                    self.content.push_str("l\n");
                }
                Segment::Curve(first, second, to) => {
                    for point in [first, second, to] {
                        self.point(point);
                    }
                    self.content.push_str("c\n");
                }
                Segment::Close => self.content.push_str("h\n"),
            }
        }
    }

    /// Begins a graphics state with the colours of a shape. `operators` are those for a
    /// colour and for a pattern. Returns false if nothing would be visible.
    fn begin_brush(&mut self, brush: Brush<'_>, operators: [&str; 2]) -> bool {
        if self.error.is_some() {
            return false;
        }
        let name = match brush {
            Brush::Color(color) => {
                let is_visible = self.begin_state(color);
                if is_visible {
                    self.color(color, operators[0]);
                }
                return is_visible;
            }
            Brush::Gradient(gradient, matrix, area) => {
                self.content.push_str("q\n");
                if !gradient.is_opaque() {
                    self.gradient_mask(gradient, matrix, area);
                }
                self.gradient(gradient, matrix, area, false)
            }
            Brush::Tile => {
                self.content.push_str("q\n");
                self.tiling()
            }
        };
        if let Some(name) = name {
            let space = if operators[1] == "SCN" { "CS" } else { "cs" };
            self.write(format_args!("/Pattern {space} /{name} {}\n", operators[1]));
        }
        true
    }

    fn gradient(
        &mut self,
        gradient: &Gradient,
        matrix: Matrix,
        area: Frame,
        is_mask: bool,
    ) -> Option<String> {
        let unrolled = gradient.unrolled(matrix, area);
        let upwards = [1.0, 0.0, 0.0, -1.0, 0.0, self.size.1];
        let matrix = concat(concat(matrix, self.now().stream), upwards);
        let shading = ShadingUse {
            from: unrolled.from,
            to: unrolled.to,
            stops: &unrolled.stops,
            is_mask,
        };
        let stream = &mut self.resources.stream;
        let name = stream.gradient(self.parts, shading, matrix);
        self.check(name)
    }

    /// Sets a mask with the opacities of a gradient.
    fn gradient_mask(&mut self, gradient: &Gradient, matrix: Matrix, area: Frame) {
        self.step_aside(AsideKind::Mask);
        if let Some(name) = self.gradient(gradient, matrix, area, true) {
            self.write(format_args!("/Pattern cs /{name} scn\n"));
            // The edges of the shape must not be those of the mask.
            let (x, y) = (area.x - 1.0, area.y - 1.0);
            self.rectangle(Frame::new(x, y, area.width + 2.0, area.height + 2.0));
            self.content.push_str(" f\n");
        }
        if let Some(name) = self.finish_mask() {
            self.write(format_args!("/{name} gs\n"));
        }
    }

    /// Writes the cell for a shape in the coordinates that are used now.
    fn tiling(&mut self) -> Option<String> {
        let cell = self.cell.take()?;
        let (width, height) = cell.size;
        let matrix = concat(cell.matrix, self.now().stream);
        let matrix = upwards(matrix, self.size.1);
        let top = self.size.1;
        let name = self.resources.stream.tiling(
            self.parts,
            [0.0, top - height, width, top],
            matrix,
            cell.content.as_bytes(),
        );
        self.cell = Some(cell);
        self.check(name)
    }

    pub(super) fn fill_path(&mut self, path: &[Segment], is_even_odd: bool, brush: Brush<'_>) {
        if self.begin_brush(brush, ["rg", "scn"]) {
            self.path(path);
            let operator = if is_even_odd { "f*" } else { "f" };
            self.write(format_args!("{operator}\nQ\n"));
        }
    }

    pub(super) fn stroke_path(&mut self, path: &[Segment], line: &Line, brush: Brush<'_>) {
        if !self.begin_brush(brush, ["RG", "SCN"]) {
            return;
        }
        self.write(format_args!("{} w\n", Num(line.width)));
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
        if cap != 0 {
            self.write(format_args!("{cap} J\n"));
        }
        if join != 0 {
            self.write(format_args!("{join} j\n"));
        } else if line.miter_limit != 10.0 {
            // 10 is what a page begins with.
            self.write(format_args!("{} M\n", Num(line.miter_limit)));
        }
        // Lengths that are all written as 0 are an error.
        if line.dashes.iter().any(|dash| *dash >= 0.0001) {
            let dashes: Vec<String> = line.dashes.iter().map(|d| Num(*d).to_string()).collect();
            let period: f64 = line.dashes.iter().sum();
            let start = Num(line.offset.rem_euclid(period));
            self.write(format_args!("[{}] {start} d\n", dashes.join(" ")));
        }
        self.path(path);
        self.content.push_str("S\nQ\n");
    }

    pub(super) fn clip_path(&mut self, path: &[Segment], is_even_odd: bool) {
        self.content.push_str("q\n");
        self.path(path);
        self.content
            .push_str(if is_even_odd { "W* n\n" } else { "W n\n" });
    }

    pub(super) fn open_group(&mut self, group: &Group) {
        let mask = self.mask.take().filter(|_| group.is_masked);
        self.step_aside(AsideKind::Group {
            group: *group,
            mask,
        });
    }

    pub(super) fn close_group(&mut self) {
        // The form needs the matrices of its content.
        let content = std::mem::take(&mut self.content);
        let Some((_, AsideKind::Group { group, mask })) = self.step_back() else {
            return;
        };
        if content.is_empty() || self.error.is_some() {
            self.matrices.pop();
            return;
        }
        let around = std::mem::replace(&mut self.content, content);
        let (target, name) = self.resources.stream.form(self.parts);
        self.end_form(target, FormKind::Isolated, &[]);
        self.content = around;
        self.content.push_str("q\n");
        if group.opacity < 1.0 {
            self.set_opacity(group.opacity);
        }
        if group.blend != usvg::BlendMode::Normal {
            let mode = mode_name(group.blend).unwrap_or("Normal");
            let state = self.resources.stream.mode(mode);
            if let Some(state) = self.check(state) {
                self.write(format_args!("/{state} gs\n"));
            }
        }
        if let Some(mask) = mask {
            self.write(format_args!("/{mask} gs\n"));
        }
        self.write(format_args!("/{name} Do\nQ\n"));
    }

    pub(super) fn open_mask(&mut self) {
        self.step_aside(AsideKind::Mask);
    }

    pub(super) fn close_mask(&mut self) {
        self.mask = self.finish_mask();
    }

    /// The name of the graphics state with the mask that was painted
    fn finish_mask(&mut self) -> Option<String> {
        let bounds = self.visible_bounds();
        self.matrices.pop();
        let (content, _) = self.step_back()?;
        let stream = &mut self.resources.stream;
        let state = stream.mask(self.parts, bounds, content.as_bytes());
        self.check(state)
    }

    pub(super) fn open_tile(&mut self, size: (f64, f64), matrix: Matrix) {
        self.step_aside(AsideKind::Tile { size, matrix });
        self.only_in(Frame::new(0.0, 0.0, size.0, size.1));
    }

    /// Everything up to the end of the stream is in this frame.
    fn only_in(&mut self, frame: Frame) {
        let page = whole(frame, self.size);
        if let Some(now) = self.matrices.last_mut() {
            now.page = page;
        }
    }

    pub(super) fn close_tile(&mut self) {
        self.matrices.pop();
        if let Some((content, AsideKind::Tile { size, matrix })) = self.step_back() {
            self.cell = Some(Cell {
                content,
                size,
                matrix,
            });
        }
    }

    /// An image that comes again becomes a form.
    pub(super) fn open_picture(&mut self, image: ImageId, frame: Frame) -> bool {
        let key = key(image, frame);
        match self.resources.pictures.get(&key) {
            None => {
                self.resources.pictures.insert(key, PictureUse::Once);
                self.has_form.push(false);
                true
            }
            Some(PictureUse::Once) => {
                self.has_form.push(true);
                self.step_aside(AsideKind::Picture(key, frame));
                self.only_in(frame);
                true
            }
            Some(PictureUse::Form { name, corner }) => {
                let by = (frame.x - corner.0, self.size.1 - frame.y - corner.1);
                let (name, x, y) = (name.clone(), Num(by.0), Num(by.1));
                self.write(format_args!("q\n1 0 0 1 {x} {y} cm\n/{name} Do\nQ\n"));
                false
            }
        }
    }

    pub(super) fn close_picture(&mut self) {
        if self.has_form.pop() != Some(true) {
            return;
        }
        let bounds = self.visible_bounds();
        self.matrices.pop();
        let Some((content, AsideKind::Picture(key, frame))) = self.step_back() else {
            return;
        };
        let stream = &mut self.resources.stream;
        let form = stream.shared_form(self.parts, bounds, content.as_bytes());
        if let Some(name) = self.check(form) {
            self.write(format_args!("/{name} Do\n"));
            let corner = (frame.x, self.size.1 - frame.y);
            let known = PictureUse::Form { name, corner };
            self.resources.pictures.insert(key, known);
        }
    }
}
