//! Writing finished pages to a PDF file

use super::extensions::{self, EMBEDDED_FILE};
use super::fonts::TextFonts;
use super::links::encode_uri;
use super::tagging::{Around, Marking, Reading, Tag, Tagger};
use super::text::{line_operators, LineAt, Num};
use super::vector::{self, Aside, Cell, Pictures};
use crate::engine::Conversion;
use crate::image_pixels::{turn_upwards, DocumentImages};
use crate::paint::{
    bounds, concat, end_of_dots, factor, inverse, is_visible, late_in_late, late_places,
    report_cmyk, upwards, waits_for_none, without_content, Dash, Decoration, Frame, LateContent,
    LinkArea, Matrix, PageWalker, Painter, Segment, Shape, Surroundings, Target, TextRun, Tiles,
    IDENTITY, LINK_LEFT_OUT,
};
use crate::paint::{Abilities, Brush, Group, Line};
use crate::pdf::document::{
    is_remote, percent_decoded, Destination, DocumentStream, FormKind, LinkAnnotation,
    LinkDestination, Mark, ObjectRef, PageParts, PdfDocument, WindowUse,
};
use crate::pdf::image::{ImageUse, ImageXObject};
use crate::pdf::security::ContentDigest;
use fop_context::{Context, Event, EventId, Severity};
use fop_core::FoTree;
use fop_fonts::ShapedLine;
use fop_layout::area::{PageArea, PageNode, PageNodeKind, PageSink};
use fop_resources::ImageId;
use fop_types::{Color, FopError, Length, Result};
use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;
use std::io::Write;

/// Transparency becomes a colour that covers what is below.
const TRANSPARENCY_FLATTENED: EventId = EventId::new("render.transparency-flattened");

/// A colour profile that the version of PDF does not have
const PROFILE_LEFT_OUT: EventId = EventId::new("render.color-profile-left-out");

/// A page that is larger than usual viewers show
const PAGE_TOO_LARGE: EventId = EventId::new("render.page-too-large");

/// ISO 32000-1, table C.1: a page should be at most 14400 units wide and high.
const MAX_PAGE_SIDE: i32 = 14_400_000;

/// A link that should open a new window but cannot say so
const NEW_WINDOW_IGNORED: EventId = EventId::new("render.new-window-ignored");

/// Writes the pages of a document to a PDF file and forgets them; see
/// [`PdfRenderer::stream`](super::PdfRenderer::stream)
///
/// A page with places for later content waits with its dictionary and with what is too short
/// for a stream of its own. Everything else that is known of it is in the file.
pub struct PdfPageSink<'a, W: Write> {
    walker: PageWalker<'a>,
    fo: &'a FoTree,
    resources: Resources<W>,
    /// The pages with places that are still open, by their index
    pending: BTreeMap<u32, Pending>,
}

/// What the pages share
pub(super) struct Resources<W> {
    pub(super) stream: DocumentStream<W>,
    fonts: TextFonts,
    images: DocumentImages,
    context: Context,
    /// Whether it was reported that images are mixed with white
    is_flattened: bool,
    /// Whether a page that is too large has been reported
    is_too_large: bool,
    /// Whether it was reported that a profile is left out
    has_profile: bool,
    /// Whether it was reported that a link cannot open a new window
    has_new: bool,
    known: HashMap<ImageId, Option<ImageUse>>,
    pub(super) pictures: Pictures,
    /// Only if the document is tagged
    tagger: Option<Tagger>,
}

/// A page that waits for content
struct Pending {
    parts: PageParts,
    /// Its content in order
    pieces: Vec<Piece>,
    places: Places,
}

/// The places for later content
type Places = HashMap<u32, Place>;

/// A place for later content
struct Place {
    around: Surroundings,
    /// What the objects around it are in the structure
    structure: Around,
    inside: Inside,
}

/// The stream that the content of a place is in
enum Inside {
    /// Those of the page. So many `q` before it have no `Q`.
    Page(usize),
    /// A form of its own, because the stream around it had to be written at once
    Form(ObjectRef),
}

/// A part of the content of a page
enum Piece {
    Written(ObjectRef),
    /// One that is too short for a stream of its own
    Short(String),
    Late(u32),
}

