//! SVG rendering backend
//!
//! Text is written as `<text>`, so it can be searched and copied, but it is
//! shown with the fonts of the viewer. The letters have the places that layout has
//! given them, and `font-family` names the font that was measured, or fonts with the
//! widths of the standard ones.

use crate::engine::Conversion;
use crate::image_pixels::{self, DocumentImages, LoadedImage};
use crate::paint::{
    self, end_of_dots, factor, number, push_number, Dash, Frame, Lines, LinkArea, Matrix, Painter,
    Picture, Segment, Shape, Target, TextRun, Tiles,
};
use crate::paint::{Abilities, Brush, Group, Line};
use fop_core::FoTree;
use fop_layout::{Area, AreaId, AreaTree};
use fop_resources::{ImageId, Orientation};
use fop_types::{Color, FopError, Length, Result};

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write;
use std::sync::Arc;

mod page;
mod text;
mod vector;

pub use page::SvgPageSink;

/// Space between two pages in a document that holds several, in points.
const PAGE_GAP: f64 = 10.0;

/// SVG renderer
#[derive(Debug, Default)]
pub struct SvgRenderer {
    /// The one of the layout
    conversion: Option<Conversion>,
}

impl SvgRenderer {
    /// Create a new SVG renderer for text in the standard 14 fonts
    pub fn new() -> Self {
        Self::default()
    }

    /// Create a renderer for the document of this conversion, which must also be the one
    /// of the layout.
    pub fn for_conversion(conversion: &Conversion) -> Self {
        Self {
            conversion: Some(conversion.clone()),
        }
    }

    fn lines(&self, area_tree: &AreaTree) -> Result<Lines> {
        match &self.conversion {
            Some(conversion) => Lines::collect(conversion, area_tree),
            None => Lines::collect(&Conversion::standard(), area_tree),
        }
    }

    /// Lays out a document. The result can be written as one SVG document with the pages below
    /// each other, and has the [pages](SvgDocument::pages) to be written alone.
    ///
    /// # Errors
    ///
    /// Those of [`Conversion::lay_out`]
    pub fn convert(&self, fo_tree: &FoTree) -> Result<SvgDocument> {
        let conversion = self.conversion.clone();
        let conversion = conversion.unwrap_or_else(Conversion::standard);
        let mut document = SvgDocument::new();
        let mut sink = SvgPageSink::new(fo_tree, &conversion, |_, page| {
            document.add_page(page);
            Ok(())
        });
        conversion.lay_out(fo_tree, &mut sink)?;
        sink.finish()?;
        Ok(document)
    }

    /// Render all pages to one SVG document, one below the other.
    ///
    /// SVG has no notion of pages. Files should hold one page each, for which
    /// there is [`Self::render_to_svg_pages`].
    pub fn render_to_svg(&self, area_tree: &AreaTree) -> Result<String> {
        let mut images = Images::collect(area_tree)?;
        let lines = self.lines(area_tree)?;
        let mut document = SvgDocument::new();
        for page in render_pages(area_tree, &mut images, &lines) {
            document.add_page(page);
        }
        Ok(document.to_string())
    }

    /// Takes the pages of the layout engine as they are finished and calls `each` with the
    /// index of a page and the page.
    ///
    /// [`SvgGraphics::to_document`] makes a file of a page; [`SvgDocument`] can hold all of
    /// them. `fo_tree` and the conversion have to be those of the layout. A page with content
    /// that depends on later pages, such as their number, waits for it, and so do those
    /// after it. At the end, [`SvgPageSink::finish`] has to be called.
    pub fn stream<'a, F: FnMut(usize, SvgGraphics) -> Result<()>>(
        &self,
        fo_tree: &'a FoTree,
        each: F,
    ) -> SvgPageSink<'a, F> {
        let conversion = self.conversion.clone();
        let conversion = conversion.unwrap_or_else(Conversion::standard);
        SvgPageSink::new(fo_tree, &conversion, each)
    }

    /// Render every page to an SVG document of its own.
    pub fn render_to_svg_pages(&self, area_tree: &AreaTree) -> Result<Vec<String>> {
        let mut images = Images::collect(area_tree)?;
        let lines = self.lines(area_tree)?;
        Ok(render_pages(area_tree, &mut images, &lines)
            .map(|page| page.to_document())
            .collect())
    }
}

/// The pages one after the other, so that a caller need not hold them all.
fn render_pages<'a>(
    area_tree: &'a AreaTree,
    images: &'a mut Images,
    lines: &'a Lines,
) -> impl Iterator<Item = SvgGraphics> + 'a {
    paint::pages(area_tree)
        .enumerate()
        .map(move |(index, (id, area))| {
            render_page(area_tree, index + 1, (id, area), images, lines)
        })
}

fn render_page(
    area_tree: &AreaTree,
    page_number: usize,
    (id, area): (AreaId, &Area),
    images: &mut Images,
    lines: &Lines,
) -> SvgGraphics {
    let mut graphics = SvgGraphics::new(area.width(), area.height());
    // Identifiers must be unique when pages are put into one document.
    graphics.id_prefix = format!("p{page_number}-");
    let mut painter = PagePainter {
        graphics: &mut graphics,
        images,
        conversion: lines.conversion(),
        links: Vec::new(),
        ids: &HashMap::new(),
        targets: BTreeSet::new(),
        lost: Vec::new(),
        error: None,
    };
    // Nothing can fail: the images are converted.
    paint::paint_children(area_tree, id, (0.0, 0.0), lines, &mut painter);
    graphics
}

