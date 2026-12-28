//! One page of a PostScript document.

use super::encoding::{self, Encoding};
use super::fonts::{EmbeddedFont, Fonts, PsFont, Shown};
use super::image::PsImage;
use super::vector::{self, Cell};
use super::Images;
use crate::engine::Conversion;
use crate::paint::{
    self, end_of_dots, factor, number, Dash, Frame, Item, Lines, LinkArea, Matrix, Painter,
    Picture, Segment, Shape, TextRun, Tiles,
};
use crate::paint::{Abilities, Brush, Group, Line};
use fop_fonts::{FontKey, PlacedGlyph, ShapedLine};
use fop_layout::{AreaId, AreaTree};
use fop_resources::ImageId;
use fop_types::font_metrics::StandardFont;
use fop_types::{Color, FopError, Length};
use std::collections::BTreeSet;
use std::rc::Rc;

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
    pub(super) fonts: BTreeSet<PsFont>,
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

    pub(super) fn paint(
        &mut self,
        tree: &AreaTree,
        id: AreaId,
        (images, lines, fonts): (&mut Images, &Lines, &mut Fonts),
    ) {
        let mut painter = PagePainter {
            page: self,
            images,
            fonts,
            number: 0,
            open: Vec::new(),
            cell: None,
            error: None,
        };
        paint::paint_children(tree, id, (0.0, 0.0), lines, &mut painter);
    }

    pub(super) fn push(&mut self, command: impl Into<String>) {
        self.commands.push(command.into());
    }

    pub(super) fn point(&self, (x, y): (f64, f64)) -> String {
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
    pub(super) fn opacity(&mut self, alpha: u8) -> Option<f64> {
        let opacity = f64::from(alpha) / 255.0 * self.opacities.iter().product::<f64>();
        if opacity <= 0.0 {
            return None;
        }
        self.has_transparency |= opacity < 1.0;
        Some(opacity)
    }

    pub(super) fn set_color(&mut self, color: Color, opacity: f64) {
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
                let mut end = *to;
                let dash = match dash {
                    Dash::Dashes { on, off } => {
                        format!("[{} {}] 0 setdash", number(*on), number(*off))
                    }
                    // Dashes of no length with round ends are dots.
                    Dash::Dots { distance } => {
                        end = end_of_dots(*from, *to, *distance);
                        format!("1 setlinecap [0 {}] 0 setdash", number(*distance))
                    }
                };
                self.push(format!(
                    "{} setlinewidth {dash} NP {} M {} L stroke",
                    number(*width),
                    self.point(*from),
                    self.point(end)
                ));
                self.push("grestore");
            }
        }
    }

    pub(super) fn add_text(&mut self, run: &TextRun<'_>, fonts: &Fonts) {
        let Some(opacity) = self.opacity(run.color.a) else {
            return;
        };
        if number(run.size) == "0" {
            // Nothing to be seen, and `show` stops the whole document with an
            // error if the font matrix cannot be inverted.
            return;
        }
        self.set_color(run.color, opacity);
        let mut is_backwards = false;
        let mut texts: Vec<Shown> = Vec::new();
        let mut marks = Vec::new();
        run.items(|item| match item {
            Item::Run { backwards, .. } => is_backwards = backwards,
            // The character for objects in a text has no appearance.
            Item::Object { .. } | Item::Hint(..) => {}
            Item::Cluster(glyphs, text) => {
                for (index, glyph) in glyphs.iter().enumerate() {
                    let code = fonts.code(glyphs, index, text, is_backwards);
                    let Some(code) = code else {
                        self.missing.extend(text.chars());
                        let place = (glyph.x.to_pt(), glyph.y.to_pt());
                        marks.push(run.mark(place, glyph.advance.to_pt(), glyph.size.to_pt()));
                        continue;
                    };
                    if is_filler(glyph, glyphs) {
                        continue;
                    }
                    let size = glyph.size.to_pt();
                    let (x, y) = (run.x + glyph.x.to_pt(), run.baseline - glyph.y.to_pt());
                    let end = x + glyph.advance.to_pt();
                    if let (Some(shown), Some(width)) = (texts.last_mut(), code.width) {
                        let is_same =
                            (shown.font, shown.size, shown.y) == (code.font, glyph.size, y);
                        if let Some(widths) = shown.widths.as_mut().filter(|_| is_same) {
                            shown.places.pop();
                            shown.places.extend([x, end]);
                            shown.bytes.push(code.byte);
                            widths.push(width * size);
                            continue;
                        }
                    }
                    texts.push(Shown {
                        font: code.font,
                        size: glyph.size,
                        places: vec![x, end],
                        y,
                        bytes: vec![code.byte],
                        widths: code.width.map(|width| vec![width * size]),
                    });
                }
            }
        });
        let mut last = None;
        for shown in &texts {
            self.push(format!("{} M", self.point((shown.places[0], shown.y))));
            self.fonts.insert(shown.font);
            if last.replace((shown.font, shown.size)) != Some((shown.font, shown.size)) {
                let name = font_name(shown.font, &fonts.embedded);
                self.push(format!("/{name} {} FN", number(shown.size.to_pt())));
            }
            self.show(shown);
        }
        for mark in &marks {
            self.add_shape(mark);
        }
        let mut last = run.color;
        for (frame, color) in run.decoration_frames() {
            if last != color {
                if let Some(opacity) = self.opacity(color.a) {
                    self.set_color(color, opacity);
                    last = color;
                }
            }
            self.fill_rectangle(frame);
        }
    }

    fn show(&mut self, shown: &Shown) {
        let text = encoding::literal(&shown.bytes);
        let Some(distances) = shown.distances() else {
            self.push(format!("{text} SH"));
            return;
        };
        if let (None, [width]) = (&shown.widths, distances.as_slice()) {
            self.push(format!("{text} {} SQ", number(*width)));
            return;
        }
        // Lines have at most 255 characters.
        let distances: Vec<String> = distances.into_iter().map(number).collect();
        let distances: Vec<String> = distances.chunks(16).map(|line| line.join(" ")).collect();
        let separator = if text.len() > 100 { "\n" } else { " " };
        self.push(format!("{text}{separator}[{}] xshow", distances.join("\n")));
    }
}