/// A piece with fewer bytes waits for those beside it. A table of contents has hundreds of
/// places for page numbers and hardly anything between them, and as many streams would take
/// more room and time than what is in them.
const SHORT: usize = 1024;

impl<'a, W: Write> PdfPageSink<'a, W> {
    pub(super) fn new(
        mut settings: PdfDocument,
        fo: &'a FoTree,
        conversion: &Conversion,
        output: W,
    ) -> Result<Self> {
        extensions::complete(&mut settings, fo, conversion)?;
        report_cmyk(fo, conversion.context())?;
        let is_old = settings
            .compliance
            .pdfa()
            .is_some_and(|level| level.part() == 1);
        let is_tagged = settings.is_tagged();
        let tagger = is_tagged.then(|| Tagger::new(fo, conversion.context(), is_old));
        Ok(Self {
            walker: PageWalker::new(fo, conversion),
            fo,
            resources: Resources {
                stream: DocumentStream::new(settings, output, || seed(fo))?,
                fonts: TextFonts::default(),
                images: DocumentImages::of(conversion),
                context: conversion.context().clone(),
                is_flattened: false,
                is_too_large: false,
                has_profile: false,
                has_new: false,
                known: HashMap::new(),
                pictures: Pictures::new(),
                tagger,
            },
            pending: BTreeMap::new(),
        })
    }

    /// Writes the end of the file and returns the output.
    ///
    /// # Errors
    ///
    /// Fails if a place never got its content, if the output fails, and if the document
    /// cannot conform to PDF/A or PDF/UA although it has to. The output is of no use then.
    pub fn finish(mut self) -> Result<W> {
        if let Some((page, pending)) = self.pending.first_key_value() {
            let place = pending.places.keys().min().copied();
            return Err(without_content(*page, place.unwrap_or_default()));
        }
        if let Some(tagger) = &mut self.resources.tagger {
            tagger.finish(&mut self.resources.stream, self.fo)?;
        }
        self.resources.stream.finish()
    }

    /// Paints nodes and returns the pieces that they are written in, which are none if they
    /// are in a form.
    fn paint(
        &mut self,
        nodes: &[PageNode],
        place: &Place,
        parts: &mut PageParts,
    ) -> Result<(Vec<Piece>, Places)> {
        let lines = nodes.iter().filter_map(|node| match &node.kind {
            PageNodeKind::Text(run) if is_visible(&run.style) => Some(&*run.line),
            _ => None,
        });
        self.resources.want(self.walker.conversion(), lines)?;
        let around = place.around;
        let is_form = matches!(place.inside, Inside::Form(_));
        let is_tagged = self.resources.tagger.is_some();
        let mut painter = PagePainter {
            fo: self.fo,
            marking: is_tagged.then(|| Marking::new(place.structure, is_form)),
            size: (parts.size.0.to_pt(), parts.size.1.to_pt()),
            resources: &mut self.resources,
            parts,
            content: String::new(),
            depth: 0,
            matrices: vec![Matrices {
                page: around.matrix,
                stream: around.matrix,
            }],
            groups: Vec::new(),
            pieces: Vec::new(),
            places: HashMap::new(),
            error: None,
            asides: Vec::new(),
            mask: None,
            cell: None,
            has_form: Vec::new(),
        };
        if let Inside::Page(depth) = place.inside {
            painter.depth = depth;
        } else {
            painter.enter_stream();
        }
        let result = self
            .walker
            .paint(nodes, &LateContent::new(), around, &mut painter);
        match place.inside {
            Inside::Page(_) => painter.end_piece(),
            Inside::Form(target) => {
                let marks = painter.end_marks();
                painter.end_form(target, FormKind::Plain, &marks);
            }
        }
        if let Some(error) = painter.error {
            return Err(error);
        }
        let (pieces, places) = (painter.pieces, painter.places);
        result.map(|()| (pieces, places))
    }

