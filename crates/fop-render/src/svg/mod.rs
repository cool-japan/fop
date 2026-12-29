//! SVG rendering backend
//!
//! Text is written as `<text>`, so it can be searched and copied, but it is
//! shown with the fonts of the viewer. The letters have the places that layout has
//! given them, and `font-family` names the font that was measured, or fonts with the
//! widths of the standard ones.

use crate::engine::Conversion;
use crate::image_pixels::{self, DocumentImages, LoadedImage};
use crate::paint::{
    alternative_text, end_of_dots, factor, number, push_number, Dash, Frame, LinkArea, Matrix,
    Painter, Segment, Shape, Target, TextRun, Tiles,
};
use crate::paint::{Abilities, Brush, Group, Line};
use crate::pdf::is_language_tag;
use fop_core::FoTree;
use fop_layout::area::{PageNode, PageNodeKind};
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

    /// Takes the pages of the layout engine as they are finished and calls `each` with the
    /// index of a page and the page.
    ///
    /// [`SvgPage::to_document`] makes a file of a page; [`SvgDocument`] can hold all of
    /// them. `fo_tree` and the conversion have to be those of the layout. A page with content
    /// that depends on later pages, such as their number, waits for it, and so do those
    /// after it. At the end, [`SvgPageSink::finish`] has to be called.
    pub fn stream<'a, F: FnMut(usize, SvgPage) -> Result<()>>(
        &self,
        fo_tree: &'a FoTree,
        each: F,
    ) -> SvgPageSink<'a, F> {
        let conversion = self.conversion.clone();
        let conversion = conversion.unwrap_or_else(Conversion::standard);
        SvgPageSink::new(fo_tree, &conversion, each)
    }
}

/// An image as a page shows it: its number and how the picture has to be turned
type ImageUse = (usize, Orientation);

/// The images of a document as data URIs. Equal images are kept once.
#[derive(Debug)]
struct Images {
    store: DocumentImages,
    uris: Vec<Arc<str>>,
    known: HashMap<ImageId, Option<ImageUse>>,
}

impl Images {
    /// Those that layout has loaded, each converted when it is used first
    fn of(conversion: &Conversion) -> Self {
        Self {
            store: DocumentImages::of(conversion),
            uris: Vec::new(),
            known: HashMap::new(),
        }
    }