/// The space that a standard font shows for a character without width in a group
fn is_filler(glyph: &PlacedGlyph<'_>, cluster: &[PlacedGlyph<'_>]) -> bool {
    let is_space = matches!(glyph.font, FontKey::Standard(_)) && glyph.glyph.0 == 32;
    cluster.len() > 1 && glyph.advance == Length::ZERO && is_space
}

/// The name of a font of the document.
pub(super) fn font_name(font: PsFont, embedded: &[EmbeddedFont]) -> String {
    match font {
        PsFont::Standard(font, encoding) => encoded_name(font, encoding),
        PsFont::Embedded(index) => embedded
            .get(index)
            .map_or_else(String::new, |font| font.name.clone()),
    }
}

/// The name of a font with one of our encoding vectors.
pub(super) fn encoded_name(font: StandardFont, encoding: Encoding) -> String {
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

pub(super) struct PagePainter<'a> {
    pub page: &'a mut PsPage,
    pub images: &'a mut Images,
    pub fonts: &'a mut Fonts,
    /// Of the page
    pub number: usize,
    /// The cells that are being painted, and the last one
    pub open: Vec<Cell>,
    pub cell: Option<Cell>,
    pub error: Option<FopError>,
}

impl PagePainter<'_> {
    /// Notes that there is an image and begins a graphics state for it. `None` if it cannot
    /// be shown, would be invisible, or has no size.
    fn begin_image(&mut self, image: Picture, frame: Frame) -> Option<(Rc<PsImage>, f64)> {
        let sides = [frame.width, frame.height].map(number);
        if self.error.is_some() || sides.iter().any(|side| side == "0") {
            return None;
        }
        let image = match self.images.find(image) {
            Ok(image) => image?,
            Err(error) => {
                self.error.get_or_insert(error);
                return None;
            }
        };
        let opacity = self.page.opacity(255)?;
        self.page.has_images = true;
        Some((image, opacity))
    }

    /// Paints an image that fills the unit square.
    pub(super) fn place(&mut self, frame: Frame, program: &str) {
        let (width, height) = (number(frame.width), number(frame.height));
        let corner = self.page.point((frame.x, frame.y + frame.height));
        self.page
            .push(format!("gsave {corner} translate {width} {height} scale"));
        self.page.push(program.trim_end());
        self.page.push("grestore");
    }

    pub(super) fn whole_image(&mut self, image: Picture, frame: Frame) {
        if let Some((image, opacity)) = self.begin_image(image, frame) {
            self.place(frame, &image.program(opacity));
        }
    }
}