    fn end_page(&mut self, pending: Pending) -> Result<()> {
        let mut parts = pending.parts;
        let stream = &mut self.resources.stream;
        let mut short = String::new();
        for piece in pending.pieces {
            match piece {
                Piece::Short(content) => short.push_str(&content),
                Piece::Late(_) => {}
                Piece::Written(object) => {
                    if !short.is_empty() {
                        parts.contents.push(stream.content(short.as_bytes())?);
                        short.clear();
                    }
                    parts.contents.push(object);
                }
            }
        }
        if !short.is_empty() {
            parts.contents.push(stream.content(short.as_bytes())?);
        }
        stream.end_page(parts)
    }
}

impl<W: Write> Resources<W> {
    fn want<'l>(
        &mut self,
        conversion: &Conversion,
        lines: impl Iterator<Item = &'l ShapedLine>,
    ) -> Result<()> {
        self.fonts
            .collect_lines(conversion, lines, self.stream.document_mut())
    }

    fn image(&mut self, id: ImageId) -> Result<Option<ImageUse>> {
        let stream = &mut self.stream;
        let context = self.context.clone();
        let mut is_flattened = self.is_flattened;
        let mut has_profile = self.has_profile;
        let used = self.images.converted(id, &mut self.known, |images, image| {
            let mut object = if stream.flattens_images() && image.info.alpha {
                if !is_flattened {
                    is_flattened = true;
                    let message = "transparent parts of images are mixed with white, because \
                                   PDF/A-1 has no transparency";
                    let event = Event::new(TRANSPARENCY_FLATTENED, Severity::Warning, message);
                    context.report(event)?;
                }
                ImageXObject::on_paper(images, image)?
            } else {
                ImageXObject::new(images, image)?
            };
            if object.drop_profile(stream.pdfa()) && !std::mem::replace(&mut has_profile, true) {
                let message = "the ICC profile of an image is left out, because PDF/A-1 has only \
                               those up to version 2; its colours can look different";
                context.report(Event::new(PROFILE_LEFT_OUT, Severity::Warning, message))?;
            }
            let orientation = object.orientation;
            Ok(ImageUse {
                index: stream.image(object)?,
                orientation,
            })
        });
        self.is_flattened = is_flattened;
        self.has_profile = has_profile;
        used
    }
}

impl<W: Write> PageSink for PdfPageSink<'_, W> {
    fn page(&mut self, page: PageArea) -> Result<()> {
        let stream = &mut self.resources.stream;
        let position = stream.page_count();
        if u32::try_from(position) != Ok(page.index) {
            return Err(FopError::Layout(format!(
                "the page with the index {} is number {position}",
                page.index
            )));
        }
        late_places(&page)?;
        let size = (page.size.0, page.size.1);
        let (width, height) = (
            Length::from_millipoints(size.0),
            Length::from_millipoints(size.1),
        );
        stream.label(&page.label);
        if size.0.max(size.1) > MAX_PAGE_SIDE && !self.resources.is_too_large {
            self.resources.is_too_large = true;
            let message = format!(
                "page {} is {width} wide and {height} high, and usual PDF viewers show not more \
                 than 14400pt of a page",
                position + 1
            );
            let event = Event::new(PAGE_TOO_LARGE, Severity::Warning, message);
            self.resources.context.report(event)?;
        }
        let stream = &mut self.resources.stream;
        let destinations = &mut stream.document_mut().destinations;
        for (id, point) in &page.ids {
            let [left, top] = [point.at.0, point.at.1].map(Length::from_millipoints);
            // The first area of an object counts.
            destinations.entry(id.to_string()).or_insert(Destination {
                page_index: position,
                left: left.to_pt(),
                top: (height - top).to_pt(),
            });
        }
        let mut parts = stream.begin_page((width, height));
        let whole = Place {
            around: Surroundings::page(page.size),
            structure: Around::default(),
            inside: Inside::Page(0),
        };
        let (pieces, places) = self.paint(&page.nodes, &whole, &mut parts)?;
        let pending = Pending {
            parts,
            pieces,
            places,
        };
        if pending.places.is_empty() {
            return self.end_page(pending);
        }
        self.pending.insert(page.index, pending);
        Ok(())
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()> {
        let mut pending = self
            .pending
            .remove(&page)
            .ok_or_else(|| waits_for_none(page, place))?;
        let opening = pending
            .places
            .remove(&place)
            .ok_or_else(|| waits_for_none(page, place))?;
        let (pieces, places) = self.paint(&nodes, &opening, &mut pending.parts)?;
        if let Some(place) = places.keys().min() {
            return Err(late_in_late(*place));
        }
        let is_place = |piece: &Piece| matches!(piece, Piece::Late(number) if *number == place);
        if let Some(at) = pending.pieces.iter().position(is_place) {
            pending.pieces.splice(at..=at, pieces);
        }
        if pending.places.is_empty() {
            return self.end_page(pending);
        }
        self.pending.insert(page, pending);
        Ok(())
    }
}

