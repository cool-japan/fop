//! The output model of the layout engine: finished pages and where they go
//!
//! A page is one vector of [`PageNode`]s in painting order. It goes to a
//! [`PageSink`] as soon as it cannot change, and nothing refers to it afterwards.
//!
//! All places are in millipoints. They are physical, whatever the writing mode is:
//! `x` grows to the right and `y` downwards from the upper left corner of the page.
//! Only below a [`PageNodeKind::Viewport`] with a transform are they in the
//! coordinates that the transform starts from.

use fop_core::{ComputedStyle, NodeId};
use fop_fonts::ShapedLine;
use fop_resources::ImageId;
use fop_types::Result;
use std::ops::Range;
use std::sync::Arc;

/// A finished page
#[derive(Clone, Debug, Default)]
pub struct PageArea {
    /// Number of the page in the document, from 0
    pub index: u32,
    /// The page number as it is printed, such as `iv`
    pub label: Arc<str>,
    /// Width and height
    pub size: (i32, i32),
    /// The page was added for `force-page-count` or a break to an odd or even page.
    pub blank: bool,
    /// What is on the page, in painting order; see [`PageNode::end`]
    pub nodes: Vec<PageNode>,
    /// The numbers of the [`PageNodeKind::Late`] places on this page whose content
    /// is still to come
    pub late: Vec<u32>,
    /// The ids of the objects that have their first area on this page
    pub ids: Vec<(Arc<str>, PagePoint)>,
}

/// A place in the document that a link or a citation can lead to
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PagePoint {
    /// [`PageArea::index`]
    pub page: u32,
    /// [`PageArea::label`]
    pub label: Arc<str>,
    /// `x` and `y` on the page
    pub at: (i32, i32),
}

/// An area of a page
#[derive(Clone, Debug)]
pub struct PageNode {
    /// The descendants of node `n` are the nodes `n + 1..end`.
    pub end: u32,
    /// The formatting object that made the area
    pub node: Option<NodeId>,
    /// `x`, `y`, width and height. For boxes it is the border rectangle.
    pub rect: [i32; 4],
    /// What the area is
    pub kind: PageNodeKind,
}

/// What an area is and how it is painted
///
/// `Text`, `Leader`, `Image` and `Late` have no descendants.
#[derive(Clone, Debug)]
pub enum PageNodeKind {
    /// The window of a region or container onto its content
    Viewport {
        /// The matrix `[a, b, c, d, e, f]` from the coordinates of the descendants to
        /// those around the viewport: `x' = a x + c y + e` and `y' = b x + d y + f`,
        /// with `e` and `f` in millipoints. `None` if they are the same.
        transform: Option<[f32; 6]>,
        /// Nothing is painted outside of the rectangle.
        clip: bool,
    },
    /// One of several columns side by side, or a part of it above or below a block with
    /// `span="all"`. It has no picture of its own, but what is in it is read before the next
    /// column.
    Column,
    /// A box of a block-level object, with its background and borders
    Block(Decoration),
    /// A line
    Line {
        /// `y` of the baseline
        baseline: i32,
    },
    /// The part of an inline-level object that is in one line
    InlineBox(Decoration),
    /// Text in one style; the rectangle begins at the start of the glyphs.
    Text(TextRun),
    /// The rule of an `fo:leader`, which fills the rectangle. Dots and other content
    /// of leaders are texts.
    Leader(LeaderRun),
    /// An image, which fills the rectangle
    Image(ImageId),
    /// A clickable rectangle. It may stand around its content or beside it.
    Link(LinkTarget),
    /// A place for content that depends on later pages, such as a line with a
    /// citation; see [`PageSink::late`]. The number is unique in the document.
    Late(u32),
}

/// Background and borders of a box
#[derive(Clone, Debug)]
pub struct Decoration {
    /// The style of the object
    pub style: Arc<ComputedStyle>,
    /// The sides where the box goes on in another part, so that there is no border:
    /// top, right, bottom, left
    pub open: [bool; 4],
    /// Whether a block-level object goes on in a later part, also if it has a border here because of
    /// `conditionality="retain"`
    pub goes_on: bool,
}