/// An image as a page shows it: its number and how the picture has to be turned
type ImageUse = (usize, Orientation);

/// The images of a document as data URIs. Equal images are kept once.
#[derive(Debug, Default)]
struct Images {
    store: DocumentImages,
    uris: Vec<Arc<str>>,
    of_area: HashMap<AreaId, ImageUse>,
    known: HashMap<ImageId, Option<ImageUse>>,
}

impl Images {
    /// Those of an area tree. Images that cannot be decoded are reported and left out.
    fn collect(area_tree: &AreaTree) -> Result<Self> {
        let mut all = Self::default();
        let uris = &mut all.uris;
        let convert = |images: &DocumentImages, image: &LoadedImage| convert(images, image, uris);
        all.of_area = all.store.convert(area_tree, &mut all.known, convert)?;
        Ok(all)
    }

    /// Those that layout has loaded, each converted when it is used first
    fn of(conversion: &Conversion) -> Self {
        Self {
            store: DocumentImages::of(conversion),
            ..Self::default()
        }
    }

    /// `None` if the image cannot be shown.
    fn find(&mut self, image: Picture) -> Result<Option<ImageUse>> {
        match image {
            Picture::Area(area) => Ok(self.of_area.get(&area).copied()),
            Picture::Id(id) => {
                let uris = &mut self.uris;
                let convert =
                    |images: &DocumentImages, image: &LoadedImage| convert(images, image, uris);
                self.store.converted(id, &mut self.known, convert)
            }
        }
    }
}

fn convert(
    images: &DocumentImages,
    image: &LoadedImage,
    uris: &mut Vec<Arc<str>>,
) -> Result<ImageUse> {
    let (media_type, file) = image_pixels::portable_file(images, image)?;
    let uri = format!("data:{media_type};base64,{}", base64_encode(&file));
    uris.push(uri.into());
    Ok((uris.len() - 1, image.info.orientation))
}

/// Paints the areas of a page.
struct PagePainter<'a> {
    graphics: &'a mut SvgGraphics,
    images: &'a mut Images,
    conversion: &'a Conversion,
    /// For every open link, whether an element was written for it
    links: Vec<bool>,
    /// Where the objects with an id are on this page
    ids: &'a HashMap<&'a str, (f64, f64)>,
    /// The ids that links lead to
    targets: BTreeSet<String>,
    /// The targets of links that are left out
    lost: Vec<LostLink>,
    error: Option<FopError>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum LostLink {
    /// To an object on another page
    Id,
    Uri(String),
}

impl PagePainter<'_> {
    /// The image, unless there is an error, which ends the page
    fn find(&mut self, image: Picture) -> Option<(usize, Arc<str>, Orientation)> {
        match self.images.find(image) {
            Ok(found) => {
                let (index, orientation) = found?;
                let uri = self.images.uris.get(index)?;
                Some((index, Arc::clone(uri), orientation))
            }
            Err(error) => {
                self.error.get_or_insert(error);
                None
            }
        }
    }
}

/// Whether a link can be written. Browsers run "javascript:", so it is only one of the
/// harmless schemes.
fn is_harmless(uri: &str) -> bool {
    uri.split_once(':').is_some_and(|(scheme, _)| {
        ["http", "https", "mailto", "ftp", "tel"]
            .iter()
            .any(|known| scheme.eq_ignore_ascii_case(known))
    })
}