/// Bytes that depend on the document, although no page of it is known yet
fn seed(fo: &FoTree) -> Vec<u8> {
    let mut digest = ContentDigest::default();
    for (_, node) in fo.iter() {
        digest.update(format!("{node:?}").as_bytes());
    }
    digest.file_id()
}

/// Writes the operators for a page. In them, y grows upwards from the bottom.
pub(super) struct PagePainter<'p, W> {
    pub(super) size: (f64, f64),
    fo: &'p FoTree,
    pub(super) resources: &'p mut Resources<W>,
    /// Only if the document is tagged
    marking: Option<Marking>,
    pub(super) parts: &'p mut PageParts,
    pub(super) content: String,
    /// Number of `q` without a `Q` where `content` begins
    depth: usize,
    /// The outermost first
    pub(super) matrices: Vec<Matrices>,
    /// The content around each group that is open, and the opacity of the group
    groups: Vec<(String, f64)>,
    pieces: Vec<Piece>,
    places: Places,
    pub(super) error: Option<FopError>,
    /// What of an SVG image is in a stream of its own
    pub(super) asides: Vec<Aside>,
    /// The mask for the next group and the cell for the next shape
    pub(super) mask: Option<String>,
    pub(super) cell: Option<Cell>,
    /// For each open SVG image, whether it becomes a form
    pub(super) has_form: Vec<bool>,
}

/// From the coordinates in use, with y downwards, to others
#[derive(Clone, Copy)]
pub(super) struct Matrices {
    pub page: Matrix,
    /// Those that the present stream began with
    pub stream: Matrix,
}

/// What a link leads to, for a reader
fn shown_target(target: &Target<'_>) -> String {
    let (Target::Id(name) | Target::Uri(name)) = target;
    name.to_string()
}

/// The operands of `cm`
fn operands(matrix: Matrix) -> String {
    matrix.map(factor).join(" ")
}