/// Glyphs with their style
#[derive(Clone, Debug)]
pub struct TextRun {
    /// The glyphs. They begin at the left edge of the rectangle of the node. Images and
    /// leaders are nodes of their own, so a run of the kind
    /// [`Object`](fop_fonts::RunKind::Object) is a U+FFFC that the user has typed.
    pub line: Arc<ShapedLine>,
    /// `y` of the baseline of these glyphs, after `baseline-shift`
    pub baseline: i32,
    /// Colour and decoration. Fonts, sizes and spacing are those of `line`.
    pub style: Arc<ComputedStyle>,
    /// Where the text comes from
    pub origin: Origin,
}

/// The text of a paragraph, and the objects of the document that it comes from
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origins {
    /// The text of all lines, with the white space that vanishes at their ends. U+FFFC stands
    /// for an image, a leader or a container, and page numbers can be other ones on the page.
    pub text: Arc<str>,
    /// For each part the byte at which it begins, and the text or object that it comes from
    pub nodes: Vec<(u32, NodeId)>,
}

impl Origins {
    /// The text or object that the character at a byte comes from
    #[must_use]
    pub fn node_at(&self, offset: u32) -> Option<NodeId> {
        let after = self.nodes.partition_point(|(start, _)| *start <= offset);
        let node = self.nodes.get(after.saturating_sub(1));
        node.map(|(_, node)| *node)
    }
}

/// The part of a paragraph that a [`TextRun`] shows
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Origin {
    /// The paragraph
    pub paragraph: Arc<Origins>,
    /// Bytes of the text of the paragraph
    pub range: Range<u32>,
}

impl Origin {
    /// A text that is in no paragraph of the document
    #[must_use]
    pub fn of(node: NodeId, text: &str) -> Self {
        Self {
            range: 0..index(text.len()),
            paragraph: Arc::new(Origins {
                text: text.into(),
                nodes: vec![(0, node)],
            }),
        }
    }
}

/// The rule of a leader
#[derive(Clone, Debug)]
pub struct LeaderRun {
    /// `color` and `rule-style`; the thickness is the height of the rectangle.
    pub style: Arc<ComputedStyle>,
}

/// Where a link leads
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum LinkTarget {
    /// The object with this `id`
    Id(Arc<str>),
    /// A resource outside of the document; without `url(...)`
    Uri(Arc<str>),
}

impl PageNode {
    /// An area for [`open`], which sets its end
    #[must_use]
    pub fn new(node: Option<NodeId>, rect: [i32; 4], kind: PageNodeKind) -> Self {
        Self {
            end: 1,
            node,
            rect,
            kind,
        }
    }
}

/// Adds an area to those of a page or of a late place. What is added until [`close`]
/// is called with the result becomes its descendants; without that it has none.
pub fn open(nodes: &mut Vec<PageNode>, node: PageNode) -> usize {
    let at = nodes.len();
    nodes.push(node);
    close(nodes, at);
    at
}

/// Makes everything after the area `at` its descendants.
pub fn close(nodes: &mut [PageNode], at: usize) {
    let end = index(nodes.len());
    if let Some(node) = nodes.get_mut(at) {
        node.end = end;
    }
}

/// Adds areas whose [`PageNode::end`] counts from the first of them, such as those of
/// a line that was built on its own.
pub fn append(nodes: &mut Vec<PageNode>, others: impl IntoIterator<Item = PageNode>) {
    let first = index(nodes.len());
    nodes.extend(others.into_iter().map(|node| PageNode {
        end: node.end.saturating_add(first),
        ..node
    }));
}

/// Memory ends long before `u32` does.
fn index(len: usize) -> u32 {
    u32::try_from(len).unwrap_or(u32::MAX)
}

/// The characters of a [`TextRun`] in the order of reading, with the hyphen that is there
/// because the line ends
///
/// [`ShapedLine::text`] is the text of the whole paragraph instead.
pub fn line_text(line: &ShapedLine) -> String {
    let mut runs: Vec<_> = line.runs.iter().collect();
    runs.sort_by_key(|run| (run.range.start, run.range.end));
    let mut text = String::new();
    for run in runs {
        let range = run.range.start as usize..run.range.end as usize;
        match run.hyphen {
            Some(hyphen) => text.push(hyphen),
            None => text.push_str(line.text.get(range).unwrap_or_default()),
        }
    }
    text
}

/// Takes the pages of a document while it is laid out
pub trait PageSink {
    /// Takes the next page. It is complete but for the places in
    /// [`PageArea::late`].
    ///
    /// # Errors
    ///
    /// An error ends the layout.
    fn page(&mut self, page: PageArea) -> Result<()>;