impl Painter for PagePainter<'_> {
    fn begin_clip(&mut self, frame: Frame) {
        self.graphics.begin_clip(frame);
    }

    fn end_clip(&mut self) {
        self.graphics.end_clip();
    }

    fn begin_opacity(&mut self, opacity: f64) {
        self.graphics
            .push(format!(r#"<g opacity="{}">"#, number(opacity)));
    }

    fn end_opacity(&mut self) {
        self.graphics.push("</g>".to_string());
    }

    fn begin_transform(&mut self, matrix: Matrix) {
        let matrix = matrix.map(factor).join(" ");
        self.graphics
            .push(format!(r#"<g transform="matrix({matrix})">"#));
    }

    fn end_transform(&mut self) {
        self.graphics.push("</g>".to_string());
    }

    fn begin_link(&mut self, link: &LinkArea<'_>) {
        let target = match link.target {
            // The area tree does not say where an internal destination is.
            Target::Trait(value) => is_harmless(value).then(|| escape_xml(value)),
            Target::Uri(uri) if is_harmless(uri) => Some(escape_xml(uri)),
            Target::Uri(uri) => {
                self.lost.push(LostLink::Uri(uri.to_string()));
                None
            }
            Target::Id(id) if self.ids.contains_key(id) => {
                self.targets.insert(id.to_string());
                Some(format!("#{}", escape_xml(&self.graphics.name_of(id))))
            }
            Target::Id(_) => {
                self.lost.push(LostLink::Id);
                None
            }
        };
        self.links.push(target.is_some());
        if let Some(target) = target {
            self.graphics.push(format!(r#"<a xlink:href="{target}">"#));
            // The rectangle can be clicked where nothing is painted, too.
            if let Some(frame) = link.frame {
                let frame = frame_attributes(frame);
                self.graphics.push(format!(
                    r#"<rect {frame} fill="none" pointer-events="all" />"#
                ));
            }
        }
    }

    fn end_link(&mut self) {
        if self.links.pop() == Some(true) {
            self.graphics.push("</a>".to_string());
        }
    }

    fn shape(&mut self, shape: &Shape) {
        self.graphics.push(shape_element(shape));
    }

    fn text(&mut self, run: &TextRun<'_>) {
        let services = self.conversion.services();
        let element = text::text_element(run, services.fonts.fonts().set());
        if !element.is_empty() {
            self.graphics.push(element);
        }
        for element in text::decoration_elements(run) {
            self.graphics.push(element);
        }
    }

    fn image(&mut self, image: Picture, frame: Frame) {
        if let Some((index, uri, orientation)) = self.find(image) {
            self.graphics.place_image(index, &uri, orientation, frame);
        }
    }

    fn tiles(&mut self, image: ImageId, tiles: &Tiles) {
        if let Some((index, uri, orientation)) = self.find(Picture::Id(image)) {
            let (first, area) = (tiles.first, frame_attributes(tiles.area));
            // Viewers do not agree whether the content of a pattern counts from its `x` and
            // `y`, so these stay 0.
            let tile = Frame::new(0.0, 0.0, first.width, first.height);
            let image = self.graphics.use_image(index, &uri, orientation, tile);
            self.graphics.patterns += 1;
            let id = format!(
                "{}pattern-{}",
                self.graphics.id_prefix, self.graphics.patterns
            );
            let (tile, x, y) = (frame_attributes(tile), number(first.x), number(first.y));
            self.graphics.push(format!(
                r#"<pattern id="{id}" patternUnits="userSpaceOnUse" {tile} patternTransform="translate({x} {y})">{image}</pattern>"#
            ));
            self.graphics
                .push(format!(r#"<rect {area} fill="url(#{id})" />"#));
        }
    }

    fn abilities(&self) -> Abilities {
        vector::ABILITIES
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
        self.group(group);
    }

    fn end_group(&mut self) {
        self.graphics.push("</g>".to_string());
    }

    fn begin_mask(&mut self) {
        self.open_mask();
    }

    fn end_mask(&mut self) {
        self.close_mask();
    }

    fn begin_tile(&mut self, size: (f64, f64), matrix: Matrix) {
        self.open_tile(size, matrix);
    }

    fn end_tile(&mut self) {
        self.close_tile();
    }
}

fn shape_element(shape: &Shape) -> String {
    match shape {
        Shape::Rectangle { frame, color } => {
            format!("<rect {}{} />", frame_attributes(*frame), fill(color))
        }
        Shape::Path { segments, color } => {
            let data = path_data(segments);
            format!(r#"<path d="{data}" fill-rule="evenodd"{} />"#, fill(color))
        }
        Shape::Line {
            from,
            to,
            width,
            color,
            dash,
        } => {
            let mut end = *to;
            let dash = match dash {
                Dash::Dashes { on, off } => {
                    format!(r#"stroke-dasharray="{} {}""#, number(*on), number(*off))
                }
                // Dashes of (almost) no length with round ends are dots.
                Dash::Dots { distance } => {
                    end = end_of_dots(*from, *to, *distance);
                    format!(
                        r#"stroke-dasharray="0.001 {}" stroke-linecap="round""#,
                        number(distance - 0.001)
                    )
                }
            };
            format!(
                r#"<line x1="{}" y1="{}" x2="{}" y2="{}" stroke-width="{}" {dash}{} />"#,
                number(from.0),
                number(from.1),
                number(end.0),
                number(end.1),
                number(*width),
                color_attribute("stroke", color)
            )
        }
    }
}

/// The value of the attribute `d`
fn path_data(segments: &[Segment]) -> String {
    let mut data = String::with_capacity(16 * segments.len());
    let mut add = |command: char, points: &[(f64, f64)]| {
        data.push(command);
        for (number, &(x, y)) in points.iter().enumerate() {
            if number > 0 {
                data.push(' ');
            }
            push_number(&mut data, x);
            data.push(' ');
            push_number(&mut data, y);
        }
    };
    for segment in segments {
        match *segment {
            Segment::Move(p) => add('M', &[p]),
            Segment::Line(p) => add('L', &[p]),
            Segment::Curve(a, b, p) => add('C', &[a, b, p]),
            Segment::Close => add('Z', &[]),
        }
    }
    data
}

fn decoration_attribute(underline: bool, overline: bool, line_through: bool) -> String {
    let values: Vec<&str> = [
        (underline, "underline"),
        (overline, "overline"),
        (line_through, "line-through"),
    ]
    .into_iter()
    .filter_map(|(wanted, name)| wanted.then_some(name))
    .collect();
    if values.is_empty() {
        String::new()
    } else {
        format!(r#" text-decoration="{}""#, values.join(" "))
    }
}

/// Complete a `<text ...` tag with the text itself.
fn finish_text(mut element: String, text: &str) -> String {
    if text.starts_with(' ') || text.ends_with(' ') || text.contains("  ") {
        // Otherwise the viewer drops these spaces.
        element.push_str(r#" xml:space="preserve""#);
    }
    let _ = write!(element, ">{}</text>", escape_xml(text));
    element
}

/// SVG document builder - manages multiple pages
#[derive(Debug, Default)]
pub struct SvgDocument {
    pages: Vec<SvgGraphics>,
}

impl SvgDocument {
    /// Create a new SVG document
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a page below the present ones
    pub fn add_page(&mut self, page: SvgGraphics) {
        self.pages.push(page);
    }

    /// The pages; [`SvgGraphics::to_document`] makes a document of one of them
    pub fn pages(&self) -> &[SvgGraphics] {
        &self.pages
    }
}

impl std::fmt::Display for SvgDocument {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let [page] = self.pages.as_slice() {
            return f.write_str(&page.to_document());
        }
        let width = self.pages.iter().map(|p| p.width.to_pt());
        let width = width.fold(0.0, f64::max);
        let heights = self.pages.iter().map(|p| p.height.to_pt());
        let gaps = PAGE_GAP * self.pages.len().saturating_sub(1) as f64;
        let height = heights.sum::<f64>() + gaps;

        f.write_str(XML_DECLARATION)?;
        writeln!(f, "{}", root_element(width, height))?;
        let mut images: Vec<&(usize, Arc<str>)> =
            self.pages.iter().flat_map(|page| &page.images).collect();
        images.sort_by_key(|(index, _)| *index);
        images.dedup_by_key(|(index, _)| *index);
        write_definitions(f, images.into_iter(), &[])?;
        let mut y = 0.0;
        for (index, page) in self.pages.iter().enumerate() {
            let frame = Frame::new(0.0, y, page.width.to_pt(), page.height.to_pt());
            // An inner <svg> clips its content like the edge of the paper.
            writeln!(
                f,
                r#"<svg id="page-{}" {} viewBox="0 0 {} {}">"#,
                index + 1,
                frame_attributes(frame),
                number(frame.width),
                number(frame.height)
            )?;
            write_definitions(f, [].into_iter(), &page.gradients)?;
            page.write_elements(f)?;
            writeln!(f, "</svg>")?;
            y += frame.height + PAGE_GAP;
        }
        writeln!(f, "</svg>")
    }
}

const XML_DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n";

/// The start tag of a document of this size in points.
fn root_element(width: f64, height: f64) -> String {
    let (width, height) = (number(width), number(height));
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}pt" height="{height}pt" viewBox="0 0 {width} {height}">"#
    )
}

fn write_definitions<'a>(
    f: &mut std::fmt::Formatter<'_>,
    images: impl Iterator<Item = &'a (usize, Arc<str>)>,
    gradients: &[String],
) -> std::fmt::Result {
    let mut images = images.peekable();
    if images.peek().is_none() && gradients.is_empty() {
        return Ok(());
    }
    writeln!(f, "  <defs>")?;
    for (index, uri) in images {
        // One unit wide and high; every use scales it. The attribute with the
        // prefix is the one that both SVG 1.1 and SVG 2 readers understand.
        writeln!(
            f,
            r#"    <image id="image-{}" width="1" height="1" preserveAspectRatio="none" xlink:href="{uri}" />"#,
            index + 1
        )?;
    }
    for gradient in gradients {
        writeln!(f, "    {gradient}")?;
    }
    writeln!(f, "  </defs>")
}

/// SVG graphics builder for a single page
#[derive(Debug)]
pub struct SvgGraphics {
    width: Length,
    height: Length,
    elements: Vec<String>,
    gradients: Vec<String>,
    /// Images of the document that are used on this page
    images: Vec<(usize, Arc<str>)>,
    id_prefix: String,
    clips: usize,
    patterns: usize,
    /// Number of the definitions for SVG images
    definitions: usize,
    /// The ids of the masks and patterns that are being painted
    open: Vec<String>,
    /// The mask of the next group and the pattern of the next shape
    mask: Option<String>,
    tile: Option<String>,
}

impl SvgGraphics {
    /// Create a new SVG graphics builder
    pub fn new(width: Length, height: Length) -> Self {
        Self {
            width,
            height,
            elements: Vec::new(),
            gradients: Vec::new(),
            images: Vec::new(),
            id_prefix: String::new(),
            clips: 0,
            patterns: 0,
            definitions: 0,
            open: Vec::new(),
            mask: None,
            tile: None,
        }
    }

    fn push(&mut self, element: String) {
        self.elements.push(element);
    }

    /// Add a rectangle (for backgrounds, borders)
    #[allow(clippy::too_many_arguments)]
    pub fn add_rect(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        fill_color: Option<Color>,
        stroke: Option<Color>,
        stroke_width: Option<Length>,
        opacity: Option<f64>,
        rx: Option<Length>,
    ) {
        let mut rect = format!("<rect {}", length_attributes(x, y, width, height));
        match fill_color {
            Some(color) => rect.push_str(&fill(&color)),
            None => rect.push_str(r#" fill="none""#),
        }
        if let Some(color) = stroke {
            rect.push_str(&color_attribute("stroke", &color));
        }
        let opacity = opacity.filter(|o| (o - 1.0).abs() > f64::EPSILON);
        let rx = rx.map(Length::to_pt).filter(|rx| *rx > 0.0);
        for (name, value) in [
            ("stroke-width", stroke_width.map(Length::to_pt)),
            ("opacity", opacity),
            ("rx", rx),
        ] {
            if let Some(value) = value {
                let _ = write!(rect, r#" {name}="{}""#, number(value));
            }
        }
        rect.push_str(" />");
        self.push(rect);
    }

    /// Add text in the font of the viewer; `y` is the baseline
    pub fn add_text(
        &mut self,
        text: &str,
        x: Length,
        y: Length,
        font_size: Length,
        color: Option<Color>,
    ) {
        self.add_text_styled(text, x, y, font_size, color, None, None, None, None);
    }

    /// Add text with full styling (font-family, font-weight, font-style,
    /// text-decoration); `y` is the baseline
    #[allow(clippy::too_many_arguments)]
    pub fn add_text_styled(
        &mut self,
        text: &str,
        x: Length,
        y: Length,
        font_size: Length,
        color: Option<Color>,
        font_family: Option<&str>,
        font_weight: Option<u16>,
        font_style_italic: Option<bool>,
        text_decoration: Option<(bool, bool, bool)>,
    ) {
        let mut element = format!(
            r#"<text x="{}" y="{}" font-size="{}"{}"#,
            number(x.to_pt()),
            number(y.to_pt()),
            number(font_size.to_pt()),
            fill(&color.unwrap_or(Color::BLACK)),
        );
        if let Some(family) = font_family.filter(|family| !family.is_empty()) {
            let _ = write!(element, r#" font-family="{}""#, escape_xml(family));
        }
        if let Some(weight) = font_weight.filter(|weight| *weight != 400) {
            let _ = write!(element, r#" font-weight="{weight}""#);
        }
        if font_style_italic == Some(true) {
            element.push_str(r#" font-style="italic""#);
        }
        if let Some((underline, overline, line_through)) = text_decoration {
            element.push_str(&decoration_attribute(underline, overline, line_through));
        }
        self.push(finish_text(element, text));
    }

    /// Add a linear gradient to the defs section
    pub fn add_linear_gradient(
        &mut self,
        id: &str,
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        stops: &[(f64, Color)],
    ) {
        let mut gradient = format!(
            r#"<linearGradient id="{}" x1="{}%" y1="{}%" x2="{}%" y2="{}%">"#,
            escape_xml(id),
            x1 * 100.0,
            y1 * 100.0,
            x2 * 100.0,
            y2 * 100.0
        );
        for (offset, color) in stops {
            let _ = write!(
                gradient,
                r#"<stop offset="{}%"{}/>"#,
                offset * 100.0,
                color_attribute("stop", color)
            );
        }
        gradient.push_str("</linearGradient>");
        self.gradients.push(gradient);
    }

    /// Add a rect filled with a gradient (reference gradient by id)
    pub fn add_gradient_rect(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        gradient_id: &str,
    ) {
        self.push(format!(
            r#"<rect {} fill="url(#{})" />"#,
            length_attributes(x, y, width, height),
            escape_xml(gradient_id)
        ));
    }

    /// Add an image, stretched to the rectangle
    pub fn add_image(
        &mut self,
        data_uri: &str,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
    ) {
        self.push(format!(
            r#"<image {} preserveAspectRatio="none" xlink:href="{}" />"#,
            length_attributes(x, y, width, height),
            escape_xml(data_uri)
        ));
    }

    /// Show an image of the document, which is written only once.
    fn place_image(
        &mut self,
        index: usize,
        uri: &Arc<str>,
        orientation: Orientation,
        frame: Frame,
    ) {
        let element = self.use_image(index, uri, orientation, frame);
        self.push(element);
    }

    /// The `id` that stands for that of a formatting object
    fn name_of(&self, id: &str) -> String {
        format!("{}id-{id}", self.id_prefix)
    }

    /// The place that links to an object lead to
    fn add_target(&mut self, id: &str, (x, y): (f64, f64)) {
        let (id, x, y) = (escape_xml(&self.name_of(id)), number(x), number(y));
        self.push(format!(
            r#"<rect id="{id}" x="{x}" y="{y}" width="0" height="0" fill="none" />"#
        ));
    }

    /// The element that shows an image
    fn use_image(
        &mut self,
        index: usize,
        uri: &Arc<str>,
        orientation: Orientation,
        frame: Frame,
    ) -> String {
        if !self.images.iter().any(|(known, _)| *known == index) {
            self.images.push((index, Arc::clone(uri)));
        }
        let mut transform = format!(
            "translate({} {}) scale({} {})",
            number(frame.x),
            number(frame.y),
            number(frame.width),
            number(frame.height)
        );
        if orientation != Orientation::Normal {
            let matrix = image_pixels::turn(orientation).map(number).join(" ");
            transform.push_str(&format!(" matrix({matrix})"));
        }
        format!(
            r##"<use xlink:href="#image-{}" transform="{transform}" />"##,
            index + 1
        )
    }

    /// Add a line (for rules, borders)
    #[allow(clippy::too_many_arguments)]
    pub fn add_line(
        &mut self,
        x1: Length,
        y1: Length,
        x2: Length,
        y2: Length,
        color: Color,
        width: Length,
        style: &str,
    ) {
        let dash = match style {
            "dashed" => r#" stroke-dasharray="5,5""#,
            "dotted" => r#" stroke-dasharray="2,2""#,
            _ => "",
        };
        self.push(format!(
            r#"<line x1="{}" y1="{}" x2="{}" y2="{}"{} stroke-width="{}"{dash} />"#,
            number(x1.to_pt()),
            number(y1.to_pt()),
            number(x2.to_pt()),
            number(y2.to_pt()),
            color_attribute("stroke", &color),
            number(width.to_pt())
        ));
    }

    /// Start a clipping path
    pub fn start_clip(&mut self, x: Length, y: Length, width: Length, height: Length) {
        self.begin_clip(Frame::new(
            x.to_pt(),
            y.to_pt(),
            width.to_pt(),
            height.to_pt(),
        ));
    }

    fn begin_clip(&mut self, frame: Frame) {
        self.clips += 1;
        let id = format!("{}clip-{}", self.id_prefix, self.clips);
        self.push(format!(
            r#"<clipPath id="{id}"><rect {}/></clipPath>"#,
            frame_attributes(frame)
        ));
        self.push(format!(r#"<g clip-path="url(#{id})">"#));
    }

    /// End a clipping path
    pub fn end_clip(&mut self) {
        self.push("</g>".to_string());
    }

    /// The page as an SVG document of its own.
    pub fn to_document(&self) -> String {
        format!("{XML_DECLARATION}{self}\n")
    }

    /// Width and height in points
    pub(crate) fn size(&self) -> (f64, f64) {
        (self.width.to_pt(), self.height.to_pt())
    }

    fn write_elements(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for element in &self.elements {
            writeln!(f, "  {element}")?;
        }
        Ok(())
    }
}

/// The `<svg>` element without an XML declaration
impl std::fmt::Display for SvgGraphics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (width, height) = self.size();
        writeln!(f, "{}", root_element(width, height))?;
        write_definitions(f, self.images.iter(), &self.gradients)?;
        self.write_elements(f)?;
        write!(f, "</svg>")
    }
}

fn length_attributes(x: Length, y: Length, width: Length, height: Length) -> String {
    frame_attributes(Frame::new(
        x.to_pt(),
        y.to_pt(),
        width.to_pt(),
        height.to_pt(),
    ))
}

fn frame_attributes(frame: Frame) -> String {
    format!(
        r#"x="{}" y="{}" width="{}" height="{}""#,
        number(frame.x),
        number(frame.y),
        number(frame.width.max(0.0)),
        number(frame.height.max(0.0))
    )
}

pub(crate) fn fill(color: &Color) -> String {
    color_attribute("fill", color)
}

/// ` fill="#rrggbb"`, with ` fill-opacity` if necessary; also for `stroke` and
/// `stop`.
fn color_attribute(name: &str, color: &Color) -> String {
    let attribute = if name == "stop" { "stop-color" } else { name };
    let mut text = format!(r#" {attribute}="{}""#, color_to_svg(color));
    if color.a != 255 {
        let opacity = f64::from(color.a) / 255.0;
        let _ = write!(text, r#" {name}-opacity="{}""#, number(opacity));
    }
    text
}

/// Convert Color to SVG color string
fn color_to_svg(color: &Color) -> String {
    format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
}

/// Escape XML special characters
fn escape_xml(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            // Not allowed in XML 1.0, not even as a reference
            '\0'..='\x08' | '\x0B' | '\x0C' | '\x0E'..='\x1F' | '\u{FFFE}' | '\u{FFFF}' => {}
            c => escaped.push(c),
        }
    }
    escaped
}

/// Simple base64 encoding (without external dependency)
pub(crate) fn base64_encode(data: &[u8]) -> String {
    const CHARSET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

    let mut result = String::with_capacity(data.len().div_ceil(3) * 4);
    for group in data.chunks(3) {
        let bits = (0..3).fold(0, |bits, i| {
            bits << 8 | usize::from(group.get(i).copied().unwrap_or(0))
        });
        for i in 0..4 {
            if i <= group.len() {
                result.push(char::from(CHARSET[bits >> (18 - 6 * i) & 0x3F]));
            } else {
                result.push('=');
            }
        }
    }
    result
}

#[cfg(test)]
mod page_tests;

#[cfg(test)]
mod tests {
    use super::*;
    use fop_types::{Color, Length};

    // ── SvgRenderer ──────────────────────────────────────────────────────────

    #[test]
    fn test_svg_renderer_new() {
        let renderer = SvgRenderer::new();
        let _ = renderer; // construction must not panic
    }

    #[test]
    fn test_svg_renderer_default() {
        let _r1 = SvgRenderer::new();
        let _r2 = SvgRenderer::default();
        // both variants must be constructible
    }

    // ── SvgDocument ──────────────────────────────────────────────────────────

    #[test]
    fn test_svg_document_empty_output() {
        let doc = SvgDocument::new();
        let output = doc.to_string();
        // empty document should still produce valid SVG
        assert!(
            output.contains("<svg"),
            "empty document must have <svg element"
        );
    }

    #[test]
    fn test_svg_document_default_equals_new() {
        let doc_new = SvgDocument::new();
        let doc_default = SvgDocument::default();
        assert_eq!(doc_new.to_string(), doc_default.to_string());
    }

    #[test]
    fn test_svg_document_single_page() {
        let mut doc = SvgDocument::new();
        doc.add_page(SvgGraphics::new(
            Length::from_pt(100.0),
            Length::from_pt(80.0),
        ));
        let output = doc.to_string();
        assert!(
            output.contains("<svg"),
            "single-page document must contain <svg"
        );
        assert!(output.contains(r#"width="100pt" height="80pt" viewBox="0 0 100 80""#));
    }

    #[test]
    fn test_svg_document_multi_page_contains_svg() {
        let mut doc = SvgDocument::new();
        doc.add_page(SvgGraphics::new(
            Length::from_pt(100.0),
            Length::from_pt(80.0),
        ));
        doc.add_page(SvgGraphics::new(
            Length::from_pt(120.0),
            Length::from_pt(60.0),
        ));
        let output = doc.to_string();
        assert!(
            output.contains("<svg"),
            "multi-page document must contain <svg"
        );
        // 80 + 60 and a gap of 10
        assert!(output.contains(r#"width="120pt" height="150pt" viewBox="0 0 120 150""#));
        assert!(output.contains("page-1"), "must label first page group");
        assert!(output.contains("page-2"), "must label second page group");
    }

    #[test]
    fn test_svg_document_xml_declaration() {
        let doc = SvgDocument::new();
        let output = doc.to_string();
        assert!(
            output.starts_with("<?xml"),
            "SVG document must start with XML declaration"
        );
    }

    // ── SvgGraphics ──────────────────────────────────────────────────────────

    fn make_graphics() -> SvgGraphics {
        SvgGraphics::new(Length::from_mm(210.0), Length::from_mm(297.0))
    }

    #[test]
    fn test_svg_graphics_new_produces_svg_element() {
        let g = make_graphics();
        let output = g.to_string();
        assert!(
            output.contains("<svg"),
            "graphics must produce <svg element"
        );
        assert!(output.contains("</svg>"), "graphics must close </svg>");
    }

    #[test]
    fn test_svg_graphics_width_height_in_output() {
        let g = SvgGraphics::new(Length::from_pt(200.0), Length::from_pt(400.0));
        let output = g.to_string();
        // viewBox and width/height should reflect the supplied values
        assert!(output.contains("200"), "width should appear in SVG output");
        assert!(output.contains("400"), "height should appear in SVG output");
    }

    #[test]
    fn test_svg_graphics_add_rect_with_fill() {
        let mut g = make_graphics();
        g.add_rect(
            Length::from_pt(10.0),
            Length::from_pt(20.0),
            Length::from_pt(100.0),
            Length::from_pt(50.0),
            Some(Color::RED),
            None,
            None,
            None,
            None,
        );
        let output = g.to_string();
        assert!(output.contains("<rect"), "must contain rect element");
        assert!(output.contains("fill"), "must include fill attribute");
        assert!(
            output.contains("#ff0000"),
            "red fill should be #ff0000 but got: {output}"
        );
    }

    #[test]
    fn test_svg_graphics_add_rect_no_fill() {
        let mut g = make_graphics();
        g.add_rect(
            Length::ZERO,
            Length::ZERO,
            Length::from_pt(50.0),
            Length::from_pt(50.0),
            None,
            None,
            None,
            None,
            None,
        );
        let output = g.to_string();
        assert!(
            output.contains(r#"fill="none""#),
            "unfilled rect should have fill=\"none\""
        );
    }

    #[test]
    fn test_svg_graphics_add_rect_with_stroke() {
        let mut g = make_graphics();
        g.add_rect(
            Length::ZERO,
            Length::ZERO,
            Length::from_pt(80.0),
            Length::from_pt(40.0),
            None,
            Some(Color::BLACK),
            Some(Length::from_pt(1.0)),
            None,
            None,
        );
        let output = g.to_string();
        assert!(output.contains("stroke"), "must include stroke attribute");
    }

    #[test]
    fn test_svg_graphics_add_rect_with_opacity() {
        let mut g = make_graphics();
        g.add_rect(
            Length::ZERO,
            Length::ZERO,
            Length::from_pt(80.0),
            Length::from_pt(40.0),
            Some(Color::BLUE),
            None,
            None,
            Some(0.5),
            None,
        );
        let output = g.to_string();
        assert!(
            output.contains("opacity"),
            "partial opacity should appear in output"
        );
    }

    #[test]
    fn test_svg_graphics_add_rect_with_radius() {
        let mut g = make_graphics();
        g.add_rect(
            Length::ZERO,
            Length::ZERO,
            Length::from_pt(80.0),
            Length::from_pt(40.0),
            Some(Color::GREEN),
            None,
            None,
            None,
            Some(Length::from_pt(5.0)),
        );
        let output = g.to_string();
        assert!(
            output.contains("rx"),
            "border-radius must produce rx attribute"
        );
    }

    #[test]
    fn test_svg_graphics_add_text() {
        let mut g = make_graphics();
        g.add_text(
            "Hello SVG",
            Length::from_pt(50.0),
            Length::from_pt(100.0),
            Length::from_pt(12.0),
            Some(Color::BLACK),
        );
        let output = g.to_string();
        assert!(output.contains("<text"), "must produce <text element");
        assert!(output.contains("Hello SVG"), "text content must be present");
    }

    #[test]
    fn test_svg_graphics_add_text_xml_escape() {
        let mut g = make_graphics();
        g.add_text(
            "a < b & c > d",
            Length::from_pt(10.0),
            Length::from_pt(20.0),
            Length::from_pt(10.0),
            None,
        );
        let output = g.to_string();
        assert!(output.contains("&lt;"), "< must be escaped as &lt;");
        assert!(output.contains("&amp;"), "& must be escaped as &amp;");
        assert!(output.contains("&gt;"), "> must be escaped as &gt;");
    }

    #[test]
    fn test_svg_graphics_add_text_styled_bold() {
        let mut g = make_graphics();
        g.add_text_styled(
            "Bold Text",
            Length::from_pt(10.0),
            Length::from_pt(20.0),
            Length::from_pt(14.0),
            Some(Color::BLACK),
            Some("Helvetica"),
            Some(700),
            None,
            None,
        );
        let output = g.to_string();
        assert!(output.contains("font-weight"), "bold must set font-weight");
        assert!(output.contains("Bold Text"), "text content must be present");
    }

    #[test]
    fn test_svg_graphics_add_text_styled_italic() {
        let mut g = make_graphics();
        g.add_text_styled(
            "Italic Text",
            Length::from_pt(10.0),
            Length::from_pt(20.0),
            Length::from_pt(12.0),
            None,
            None,
            None,
            Some(true),
            None,
        );
        let output = g.to_string();
        assert!(output.contains("font-style"), "italic must set font-style");
        assert!(output.contains("italic"), "font-style must be italic");
    }

    #[test]
    fn test_svg_graphics_add_line_solid() {
        let mut g = make_graphics();
        g.add_line(
            Length::from_pt(0.0),
            Length::from_pt(0.0),
            Length::from_pt(100.0),
            Length::from_pt(100.0),
            Color::BLACK,
            Length::from_pt(1.0),
            "solid",
        );
        let output = g.to_string();
        assert!(output.contains("<line"), "must produce <line element");
        assert!(
            !output.contains("stroke-dasharray"),
            "solid line must not have dasharray"
        );
    }

    #[test]
    fn test_svg_graphics_add_line_dashed() {
        let mut g = make_graphics();
        g.add_line(
            Length::from_pt(0.0),
            Length::from_pt(0.0),
            Length::from_pt(50.0),
            Length::from_pt(0.0),
            Color::BLACK,
            Length::from_pt(1.0),
            "dashed",
        );
        let output = g.to_string();
        assert!(
            output.contains("stroke-dasharray"),
            "dashed line must have dasharray"
        );
        assert!(output.contains("5,5"), "dashed dasharray should be 5,5");
    }

    #[test]
    fn test_svg_graphics_add_line_dotted() {
        let mut g = make_graphics();
        g.add_line(
            Length::from_pt(0.0),
            Length::from_pt(0.0),
            Length::from_pt(50.0),
            Length::from_pt(0.0),
            Color::BLACK,
            Length::from_pt(1.0),
            "dotted",
        );
        let output = g.to_string();
        assert!(output.contains("2,2"), "dotted dasharray should be 2,2");
    }

    #[test]
    fn test_svg_graphics_start_end_clip() {
        let mut g = make_graphics();
        g.start_clip(
            Length::from_pt(10.0),
            Length::from_pt(10.0),
            Length::from_pt(80.0),
            Length::from_pt(60.0),
        );
        g.end_clip();
        let output = g.to_string();
        assert!(
            output.contains("clip-path"),
            "clip must produce clip-path attribute"
        );
        assert!(output.contains("clipPath"), "clip must define a <clipPath>");
        assert!(output.contains("</g>"), "end_clip must close the group");
    }

    // ── color_to_svg helper (private, tested via add_rect) ───────────────────

    #[test]
    fn test_color_to_svg_black() {
        let mut g = make_graphics();
        g.add_rect(
            Length::ZERO,
            Length::ZERO,
            Length::from_pt(10.0),
            Length::from_pt(10.0),
            Some(Color::BLACK),
            None,
            None,
            None,
            None,
        );
        assert!(g.to_string().contains("#000000"));
    }

    #[test]
    fn test_color_to_svg_white() {
        let mut g = make_graphics();
        g.add_rect(
            Length::ZERO,
            Length::ZERO,
            Length::from_pt(10.0),
            Length::from_pt(10.0),
            Some(Color::WHITE),
            None,
            None,
            None,
            None,
        );
        assert!(g.to_string().contains("#ffffff"));
    }

    // ── Namespace / structure validity ────────────────────────────────────────

    #[test]
    fn test_svg_graphics_has_xmlns() {
        let g = make_graphics();
        let output = g.to_string();
        assert!(
            output.contains(r#"xmlns="http://www.w3.org/2000/svg""#),
            "SVG must declare the SVG namespace"
        );
    }

    #[test]
    fn test_svg_graphics_has_xlink_ns() {
        let g = make_graphics();
        let output = g.to_string();
        assert!(
            output.contains("xmlns:xlink"),
            "SVG must declare the xlink namespace for image support"
        );
    }

    #[test]
    fn test_svg_graphics_multiple_elements_order() {
        let mut g = make_graphics();
        g.add_rect(
            Length::ZERO,
            Length::ZERO,
            Length::from_pt(50.0),
            Length::from_pt(50.0),
            Some(Color::RED),
            None,
            None,
            None,
            None,
        );
        g.add_text(
            "First",
            Length::from_pt(5.0),
            Length::from_pt(10.0),
            Length::from_pt(12.0),
            None,
        );
        let output = g.to_string();
        let rect_pos = output.find("<rect").expect("test: should succeed");
        let text_pos = output.find("<text").expect("test: should succeed");
        assert!(
            rect_pos < text_pos,
            "rect added first must appear before text in output"
        );
    }
}