impl<W: Write> PagePainter<'_, W> {
    pub(super) fn now(&self) -> Matrices {
        self.matrices.last().copied().unwrap_or(Matrices {
            page: IDENTITY,
            stream: IDENTITY,
        })
    }

    /// Begins the content of a form, whose coordinates are the present ones.
    pub(super) fn enter_stream(&mut self) {
        let page = self.now().page;
        self.matrices.push(Matrices {
            page,
            stream: IDENTITY,
        });
    }

    /// Writes the content as a form that is as large as the page.
    pub(super) fn end_form(&mut self, target: ObjectRef, kind: FormKind, marks: &[Mark]) {
        let content = std::mem::take(&mut self.content);
        let bounds = self.visible_bounds();
        self.matrices.pop();
        let stream = &mut self.resources.stream;
        let written =
            stream.write_form(self.parts, target, bounds, content.as_bytes(), kind, marks);
        self.check(written);
    }

    /// The edges of the page in the coordinates that are used now
    pub(super) fn visible_bounds(&self) -> [f64; 4] {
        let (width, height) = self.size;
        let from_page = inverse(upwards(self.now().page, height));
        // Without a way back nothing in it has an area.
        let seen = from_page.map(|matrix| bounds(matrix, Frame::new(0.0, 0.0, width, height)));
        let seen = seen.unwrap_or(Frame::new(0.0, 0.0, 0.0, 0.0));
        [seen.x, seen.y, seen.x + seen.width, seen.y + seen.height]
    }

    /// The value, unless there is an error, which ends the page
    pub(super) fn check<T>(&mut self, result: Result<T>) -> Option<T> {
        match result {
            Ok(value) => Some(value),
            Err(error) => {
                self.error.get_or_insert(error);
                None
            }
        }
    }

    /// Where a link leads to outside of the document; `None` if there is nothing
    fn external(&mut self, uri: &str, is_new: bool) -> Option<LinkDestination> {
        let report = |painter: &mut Self, id, message: String| {
            let event = Event::new(id, Severity::Warning, message).with_param("uri", uri);
            let reported = painter.resources.context.report(event);
            painter.check(reported.map_err(FopError::from));
        };
        if let Some(name) = uri.strip_prefix(EMBEDDED_FILE) {
            // It is a URI, so the name can be encoded.
            for name in [name.to_string(), percent_decoded(name)] {
                if self.resources.stream.has_attachment(&name) {
                    return Some(LinkDestination::Attachment(name));
                }
            }
            let message = format!("a link leads to {name}, but no such file is embedded");
            report(self, LINK_LEFT_OUT, message);
            return None;
        }
        let uri = encode_uri(uri);
        let window = if is_new {
            WindowUse::New
        } else {
            WindowUse::AsUsual
        };
        if is_new && !is_remote(&uri) && !std::mem::replace(&mut self.resources.has_new, true) {
            let message = "show-destination=\"new\" has an effect only for links to PDF files on \
                           the same computer; for others the reader decides"
                .to_string();
            report(self, NEW_WINDOW_IGNORED, message);
        }
        Some(LinkDestination::External(uri, window))
    }

    pub(super) fn write(&mut self, operators: std::fmt::Arguments<'_>) {
        // Writing to a string cannot fail.
        let _ = self.content.write_fmt(operators);
    }

    /// Begins or continues the marked content of what is painted now.
    fn mark(&mut self) {
        let Some(marking) = self.marking.as_mut().filter(|m| !m.is_in_picture()) else {
            return;
        };
        let Resources { tagger, stream, .. } = &mut *self.resources;
        let Some(tagger) = tagger else {
            return;
        };
        let tag = match tagger.current(marking, stream, self.fo) {
            Ok(tag) => tag,
            Err(error) => {
                self.error.get_or_insert(error);
                return;
            }
        };
        tagger.open(
            marking,
            stream,
            tag,
            &mut self.parts.marks,
            &mut self.content,
        );
    }

    /// The same for an image, whose place an element for it gets
    fn mark_image(&mut self, frame: Frame) {
        self.mark();
        let place = bounds(self.now().page, frame);
        let bottom = self.size.1 - place.y - place.height;
        let place = [
            place.x,
            bottom,
            place.x + place.width,
            bottom + place.height,
        ];
        if let (Some(marking), Some(tagger)) = (&self.marking, &self.resources.tagger) {
            if let Some(tag) = marking.tag().filter(|_| !marking.is_in_picture()) {
                tagger.image(&mut self.resources.stream, tag, place);
            }
        }
    }

    /// Ends the marked content before operators that must not be in the middle of it.
    fn end_mark(&mut self) {
        if let Some(marking) = self.marking.as_mut().filter(|m| !m.is_in_picture()) {
            marking.close(&mut self.content);
        }
    }

    /// Ends the last marked content of a form and returns all of them.
    fn end_marks(&mut self) -> Vec<Mark> {
        self.end_mark();
        self.marking
            .as_mut()
            .map(Marking::end_form)
            .unwrap_or_default()
    }

    /// The element of a text and how it is written. `None` if the document is not tagged.
    fn read(&mut self, run: &TextRun<'_>) -> Option<(Tag, Reading)> {
        let marking = self.marking.as_mut().filter(|m| !m.is_in_picture())?;
        let Resources { tagger, stream, .. } = &mut *self.resources;
        let origin = run.origin?;
        let found = (tagger.as_mut()?).text(
            marking,
            stream,
            self.fo,
            (run.line, origin),
            &self.parts.marks,
        );
        self.check(found)
    }

    fn end_piece(&mut self) {
        self.end_mark();
        let mut content = std::mem::take(&mut self.content);
        self.parts.read(content.as_bytes(), self.depth);
        if content.len() >= SHORT {
            let written = self.resources.stream.content(content.as_bytes());
            if let Some(object) = self.check(written) {
                self.pieces.push(Piece::Written(object));
            }
        } else if !content.is_empty() {
            // The next one can begin with a word.
            if !content.ends_with('\n') {
                content.push('\n');
            }
            self.pieces.push(Piece::Short(content));
        }
        let known = self.parts.content_use.as_ref();
        self.depth = known.map_or(0, |content| content.open);
    }

    /// Begins a graphics state with the opacity of a colour in what is around it. Returns
    /// false if nothing would be visible.
    pub(super) fn begin_state(&mut self, color: Color) -> bool {
        if self.error.is_some() || color.is_transparent() {
            return false;
        }
        self.mark();
        self.begin_visible(color);
        true
    }

    fn begin_visible(&mut self, color: Color) {
        self.content.push_str("q\n");
        if color.a < 255 {
            self.set_opacity(f64::from(color.a) / 255.0);
        }
    }

    pub(super) fn set_opacity(&mut self, opacity: f64) {
        let name = self.resources.stream.opacity(opacity);
        if let Some(name) = self.check(name) {
            self.write(format_args!("/{name} gs\n"));
        }
    }

    /// A corner and the size for `re`
    pub(super) fn rectangle(&mut self, frame: Frame) {
        let bottom = self.size.1 - frame.y - frame.height;
        let (x, width, height) = (Num(frame.x), Num(frame.width), Num(frame.height));
        self.write(format_args!("{x} {} {width} {height} re", Num(bottom)));
    }

    pub(super) fn color(&mut self, color: Color, operator: &str) {
        let [r, g, b] = [color.r, color.g, color.b].map(|part| Num(f64::from(part) / 255.0));
        self.write(format_args!("{r} {g} {b} {operator}\n"));
    }

    pub(super) fn point(&mut self, (x, y): (f64, f64)) {
        let y = self.size.1 - y;
        self.write(format_args!("{} {} ", Num(x), Num(y)));
    }
}