impl Painter for PagePainter<'_> {
    fn begin_clip(&mut self, frame: Frame) {
        let rectangle = self.page.rectangle(frame);
        self.page.push(format!("gsave {rectangle} rectclip"));
    }

    fn end_clip(&mut self) {
        self.page.push("grestore");
    }

    fn begin_transform(&mut self, matrix: Matrix) {
        let matrix = paint::upwards(matrix, self.page.height).map(factor);
        self.page
            .push(format!("gsave [{}] concat", matrix.join(" ")));
    }

    fn end_transform(&mut self) {
        self.page.push("grestore");
    }

    fn begin_opacity(&mut self, opacity: f64) {
        self.page.opacities.push(opacity);
    }

    fn end_opacity(&mut self) {
        self.page.opacities.pop();
    }

    // Paper has no links.
    fn begin_link(&mut self, _link: &LinkArea<'_>) {}
    fn end_link(&mut self) {}

    fn shape(&mut self, shape: &Shape) {
        self.page.add_shape(shape);
    }

    fn text(&mut self, run: &TextRun<'_>) {
        self.page.add_text(run, self.fonts);
    }

    fn image(&mut self, image: Picture, frame: Frame) {
        self.whole_image(image, frame);
    }

    fn abilities(&self) -> Abilities {
        vector::ABILITIES
    }

    fn fonts(&mut self, conversion: &Conversion, _image: ImageId, lines: &[ShapedLine]) {
        let added = self.fonts.collect_more(conversion, lines, self.number);
        if let Err(error) = added {
            self.error.get_or_insert(error);
        }
    }

    fn fill(&mut self, path: &[Segment], is_even_odd: bool, brush: Brush<'_>) {
        self.fill_path(path, is_even_odd, brush);
    }

    fn stroke(&mut self, path: &[Segment], line: &Line, brush: Brush<'_>) {
        self.stroke_path(path, line, brush);
    }

    fn begin_clip_path(&mut self, path: &[Segment], is_even_odd: bool) {
        self.clip_path(path, is_even_odd);
    }

    fn begin_group(&mut self, group: &Group) {
        self.begin_opacity(group.opacity);
    }

    fn end_group(&mut self) {
        self.end_opacity();
    }

    fn begin_tile(&mut self, size: (f64, f64), matrix: Matrix) {
        self.open_tile(size, matrix);
    }

    fn end_tile(&mut self) {
        self.close_tile();
    }

    fn pixels(&mut self, image: ImageId, frame: Frame) {
        self.picture(image, frame);
    }

    fn tiles(&mut self, image: ImageId, tiles: &Tiles) {
        let first = tiles.first;
        let Some((image, opacity)) = self.begin_image(Picture::Id(image), first) else {
            return;
        };
        let area = self.page.rectangle(tiles.area);
        let corner = self.page.point((first.x, first.y + first.height));
        self.page.push(format!("gsave {corner} translate"));
        let program = image.pattern(opacity, (first.width, first.height));
        self.page.push(program.trim_end());
        // The pattern stays where it is.
        let back = [first.x, self.page.height - first.y - first.height].map(|by| number(-by));
        self.page.push(format!(
            "{} translate {area} rectfill grestore",
            back.join(" ")
        ));
    }
}
