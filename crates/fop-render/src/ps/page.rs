//! One page of a PostScript document.

use super::encoding::{self, Encoding};
use super::Images;
use crate::paint::{self, number, Dash, Frame, Painter, Segment, Shape, TextRun};
use fop_layout::{AreaId, AreaTree};
use fop_types::font_metrics::StandardFont;
use fop_types::{Color, Length};
use std::collections::BTreeSet;

/// PostScript page builder
///
/// All positions that come in are measured from the top of the page. Only
/// `point` and `rectangle` turn them into positions of PostScript, where y grows
/// upwards.
#[derive(Debug)]
pub struct PsPage {
    pub(super) width: f64,
    pub(super) height: f64,
    pub(super) commands: Vec<String>,
    pub(super) fonts: BTreeSet<(StandardFont, Encoding)>,
    pub(super) missing: BTreeSet<char>,
    pub(super) has_images: bool,
    pub(super) has_transparency: bool,
    /// Opacity of the areas around the current position
    opacities: Vec<f64>,
}

impl PsPage {
    /// Create an empty page
    pub fn new(width: Length, height: Length) -> Self {
        Self {
            width: width.to_pt(),
            height: height.to_pt(),
            commands: Vec::new(),
            fonts: BTreeSet::new(),
            missing: BTreeSet::new(),
            has_images: false,
            has_transparency: false,
            opacities: Vec::new(),
        }
    }

    pub(super) fn paint(&mut self, tree: &AreaTree, id: AreaId, images: &Images) {
        let mut painter = PagePainter { page: self, images };
        paint::paint_children(tree, id, (0.0, 0.0), &mut painter);
    }

    fn push(&mut self, command: impl Into<String>) {
        self.commands.push(command.into());
    }

    fn point(&self, (x, y): (f64, f64)) -> String {
        format!("{} {}", number(x), number(self.height - y))
    }

    /// Lower left corner, width and height
    fn rectangle(&self, frame: Frame) -> String {
        format!(
            "{} {} {}",
            self.point((frame.x, frame.y + frame.height)),
            number(frame.width),
            number(frame.height)
        )
    }

    /// The opacity of something with this alpha value inside of the present
    /// areas; `None` if it is invisible and must not be painted at all, because
    /// it would cover what lies beneath with white.
    fn opacity(&mut self, alpha: u8) -> Option<f64> {
        let opacity = f64::from(alpha) / 255.0 * self.opacities.iter().product::<f64>();
        if opacity <= 0.0 {
            return None;
        }
        self.has_transparency |= opacity < 1.0;
        Some(opacity)
    }

    fn set_color(&mut self, color: Color, opacity: f64) {
        let part = |c: u8| number(f64::from(c) / 255.0 * opacity + 1.0 - opacity);
        self.push(format!(
            "{} {} {} RGB",
            part(color.r),
            part(color.g),
            part(color.b)
        ));
    }

    fn fill_rectangle(&mut self, frame: Frame) {
        if frame.width > 0.0 && frame.height > 0.0 {
            self.push(format!("{} frect", self.rectangle(frame)));
        }
    }

    pub(super) fn add_shape(&mut self, shape: &Shape) {
        let (Shape::Rectangle { color, .. }
        | Shape::Path { color, .. }
        | Shape::Line { color, .. }) = shape;
        let Some(opacity) = self.opacity(color.a) else {
            return;
        };
        match shape {
            Shape::Rectangle { frame, color } => {
                self.set_color(*color, opacity);
                self.fill_rectangle(*frame);
            }
            Shape::Path { segments, color } => {
                self.set_color(*color, opacity);
                let path: Vec<String> = segments
                    .iter()
                    .map(|segment| match *segment {
                        Segment::Move(p) => format!("{} M", self.point(p)),
                        Segment::Line(p) => format!("{} L", self.point(p)),
                        Segment::Curve(a, b, p) => {
                            format!("{} {} {} C", self.point(a), self.point(b), self.point(p))
                        }
                        Segment::Close => "CP".to_string(),
                    })
                    .collect();
                self.push(format!("NP {} eofill", path.join("\n")));
            }
            Shape::Line {
                from,
                to,
                width,
                color,
                dash,
            } => {
                self.push("gsave");
                self.set_color(*color, opacity);
                let dash = match dash {
                    Dash::Dashes { on, off } => {
                        format!("[{} {}] 0 setdash", number(*on), number(*off))
                    }
                    // Dashes of no length with round ends are dots.
                    Dash::Dots { distance } => {
                        format!("1 setlinecap [0 {}] 0 setdash", number(*distance))
                    }
                };
                self.push(format!(
                    "{} setlinewidth {dash} NP {} M {} L stroke",
                    number(*width),
                    self.point(*from),
                    self.point(*to)
                ));
                self.push("grestore");
            }
        }
    }