    /// Takes the content of the place with the number `place` on the page with the
    /// index `page`, which has been handed over before. Every place gets its content
    /// once, before the end of the document. The nodes are in the coordinates of the
    /// place, and [`PageNode::end`] counts from the first of them.
    ///
    /// # Errors
    ///
    /// An error ends the layout.
    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> Result<()>;
}

// Pages can be painted by another thread than the one that lays out.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<PageArea>();
};

#[cfg(test)]
mod tests {
    use super::*;
    use fop_context::Context;
    use fop_fonts::{
        BaseDirection, FontPolicy, FontRequest, FontSession, FontSet, LineBreakRule, LineEnd,
        ParagraphInput, StandardFonts, TextSpan, TextStyle,
    };
    use fop_types::Length;

    fn line(baseline: i32) -> PageNode {
        PageNode::new(None, [0; 4], PageNodeKind::Line { baseline })
    }

    #[test]
    fn descendants_are_the_nodes_up_to_the_end() {
        let mut alone = Vec::new();
        let first = open(&mut alone, line(3));
        open(&mut alone, line(4));
        close(&mut alone, first);
        open(&mut alone, line(5));

        let mut nodes = Vec::new();
        let outer = open(&mut nodes, line(0));
        open(&mut nodes, line(1));
        let inner = open(&mut nodes, line(2));
        append(&mut nodes, alone);
        close(&mut nodes, inner);
        close(&mut nodes, outer);
        open(&mut nodes, line(6));
        let found = nodes.iter().map(|node| match node.kind {
            PageNodeKind::Line { baseline } => (baseline, node.end),
            _ => panic!("test: only lines"),
        });
        let found: Vec<(i32, u32)> = found.collect();
        let expected = [(0, 6), (1, 2), (2, 6), (3, 5), (4, 5), (5, 6), (6, 7)];
        assert_eq!(found, expected);
    }

    /// A line in Courier 10pt from a part of a text
    fn line_of(text: &str, range: std::ops::Range<u32>, end: LineEnd) -> ShapedLine {
        let policy = FontPolicy {
            need_embedding: false,
            standard_fonts: StandardFonts::ByName,
        };
        let session = FontSession::new(FontSet::standard_only(), policy);
        let style = TextStyle::new(FontRequest::new("Courier"), Length::from_pt(10.0));
        let input = ParagraphInput {
            text,
            spans: &[TextSpan {
                range: 0..text.len() as u32,
                style: Arc::new(style),
            }],
            base_direction: BaseDirection::Auto,
            line_break: LineBreakRule::Strict,
            word_breaks: &[],
        };
        let paragraph = session.shape_paragraph(&Context::default(), &input);
        let paragraph = paragraph.expect("test: paragraph");
        let line = paragraph.line(&session, range, end);
        line.expect("test: line")
    }

    #[test]
    fn glyphs_can_be_read_as_text() {
        for (text, range, end, expected) in [
            // Only the part of the paragraph that is on the line
            ("one two three", 4..7, LineEnd::Plain, "two"),
            // A hyphen at a soft one, and inside of a word
            ("co\u{ad}op", 0..4, LineEnd::Hyphen, "co\u{2010}"),
            ("coop", 0..2, LineEnd::Hyphen, "co\u{2010}"),
            // A soft hyphen that does not show stays.
            ("co\u{ad}op", 0..6, LineEnd::Plain, "co\u{ad}op"),
            // The user has typed this character.
            ("a\u{fffc}b", 0..5, LineEnd::Plain, "a\u{fffc}b"),
        ] {
            assert_eq!(line_text(&line_of(text, range, end)), expected, "{text:?}");
        }
    }

    /// The runs of a line with Hebrew are in the order of the page, its text in that of
    /// reading.
    #[test]
    fn text_is_in_the_order_of_reading() {
        let text = "\u{5d0}\u{5d1} one \u{5d2}\u{5d3}";
        let line = line_of(text, 0..text.len() as u32, LineEnd::Plain);
        assert!(line.runs.len() > 1);
        assert!(line.runs[0].range.start > 0);
        assert_eq!(line_text(&line), text);
        let first = line.part(0..1);
        let range = first.runs[0].range.start as usize..first.runs[0].range.end as usize;
        assert_eq!(line_text(&first), &text[range]);
    }
}