    /// `None` if the image cannot be shown.
    fn find(&mut self, image: ImageId) -> Result<Option<ImageUse>> {
        let uris = &mut self.uris;
        let convert = |images: &DocumentImages, image: &LoadedImage| convert(images, image, uris);
        self.store.converted(image, &mut self.known, convert)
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
    graphics: &'a mut SvgPage,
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
    fo: &'a FoTree,
    /// The language of the next text, if it is not that of the document
    language: Option<String>,
    /// For every open area, whether an element was written for it
    named: Vec<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum LostLink {
    /// To an object on another page
    Id,
    Uri(String),
}

impl PagePainter<'_> {
    /// The image, unless there is an error, which ends the page
    fn find(&mut self, image: ImageId) -> Option<(usize, Arc<str>, Orientation)> {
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
    fn enter(&mut self, node: &PageNode, _inside: &[PageNode]) {
        if let PageNodeKind::Text(run) = &node.kind {
            let language = run
                .style
                .language
                .to_tag()
                .filter(|tag| is_language_tag(tag));
            self.language = language.filter(|tag| self.graphics.language.as_ref() != Some(tag));
        }
        // SVG 1.1, 5.4: a title describes the element that it is the first child of.
        let title = alternative_text(self.fo, node);
        self.named.push(title.is_some());
        if let Some(title) = title {
            let title = escape_xml(title);
            self.graphics
                .push(format!(r#"<g role="img"><title>{title}</title>"#));
        }
    }

    fn leave(&mut self) {
        if self.named.pop() == Some(true) {
            self.graphics.push("</g>".to_string());
        }
    }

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
            let show = if link.is_new {
                r#" xlink:show="new""#
            } else {
                ""
            };
            let start = format!(r#"<a xlink:href="{target}"{show}>"#);
            self.graphics.push(start);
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
        let element =
            text::text_element(run, services.fonts.fonts().set(), self.language.as_deref());
        if !element.is_empty() {
            self.graphics.push(element);
        }
        for element in text::decoration_elements(run) {
            self.graphics.push(element);
        }
    }

    fn image(&mut self, image: ImageId, frame: Frame) {
        if let Some((index, uri, orientation)) = self.find(image) {
            self.graphics.place_image(index, &uri, orientation, frame);
        }
    }

    fn tiles(&mut self, image: ImageId, tiles: &Tiles) {
        if let Some((index, uri, orientation)) = self.find(image) {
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

/// The pages of a document as SVG
#[derive(Debug, Default)]
pub struct SvgDocument {
    pages: Vec<SvgPage>,
}

impl SvgDocument {
    /// A document without pages
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a page below the present ones
    pub fn add_page(&mut self, page: SvgPage) {
        self.pages.push(page);
    }

    /// The pages; [`SvgPage::to_document`] makes a document of one of them
    pub fn pages(&self) -> &[SvgPage] {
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
        let language = self.pages.first().and_then(|page| page.language.as_deref());
        writeln!(f, "{}", root_element(width, height, language))?;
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
fn root_element(width: f64, height: f64, language: Option<&str>) -> String {
    let language = language.map(language_attribute).unwrap_or_default();
    let (width, height) = (number(width), number(height));
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="{width}pt" height="{height}pt" viewBox="0 0 {width} {height}"{language}>"#
    )
}

fn language_attribute(tag: &str) -> String {
    format!(r#" xml:lang="{}""#, escape_xml(tag))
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

/// A page as SVG
#[derive(Debug)]
pub struct SvgPage {
    width: Length,
    height: Length,
    /// That of the document
    language: Option<String>,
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

impl SvgPage {
    fn new(width: Length, height: Length) -> Self {
        Self {
            width,
            height,
            language: None,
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

    fn begin_clip(&mut self, frame: Frame) {
        self.clips += 1;
        let id = format!("{}clip-{}", self.id_prefix, self.clips);
        self.push(format!(
            r#"<clipPath id="{id}"><rect {}/></clipPath>"#,
            frame_attributes(frame)
        ));
        self.push(format!(r#"<g clip-path="url(#{id})">"#));
    }

    fn end_clip(&mut self) {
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
impl std::fmt::Display for SvgPage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (width, height) = self.size();
        let language = self.language.as_deref();
        writeln!(f, "{}", root_element(width, height, language))?;
        write_definitions(f, self.images.iter(), &self.gradients)?;
        self.write_elements(f)?;
        write!(f, "</svg>")
    }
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

    fn page(width: f64, height: f64) -> SvgPage {
        SvgPage::new(Length::from_pt(width), Length::from_pt(height))
    }

    /// Without pages it is a document nevertheless.
    #[test]
    fn a_document_can_be_empty() {
        let output = SvgDocument::new().to_string();
        assert!(output.starts_with("<?xml"));
        assert!(output.contains("<svg") && output.contains("</svg>"));
        assert_eq!(output, SvgDocument::default().to_string());
    }

    #[test]
    fn a_document_of_one_page_has_its_size() {
        let mut document = SvgDocument::new();
        document.add_page(page(100.0, 80.0));
        let output = document.to_string();
        assert!(output.contains(r#"<svg xmlns="http://www.w3.org/2000/svg""#));
        assert!(output.contains(r#"width="100pt" height="80pt" viewBox="0 0 100 80""#));
    }

    #[test]
    fn a_document_has_room_for_all_its_pages() {
        let mut document = SvgDocument::new();
        document.add_page(page(100.0, 80.0));
        document.add_page(page(120.0, 60.0));
        let output = document.to_string();
        // 80 + 60 and a gap of 10
        assert!(output.contains(r#"width="120pt" height="150pt" viewBox="0 0 120 150""#));
        assert!(output.contains(r#"id="page-1""#) && output.contains(r#"id="page-2""#));
    }

    /// SVG 1.1, 5.1.1, and the attributes of XLink for images and links
    #[test]
    fn a_page_is_an_element_with_its_namespaces() {
        let output = page(200.0, 400.0).to_string();
        assert!(output.starts_with(r#"<svg xmlns="http://www.w3.org/2000/svg""#));
        assert!(output.contains(r#"xmlns:xlink="http://www.w3.org/1999/xlink""#));
        assert!(output.contains(r#"width="200pt" height="400pt""#));
        assert!(output.ends_with("</svg>"));
    }

    #[test]
    fn a_clip_encloses_what_follows() {
        let mut page = page(200.0, 400.0);
        page.begin_clip(Frame::new(10.0, 20.0, 80.0, 60.0));
        page.push("<g/>".to_string());
        page.end_clip();
        assert_eq!(
            page.elements,
            [
                r#"<clipPath id="clip-1"><rect x="10" y="20" width="80" height="60"/></clipPath>"#,
                r#"<g clip-path="url(#clip-1)">"#,
                "<g/>",
                "</g>",
            ]
        );
    }

    #[test]
    fn colors_are_written_with_their_opacity() {
        for (color, expected) in [
            (Color::BLACK, r##" fill="#000000""##),
            (Color::WHITE, r##" fill="#ffffff""##),
            (Color::RED, r##" fill="#ff0000""##),
            (
                Color::rgba(0, 0, 255, 51),
                r##" fill="#0000ff" fill-opacity="0.2""##,
            ),
        ] {
            assert_eq!(fill(&color), expected);
        }
    }

    #[test]
    fn markup_in_text_is_escaped() {
        assert_eq!(
            escape_xml("a < b & c > \"d\""),
            "a &lt; b &amp; c &gt; &quot;d&quot;"
        );
    }
}
