//! The parts of SVG images as elements

use super::{color_attribute, fill, path_data, PagePainter, SvgPage};
use crate::paint::{
    factor, number, Abilities, Brush, Course, Gradient, Group, Line, Matrix, Segment, Spread,
    TileUse,
};
use std::fmt::Write;

/// Pixels for a point of a part that has to become pixels
const RESOLUTION: f64 = 300.0 / 72.0;

/// The region of a mask in both directions. It has to be larger than each page, also where
/// the coordinates are turned.
const FAR: f64 = 100_000.0;

pub(super) const ABILITIES: Abilities = Abilities {
    vectors: true,
    masks: true,
    transparency: true,
    blend: |_| true,
    tiles: TileUse::All,
    is_raster: false,
    resolution: RESOLUTION,
};

fn matrix_value(matrix: Matrix) -> String {
    format!("matrix({})", matrix.map(factor).join(" "))
}

/// The attributes of a line, without its colour
fn line_attributes(line: &Line) -> String {
    let mut attributes = format!(r#" stroke-width="{}""#, number(line.width));
    let cap = match line.cap {
        usvg::LineCap::Butt => None,
        usvg::LineCap::Round => Some("round"),
        usvg::LineCap::Square => Some("square"),
    };
    let join = match line.join {
        // Few viewers know "miter-clip"; they take it for the initial value.
        usvg::LineJoin::Miter => None,
        usvg::LineJoin::MiterClip => Some("miter-clip"),
        usvg::LineJoin::Round => Some("round"),
        usvg::LineJoin::Bevel => Some("bevel"),
    };
    let has_miter = matches!(line.join, usvg::LineJoin::Miter | usvg::LineJoin::MiterClip);
    let miter = has_miter.then(|| number(line.miter_limit));
    let dashes: Vec<String> = line.dashes.iter().copied().map(number).collect();
    let dashes = (!dashes.is_empty()).then(|| dashes.join(" "));
    let offset = (line.offset != 0.0).then(|| number(line.offset));
    for (name, value) in [
        ("linecap", cap.map(String::from)),
        ("linejoin", join.map(String::from)),
        ("miterlimit", miter.filter(|limit| limit != "4")),
        ("dasharray", dashes.clone()),
        ("dashoffset", offset.filter(|_| dashes.is_some())),
    ] {
        if let Some(value) = value {
            let _ = write!(attributes, r#" stroke-{name}="{value}""#);
        }
    }
    attributes
}

fn blend_name(mode: usvg::BlendMode) -> Option<&'static str> {
    Some(match mode {
        usvg::BlendMode::Normal => return None,
        usvg::BlendMode::Multiply => "multiply",
        usvg::BlendMode::Screen => "screen",
        usvg::BlendMode::Overlay => "overlay",
        usvg::BlendMode::Darken => "darken",
        usvg::BlendMode::Lighten => "lighten",
        usvg::BlendMode::ColorDodge => "color-dodge",
        usvg::BlendMode::ColorBurn => "color-burn",
        usvg::BlendMode::HardLight => "hard-light",
        usvg::BlendMode::SoftLight => "soft-light",
        usvg::BlendMode::Difference => "difference",
        usvg::BlendMode::Exclusion => "exclusion",
        usvg::BlendMode::Hue => "hue",
        usvg::BlendMode::Saturation => "saturation",
        usvg::BlendMode::Color => "color",
        usvg::BlendMode::Luminosity => "luminosity",
        usvg::BlendMode::PlusLighter => "plus-lighter",
    })
}

impl SvgPage {
    fn new_id(&mut self, kind: &str) -> String {
        self.definitions += 1;
        format!("{}{kind}-v{}", self.id_prefix, self.definitions)
    }

    fn gradient(&mut self, gradient: &Gradient, matrix: Matrix) -> String {
        let id = self.new_id("gradient");
        let (name, course) = match gradient.course {
            Course::Linear => (
                "linearGradient",
                r#"x1="0" y1="0" x2="1" y2="0""#.to_string(),
            ),
            Course::Radial(x, y, r) => {
                let mut course = r#"cx="0" cy="0" r="1""#.to_string();
                if (x, y) != (0.0, 0.0) {
                    let _ = write!(course, r#" fx="{}" fy="{}""#, factor(x), factor(y));
                }
                if r > 0.0 {
                    let _ = write!(course, r#" fr="{}""#, factor(r));
                }
                ("radialGradient", course)
            }
        };
        let spread = match gradient.spread {
            Spread::Pad => "",
            Spread::Reflect => r#" spreadMethod="reflect""#,
            Spread::Repeat => r#" spreadMethod="repeat""#,
        };
        let matrix = matrix_value(matrix);
        let mut element = format!(
            r#"<{name} id="{id}" gradientUnits="userSpaceOnUse" {course}{spread} gradientTransform="{matrix}">"#
        );
        for (at, color) in &gradient.stops {
            let color = color_attribute("stop", color);
            let _ = write!(element, r#"<stop offset="{}"{color} />"#, factor(*at));
        }
        let _ = write!(element, "</{name}>");
        self.push(element);
        id
    }

    /// The attributes that fill something, or paint a line
    fn paint_attributes(&mut self, name: &str, brush: Brush<'_>) -> Option<String> {
        let id = match brush {
            Brush::Color(color) if name == "fill" => return Some(fill(&color)),
            Brush::Color(color) => return Some(color_attribute(name, &color)),
            Brush::Gradient(gradient, matrix, _) => self.gradient(gradient, matrix),
            Brush::Tile => self.tile.clone()?,
        };
        Some(format!(r#" {name}="url(#{id})""#))
    }
}

impl PagePainter<'_> {
    pub(super) fn fill_path(&mut self, path: &[Segment], is_even_odd: bool, brush: Brush<'_>) {
        if let Some(paint) = self.graphics.paint_attributes("fill", brush) {
            let rule = if is_even_odd {
                r#" fill-rule="evenodd""#
            } else {
                ""
            };
            let data = path_data(path);
            self.graphics
                .push(format!(r#"<path d="{data}"{rule}{paint} />"#));
        }
    }

    pub(super) fn stroke_path(&mut self, path: &[Segment], line: &Line, brush: Brush<'_>) {
        if let Some(paint) = self.graphics.paint_attributes("stroke", brush) {
            let (data, line) = (path_data(path), line_attributes(line));
            self.graphics
                .push(format!(r#"<path d="{data}" fill="none"{line}{paint} />"#));
        }
    }

    pub(super) fn clip_path(&mut self, path: &[Segment], is_even_odd: bool) {
        let id = self.graphics.new_id("clip");
        let rule = if is_even_odd {
            r#" clip-rule="evenodd""#
        } else {
            ""
        };
        let data = path_data(path);
        self.graphics.push(format!(
            r#"<clipPath id="{id}"><path d="{data}"{rule} /></clipPath>"#
        ));
        self.graphics.push(format!(r#"<g clip-path="url(#{id})">"#));
    }

    pub(super) fn group(&mut self, group: &Group) {
        let mut element = "<g".to_string();
        if group.opacity < 1.0 {
            let _ = write!(element, r#" opacity="{}""#, number(group.opacity));
        }
        let mask = self.graphics.mask.take().filter(|_| group.is_masked);
        if let Some(mask) = mask {
            let _ = write!(element, r#" mask="url(#{mask})""#);
        }
        element.push_str(r#" style="isolation:isolate"#);
        if let Some(name) = blend_name(group.blend) {
            let _ = write!(element, ";mix-blend-mode:{name}");
        }
        element.push_str(r#"">"#);
        self.graphics.push(element);
    }

    pub(super) fn open_mask(&mut self) {
        let id = self.graphics.new_id("mask");
        let (start, size) = (number(-FAR), number(2.0 * FAR));
        self.graphics.push(format!(
            r#"<mask id="{id}" maskUnits="userSpaceOnUse" x="{start}" y="{start}" width="{size}" height="{size}">"#
        ));
        self.graphics.open.push(id);
    }

    pub(super) fn close_mask(&mut self) {
        self.graphics.push("</mask>".to_string());
        self.graphics.mask = self.graphics.open.pop();
    }

    pub(super) fn open_tile(&mut self, (width, height): (f64, f64), matrix: Matrix) {
        let id = self.graphics.new_id("pattern");
        let matrix = matrix_value(matrix);
        self.graphics.push(format!(
            r#"<pattern id="{id}" patternUnits="userSpaceOnUse" x="0" y="0" width="{}" height="{}" patternTransform="{matrix}">"#,
            factor(width),
            factor(height)
        ));
        self.graphics.open.push(id);
    }

    pub(super) fn close_tile(&mut self) {
        self.graphics.push("</pattern>".to_string());
        self.graphics.tile = self.graphics.open.pop();
    }
}