impl<W: Write> Painter for PagePainter<'_, W> {
    fn enter(&mut self, node: &PageNode, inside: &[PageNode]) {
        if let (Some(marking), Some(tagger)) = (&mut self.marking, &mut self.resources.tagger) {
            tagger.enter(marking, self.fo, node, inside);
        }
    }

    fn leave(&mut self) {
        if let Some(marking) = &mut self.marking {
            marking.leave();
        }
    }

    fn begin_clip(&mut self, frame: Frame) {
        self.end_mark();
        self.content.push_str("q\n");
        self.rectangle(frame);
        self.content.push_str(" W n\n");
    }

    fn end_clip(&mut self) {
        self.end_mark();
        self.content.push_str("Q\n");
    }

    fn begin_transform(&mut self, matrix: Matrix) {
        self.end_mark();
        let now = self.now();
        self.matrices.push(Matrices {
            page: concat(matrix, now.page),
            stream: concat(matrix, now.stream),
        });
        let matrix = operands(upwards(matrix, self.size.1));
        self.write(format_args!("q\n{matrix} cm\n"));
    }

    fn end_transform(&mut self) {
        self.end_mark();
        self.matrices.pop();
        self.content.push_str("Q\n");
    }

    /// What is in the box is put together first and then becomes translucent as a whole (CSS
    /// Color 3, 3.2; XSL-FO 1.1 has no such property).
    fn begin_opacity(&mut self, opacity: f64) {
        self.end_mark();
        if let Some(marking) = &mut self.marking {
            marking.begin_form();
        }
        self.groups
            .push((std::mem::take(&mut self.content), opacity));
        self.enter_stream();
    }

    fn end_opacity(&mut self) {
        let marks = self.end_marks();
        let Some((around, opacity)) = self.groups.pop() else {
            return;
        };
        if self.content.is_empty() || self.error.is_some() {
            self.matrices.pop();
            self.content = around;
            return;
        }
        let (target, name) = self.resources.stream.form(self.parts);
        self.end_form(target, FormKind::Group, &marks);
        self.content = around;
        self.content.push_str("q\n");
        self.set_opacity(opacity);
        self.write(format_args!("/{name} Do\nQ\n"));
    }

    fn begin_link(&mut self, link: &LinkArea<'_>) {
        let Some(place) = link.visible else {
            return;
        };
        let destination = match link.target {
            Target::Id(id) => LinkDestination::Internal(id.to_string()),
            Target::Uri(uri) => match self.external(uri, link.is_new) {
                Some(destination) => destination,
                None => return,
            },
        };
        let (mut mark, mut description) = (None, None);
        if let Some(marking) = &self.marking {
            let Resources { tagger, stream, .. } = &mut *self.resources;
            let found = tagger.as_mut().map(|t| t.link(marking, stream, self.fo));
            let Some(found) = self.check(found.transpose()) else {
                return;
            };
            match found.flatten() {
                Some((element, text)) => {
                    mark = Some(element);
                    description = text.or_else(|| Some(shown_target(&link.target)));
                }
                // Links have to be in the structure (ISO 14289-1, 7.18.5).
                None if self.resources.stream.requires_pdfua() => {
                    let target = shown_target(&link.target);
                    let message = format!(
                        "the link to {target} is left out, because it is in content that comes \
                         again on other pages or is a decoration, where PDF/UA has no links"
                    );
                    let event = Event::new(LINK_LEFT_OUT, Severity::Warning, message);
                    let reported = self
                        .resources
                        .context
                        .report(event.with_param("uri", target));
                    self.check(reported.map_err(FopError::from));
                    return;
                }
                None => {}
            }
        }
        // The page and not the content decides where it is.
        let top = self.size.1 - place.y;
        self.parts.links.push(LinkAnnotation {
            rect: [place.x, top - place.height, place.x + place.width, top],
            destination,
            description,
            mark,
        });
    }

    fn end_link(&mut self) {}

    fn shape(&mut self, shape: &Shape) {
        let (Shape::Rectangle { color, .. }
        | Shape::Path { color, .. }
        | Shape::Line { color, .. }) = shape;
        if !self.begin_state(*color) {
            return;
        }
        match shape {
            Shape::Rectangle { frame, .. } => {
                self.color(*color, "rg");
                self.rectangle(*frame);
                self.content.push_str(" f\n");
            }
            Shape::Path { segments, .. } => {
                self.color(*color, "rg");
                for segment in segments {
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
                self.content.push_str("f*\n");
            }
            Shape::Line {
                from,
                to,
                width,
                dash,
                ..
            } => {
                self.color(*color, "RG");
                match dash {
                    Dash::Dashes { on, off } => {
                        self.write(format_args!("[{} {}] 0 d\n", Num(*on), Num(*off)));
                    }
                    // Dashes of no length with round ends are dots.
                    Dash::Dots { distance } => {
                        self.write(format_args!("1 J [0 {}] 0 d\n", Num(*distance)));
                    }
                }
                let to = match dash {
                    Dash::Dashes { .. } => *to,
                    Dash::Dots { distance } => end_of_dots(*from, *to, *distance),
                };
                self.write(format_args!("{} w ", Num(*width)));
                self.point(*from);
                self.content.push_str("m ");
                self.point(to);
                self.content.push_str("l S\n");
            }
        }
        self.content.push_str("Q\n");
    }

    fn text(&mut self, run: &TextRun<'_>) {
        if self.error.is_some() {
            return;
        }
        // Lines in the colour of an object around the text can have another opacity.
        let bars = run.decoration_frames();
        let are_apart = bars.iter().any(|(_, color)| color.a != run.color.a);
        let tagged = self.read(run);
        let place = LineAt {
            line: run.line,
            left: run.x,
            baseline: self.size.1 - run.baseline,
            size: run.size,
            metrics: &run.metrics,
            color: run.color,
            decoration: if are_apart {
                Decoration::default()
            } else {
                run.decoration
            },
            reading: tagged.as_ref().map(|(_, reading)| reading),
        };
        let (operators, marks) = line_operators(&place, &self.resources.fonts);
        // Nothing is shown, so nothing is marked.
        if operators.is_empty() && tagged.is_some() {
            return;
        }
        match marks {
            Some(marks) => {
                self.end_mark();
                if let Some(marking) = &mut self.marking {
                    marking.note(marks, &mut self.parts.marks);
                }
            }
            None if tagged.is_some() => self.mark(),
            None => {}
        }
        // An opacity of zero makes text invisible without a graphics state for it.
        let is_translucent = !matches!(run.color.a, 0 | 255);
        if is_translucent {
            self.begin_visible(run.color);
        }
        self.content.push_str(&operators);
        if is_translucent {
            self.content.push_str("Q\n");
        }
        if are_apart {
            for (frame, color) in bars {
                self.shape(&Shape::Rectangle { frame, color });
            }
        }
    }

    fn image(&mut self, id: ImageId, frame: Frame) {
        if self.error.is_some() || frame.width <= 0.0 || frame.height <= 0.0 {
            return;
        }
        let used = self.resources.image(id);
        let Some(Some(used)) = self.check(used) else {
            return;
        };
        let bottom = self.size.1 - frame.y - frame.height;
        self.mark_image(frame);
        let place = [frame.width, 0.0, 0.0, frame.height, frame.x, bottom];
        let place = operands(concat(turn_upwards(used.orientation), place));
        let index = used.index;
        self.write(format_args!("q\n{place} cm\n/Im{index} Do\nQ\n"));
    }

    fn tiles(&mut self, image: ImageId, tiles: &Tiles) {
        if self.error.is_some() {
            return;
        }
        let used = self.resources.image(image);
        let Some(Some(used)) = self.check(used) else {
            return;
        };
        let (width, height) = (tiles.first.width, tiles.first.height);
        let place = [width, 0.0, 0.0, height, 0.0, 0.0];
        let place = operands(concat(turn_upwards(used.orientation), place));
        let content = format!("q\n{place} cm\n/Im{} Do\nQ\n", used.index);
        // The coordinates of a pattern begin with those of the page, whatever `cm` says
        // (ISO 32000-1, 8.7.3.1).
        let bottom = self.size.1 - tiles.first.y - height;
        let start = [1.0, 0.0, 0.0, 1.0, tiles.first.x, bottom];
        let matrix = concat(start, upwards(self.now().stream, self.size.1));
        let name = self.resources.stream.pattern(
            self.parts,
            used.index,
            (width, height),
            matrix,
            content.as_bytes(),
        );
        if let Some(name) = self.check(name) {
            self.mark();
            self.write(format_args!("q\n/Pattern cs /{name} scn\n"));
            self.rectangle(tiles.area);
            self.content.push_str(" f\nQ\n");
        }
    }

    fn late(&mut self, place: u32, around: &Surroundings) {
        self.end_mark();
        let structure = self.marking.as_ref().map(Marking::around);
        let inside = if self.groups.is_empty() {
            self.end_piece();
            self.pieces.push(Piece::Late(place));
            Inside::Page(self.depth)
        } else {
            let (target, name) = self.resources.stream.form(self.parts);
            self.write(format_args!("/{name} Do\n"));
            Inside::Form(target)
        };
        let opening = Place {
            around: *around,
            structure: structure.unwrap_or_default(),
            inside,
        };
        self.places.insert(place, opening);
    }

    fn abilities(&self) -> Abilities {
        Abilities {
            transparency: !self.resources.stream.flattens_images(),
            ..vector::ABILITIES
        }
    }

    fn fonts(&mut self, conversion: &Conversion, _image: ImageId, lines: &[ShapedLine]) {
        let wanted = self.resources.want(conversion, lines.iter());
        self.check(wanted);
    }

    fn begin_picture(&mut self, image: ImageId, frame: Frame) -> bool {
        self.mark_image(frame);
        let is_new = self.open_picture(image, frame);
        if let Some(marking) = self.marking.as_mut().filter(|_| is_new) {
            marking.begin_picture();
        }
        is_new
    }

    fn end_picture(&mut self) {
        self.close_picture();
        if let Some(marking) = &mut self.marking {
            marking.end_picture();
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
        self.open_group(group);
    }

    fn end_group(&mut self) {
        self.close_group();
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

#[cfg(test)]
mod tests;
