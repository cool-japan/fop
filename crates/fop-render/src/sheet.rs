//! Pages made by hand for the tests of the renderers

use crate::engine::{Conversion, Engine};
use fop_context::{CollectSink, Context};
use fop_core::{ComputedStyle, FoTree, FoTreeBuilder, NodeId};
use fop_fonts::{FontPolicy, FontRequest, StandardFonts, TextStyle};
use fop_layout::area::{
    append, close, open, Decoration, LeaderRun, LinkTarget, Origin, PageArea, PageNode,
    PageNodeKind, PagePoint, PageSink, TextRun,
};
use fop_types::{Length, Result};
use std::sync::Arc;

/// Areas with their descendants
pub(crate) type Nodes = Vec<PageNode>;

/// Styles for areas, which are those of blocks with an id
pub(crate) struct Sheet {
    pub fo: FoTree,
    pub conversion: Conversion,
    pub events: Arc<CollectSink>,
}

/// Millipoints
fn exact(points: f64) -> i32 {
    Length::from_pt(points).millipoints()
}

fn rect(place: [f64; 4]) -> [i32; 4] {
    place.map(exact)
}

impl Sheet {
    /// Each style has an id and the properties of its block.
    pub fn new(styles: &[(&str, &str)]) -> Self {
        let blocks = styles
            .iter()
            .map(|(id, properties)| format!(r#"<fo:block id="{id}" {properties}/>"#));
        let source = format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>
            <fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master>
            </fo:layout-master-set><fo:page-sequence master-reference="p">
            <fo:flow flow-name="xsl-region-body">{}</fo:flow></fo:page-sequence></fo:root>"#,
            blocks.collect::<String>()
        );
        Self::of(&source)
    }

    /// A document of one page of this size; see [`placed`]
    pub fn of_objects(size: (f64, f64), objects: &str) -> Self {
        Self::of(&source(&[(size, objects)]))
    }

    pub fn of(source: &str) -> Self {
        let events = Arc::new(CollectSink::default());
        let context = Context::builder().sink(Arc::clone(&events) as _).build();
        let context = context.expect("test: a context");
        let policy = FontPolicy {
            need_embedding: false,
            standard_fonts: StandardFonts::ByName,
        };
        Self {
            fo: FoTreeBuilder::new()
                .parse_str(source)
                .expect("test: a document"),
            conversion: Engine::default().conversion(context, policy),
            events,
        }
    }

    pub fn node(&self, id: &str) -> NodeId {
        let node = self.fo.id_registry().lookup_id(id);
        node.expect("test: an object with this id")
    }

    pub fn style(&self, id: &str) -> Arc<ComputedStyle> {
        let node = self.fo.get(self.node(id)).expect("test: a node");
        Arc::clone(&node.style)
    }

    fn decoration(&self, id: &str, open: [bool; 4]) -> Decoration {
        let style = self.style(id);
        Decoration {
            style,
            open,
            goes_on: false,
        }
    }

    /// A box with this border rectangle in points
    pub fn block(&self, id: &str, place: [f64; 4], inside: Nodes) -> Nodes {
        self.open_block(id, place, [false; 4], inside)
    }

    pub fn open_block(&self, id: &str, place: [f64; 4], sides: [bool; 4], inside: Nodes) -> Nodes {
        let kind = PageNodeKind::Block(self.decoration(id, sides));
        around(
            PageNode::new(Some(self.node(id)), rect(place), kind),
            inside,
        )
    }

    /// A text in the font of a style, whose baseline begins at `(x, y)`
    pub fn text(&self, id: &str, text: &str, (x, y): (f64, f64)) -> Nodes {
        let style = self.style(id);
        let mut font = FontRequest::new(style.font.family[0].as_str());
        font.weight = style.font.weight;
        let font = TextStyle::new(font, style.font.size);
        let services = self.conversion.services();
        let line = services.fonts.shape_line(services.ctx, text, &font);
        let line = line.expect("test: shaped");
        let place = [exact(x), exact(y), line.width().millipoints(), 0];
        let run = TextRun {
            line,
            baseline: exact(y),
            style,
            origin: Origin::of(self.node(id), text),
        };
        vec![PageNode::new(
            Some(self.node(id)),
            place,
            PageNodeKind::Text(run),
        )]
    }

    pub fn rule(&self, id: &str, place: [f64; 4]) -> Nodes {
        let style = self.style(id);
        let kind = PageNodeKind::Leader(LeaderRun { style });
        vec![PageNode::new(Some(self.node(id)), rect(place), kind)]
    }

    pub fn image(&self, file: Vec<u8>, place: [f64; 4]) -> Nodes {
        let services = self.conversion.services();
        let image = services.images.insert(services.ctx, file.into());
        let kind = PageNodeKind::Image(image.expect("test: an image"));
        vec![PageNode::new(None, rect(place), kind)]
    }

    /// The ids and the texts of the events
    pub fn reported(&self) -> Vec<(String, String)> {
        let events = self.events.take().into_iter();
        let events = events.map(|event| (event.id.to_string(), event.message));
        events.collect()
    }
}

pub(crate) fn around(node: PageNode, inside: Nodes) -> Nodes {
    let mut nodes = Vec::new();
    let at = open(&mut nodes, node);
    append(&mut nodes, inside);
    close(&mut nodes, at);
    nodes
}

/// Areas beside each other
pub(crate) fn all<const N: usize>(parts: [Nodes; N]) -> Nodes {
    let mut nodes = Vec::new();
    for part in parts {
        append(&mut nodes, part);
    }
    nodes
}

pub(crate) fn clip(place: [f64; 4], inside: Nodes) -> Nodes {
    let kind = PageNodeKind::Viewport {
        transform: None,
        clip: true,
    };
    around(PageNode::new(None, rect(place), kind), inside)
}

/// Content with a matrix, whose last two numbers are in points
pub(crate) fn turn([a, b, c, d, e, f]: [f32; 6], inside: Nodes) -> Nodes {
    let kind = PageNodeKind::Viewport {
        transform: Some([a, b, c, d, e * 1000.0, f * 1000.0]),
        clip: false,
    };
    around(PageNode::new(None, [0; 4], kind), inside)
}

/// The content of a page of the height `height`, turned by 90 degrees counterclockwise:
/// what goes to the right goes up.
pub(crate) fn turn_left(height: f32, inside: Nodes) -> Nodes {
    turn([0.0, -1.0, 1.0, 0.0, 0.0, height], inside)
}

pub(crate) fn link(target: LinkTarget, place: [f64; 4], inside: Nodes) -> Nodes {
    around(
        PageNode::new(None, rect(place), PageNodeKind::Link(target)),
        inside,
    )
}

pub(crate) fn late(place: u32) -> Nodes {
    vec![PageNode::new(None, [0; 4], PageNodeKind::Late(place))]
}

/// A page of 200 by 100 points
pub(crate) fn page(index: u32, nodes: Nodes) -> PageArea {
    let late = nodes.iter().filter_map(|node| match node.kind {
        PageNodeKind::Late(place) => Some(place),
        _ => None,
    });
    PageArea {
        index,
        size: (200_000, 100_000),
        late: late.collect(),
        nodes,
        ..PageArea::default()
    }
}

pub(crate) fn with_id(mut page: PageArea, id: &str, (x, y): (f64, f64)) -> PageArea {
    let point = PagePoint {
        page: page.index,
        label: Arc::clone(&page.label),
        at: (exact(x), exact(y)),
    };
    page.ids.push((id.into(), point));
    page
}

pub(crate) fn give(sink: &mut dyn PageSink, pages: Vec<PageArea>) -> Result<()> {
    pages.into_iter().try_for_each(|page| sink.page(page))
}

/// A PNG file with these pixels, row by row
pub(crate) fn png(width: u32, pixels: &[[u8; 3]]) -> Vec<u8> {
    let height = u32::try_from(pixels.len()).expect("test: few pixels") / width;
    let mut file = Vec::new();
    let mut encoder = oxiarc_png::Encoder::new(&mut file, width, height);
    encoder.set_color(oxiarc_png::ColorType::Rgb);
    encoder.set_depth(oxiarc_png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("test: header");
    let written = writer.write_image_data(pixels.as_flattened());
    written.expect("test: pixels");
    drop(writer);
    file
}

/// `background-image` for such a file
pub(crate) fn background(file: &[u8]) -> String {
    let data = crate::svg::base64_encode(file);
    format!("background-image=\"url(data:image/png;base64,{data})\"")
}

/// A document of one page with these objects in the region-body, which covers the page
pub(crate) fn placed((width, height): (f64, f64), content: &str) -> FoTree {
    pages(&[((width, height), content)])
}

/// A document whose pages have these sizes and objects
pub(crate) fn pages(pages: &[((f64, f64), &str)]) -> FoTree {
    let document = FoTreeBuilder::new().parse_str(&source(pages));
    document.expect("test: a document")
}

fn source(pages: &[((f64, f64), &str)]) -> String {
    let mut masters = String::new();
    let mut sequences = String::new();
    for (index, ((width, height), content)) in pages.iter().enumerate() {
        masters += &format!(
            r#"<fo:simple-page-master master-name="p{index}" page-width="{width}pt" page-height="{height}pt"><fo:region-body/></fo:simple-page-master>"#
        );
        sequences += &format!(
            r#"<fo:page-sequence master-reference="p{index}"><fo:flow flow-name="xsl-region-body"><fo:block>{content}</fo:block></fo:flow></fo:page-sequence>"#
        );
    }
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>{masters}</fo:layout-master-set>{sequences}</fo:root>"#
    )
}

/// An absolutely positioned area with this content rectangle in points
pub(crate) fn at([x, y, width, height]: [f64; 4], properties: &str, content: &str) -> String {
    format!(
        r#"<fo:block-container position="absolute" left="{x}pt" top="{y}pt" width="{width}pt" height="{height}pt" {properties}>{content}</fo:block-container>"#
    )
}

/// A text in lines of 12pt and Helvetica 10pt, unless `properties` say something else
pub(crate) fn words([x, y]: [f64; 2], properties: &str, text: &str) -> String {
    let block = format!(
        r#"<fo:block font="10pt Helvetica" line-height="12pt"><fo:block {properties}>{text}</fo:block></fo:block>"#
    );
    at([x, y, 200.0, 12.0], "", &block)
}

/// An image that is stretched to this rectangle
pub(crate) fn picture(place: [f64; 4], properties: &str, file: &[u8]) -> String {
    let [_, _, width, height] = place;
    let data = crate::svg::base64_encode(file);
    let block = format!(
        r#"<fo:block font-size="0pt" line-height="0pt"><fo:external-graphic src="url(data:;base64,{data})" content-width="{width}pt" content-height="{height}pt" scaling="non-uniform" alignment-baseline="before-edge"/></fo:block>"#
    );
    at(place, properties, &block)
}

/// The finished pages of a document. It must have no places for later content.
#[cfg(feature = "raster")]
pub(crate) fn laid_out(conversion: &Conversion, document: &FoTree) -> Vec<PageArea> {
    struct Pages(Vec<PageArea>);
    impl PageSink for Pages {
        fn page(&mut self, page: PageArea) -> Result<()> {
            self.0.push(page);
            Ok(())
        }

        fn late(&mut self, _: u32, place: u32, _: Vec<PageNode>) -> Result<()> {
            panic!("test: a late place {place}")
        }
    }
    let mut pages = Pages(Vec::new());
    let result = conversion.lay_out(document, &mut pages);
    result.expect("test: laid out");
    pages.0
}

/// The texts of a page with their left ends in points
#[cfg(feature = "raster")]
pub(crate) fn texts(page: &PageArea) -> Vec<(&TextRun, f64)> {
    let texts = page.nodes.iter().filter_map(|node| match &node.kind {
        PageNodeKind::Text(run) => Some((run, Length::from_millipoints(node.rect[0]).to_pt())),
        _ => None,
    });
    texts.collect()
}