    pub(super) fn add_text(&mut self, run: &TextRun<'_>) {
        let Some(opacity) = self.opacity(run.color.a) else {
            return;
        };
        let font_size = number(run.font_size);
        if font_size == "0" {
            // Nothing to be seen, and `show` stops the whole document with an
            // error if the font matrix cannot be inverted.
            return;
        }
        let encoded = encoding::encode(run.face, run.text);
        self.missing.extend(&encoded.missing);
        self.set_color(run.color, opacity);
        self.push(format!("{} M", self.point((run.x, run.baseline))));
        for part in &encoded.parts {
            self.fonts.insert((part.font, part.encoding));
            let font = font_name(part.font, part.encoding);
            self.push(format!("/{font} {font_size} FN"));
            let text = encoding::literal(&part.bytes);
            let (word, letter) = (number(run.word_spacing), number(run.letter_spacing));
            self.push(if word == "0" && letter == "0" {
                format!("{text} SH")
            } else {
                // Code 32 is not a space in the second vector.
                let word = match part.encoding {
                    Encoding::WinAnsi | Encoding::BuiltIn => word,
                    Encoding::Extended => "0".to_string(),
                };
                format!("{word} 0 32 {letter} 0 {text} awidthshow")
            });
        }
        for frame in run.decoration_frames() {
            self.fill_rectangle(frame);
        }
    }
}

/// The name of a font with one of our encoding vectors.
pub(super) fn font_name(font: StandardFont, encoding: Encoding) -> String {
    match encoding.name() {
        Some(encoding) => format!("{}-{encoding}", font.name()),
        None => font.name().to_string(),
    }
}

/// The commands that paint the page, without setup and `showpage`
impl std::fmt::Display for PsPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(f, "gsave")?;
        for command in &self.commands {
            writeln!(f, "{command}")?;
        }
        writeln!(f, "grestore")
    }
}

struct PagePainter<'a> {
    page: &'a mut PsPage,
    images: &'a Images,
}

impl Painter for PagePainter<'_> {
    fn begin_clip(&mut self, frame: Frame) {
        let rectangle = self.page.rectangle(frame);
        self.page.push(format!("gsave {rectangle} rectclip"));
    }

    fn end_clip(&mut self) {
        self.page.push("grestore");
    }

    fn begin_opacity(&mut self, opacity: f64) {
        self.page.opacities.push(opacity);
    }

    fn end_opacity(&mut self) {
        self.page.opacities.pop();
    }

    // Paper has no links.
    fn begin_link(&mut self, _destination: &str) {}
    fn end_link(&mut self) {}

    fn shape(&mut self, shape: &Shape) {
        self.page.add_shape(shape);
    }

    fn text(&mut self, run: &TextRun<'_>) {
        self.page.add_text(run);
    }

    fn image(&mut self, area: AreaId, frame: Frame) {
        let Some(image) = self.images.get(&area) else {
            return;
        };
        let (width, height) = (number(frame.width), number(frame.height));
        if [&width, &height].iter().any(|side| *side == "0") {
            return;
        }
        let Some(opacity) = self.page.opacity(255) else {
            return;
        };
        self.page.has_images = true;
        let corner = self.page.point((frame.x, frame.y + frame.height));
        self.page
            .push(format!("gsave {corner} translate {width} {height} scale"));
        self.page.push(image.program(opacity).trim_end());
        self.page.push("grestore");
    }
}
