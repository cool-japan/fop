//! Random documents against the model of [`whole`](super::whole)
//!
//! The model gets the blocks as they stand in the document, not the boxes that the
//! source has made of them. Pages end only where a block asks for it.

use super::support::{frame_of, Rng};
use super::text::{document, Job, EDGE};
use super::whole::{Area, Event, Flow};
use crate::area::page::{PageNode, PageNodeKind};
use crate::flow::axes::Axes;
use crate::flow::element::{BreakTo, Elastic};
use crate::flow::frame::{Edge, Frame, FrameKind, SpaceSpec};
use crate::flow::Mpt;
use fop_core::style::Keep;
use std::fmt::Write;
use std::sync::Arc;

const LINE: Mpt = 12_000;

/// A document while it is written, and what stands in it
#[derive(Default)]
struct Writer {
    text: String,
    events: Vec<Event>,
    /// The number of the last block
    id: u32,
}

impl Writer {
    fn is_forced(event: &Event) -> bool {
        match event {
            Event::Open(frame) => frame.break_before != BreakTo::None,
            Event::Close(frame) => frame.break_after != BreakTo::None,
            Event::Box(_) => false,
        }
    }

    fn is_box(event: &Event) -> bool {
        matches!(event, Event::Box(_))
    }

    /// Blocks, objects without areas and single lines in each other
    fn content(&mut self, rng: &mut Rng, parent: Option<&Arc<Frame>>, depth: u32) {
        let is_block = parent.is_some_and(|parent| parent.kind == FrameKind::Block);
        let mut can_have_text = is_block;
        for _ in 0..rng.below(4) {
            match rng.below(8) {
                0 | 1 if can_have_text => {
                    self.text.push('x');
                    self.events.push(Event::Box(LINE));
                    // Two texts would be one line.
                    can_have_text = false;
                    continue;
                }
                2 => self.text.push(' '),
                3 if depth > 0 => {
                    // Text in it could belong to that around it.
                    let name = if is_block && rng.one_in(2) {
                        "inline"
                    } else {
                        "wrapper"
                    };
                    let _ = write!(self.text, r#"<fo:{name} space-before="9pt">"#);
                    self.block(rng, parent, depth - 1);
                    let _ = write!(self.text, "</fo:{name}>");
                    can_have_text = is_block;
                }
                4 => self.text.push_str(
                    "<fo:float float=\"before\"><fo:block break-before=\"page\">y</fo:block></fo:float>",
                ),
                _ => {
                    self.block(rng, parent, depth);
                    can_have_text = is_block;
                }
            }
        }
    }

    fn block(&mut self, rng: &mut Rng, parent: Option<&Arc<Frame>>, depth: u32) {
        self.id += 1;
        let id = self.id;
        // A container of which nothing else is asked is a block at whose edges spaces end.
        let is_container = rng.one_in(5);
        let name = if is_container {
            "block-container"
        } else {
            "block"
        };
        let _ = write!(self.text, r#"<fo:{name} id="{id}""#);
        let mut attribute = |name: &str, value: &str| {
            let _ = write!(self.text, r#" {name}="{value}""#);
        };
        let conditionality = |retain: bool| if retain { "retain" } else { "discard" };
        let points = |len: Mpt| format!("{}pt", len / 1_000);
        let kind = if is_container {
            FrameKind::Reference(Axes::default())
        } else {
            FrameKind::Block
        };
        let frame = frame_of(kind, parent, id, Keep::default(), |frame| {
            for (side, name) in ["before", "after"].into_iter().enumerate() {
                if rng.one_in(2) {
                    let opt = rng.below(12) as Mpt * 1_000;
                    let space = SpaceSpec {
                        len: Elastic::rigid(opt),
                        precedence: (!rng.one_in(6)).then_some(rng.one_in(4).into()),
                        retain: rng.one_in(3),
                    };
                    frame.space[side] = space;
                    let name = format!("space-{name}");
                    attribute(&name, &points(opt));
                    let precedence = space.precedence.map_or("force".into(), |p| p.to_string());
                    attribute(&format!("{name}.precedence"), &precedence);
                    attribute(
                        &format!("{name}.conditionality"),
                        conditionality(space.retain),
                    );
                }
                if rng.one_in(4) {
                    let edge = Edge {
                        border: rng.below(3) as Mpt * 1_000,
                        padding: rng.below(3) as Mpt * 1_000,
                        retain_border: rng.one_in(2),
                        retain_padding: rng.one_in(2),
                    };
                    frame.edge[side] = edge;
                    attribute(&format!("border-{name}-style"), "solid");
                    let border = format!("border-{name}-width");
                    attribute(&border, &points(edge.border));
                    let retain = conditionality(edge.retain_border);
                    attribute(&format!("{border}.conditionality"), retain);
                    let padding = format!("padding-{name}");
                    attribute(&padding, &points(edge.padding));
                    let retain = conditionality(edge.retain_padding);
                    attribute(&format!("{padding}.conditionality"), retain);
                }
                if rng.one_in(7) {
                    let to = [&mut frame.break_before, &mut frame.break_after];
                    *to[side] = BreakTo::Page;
                    attribute(&format!("break-{name}"), "page");
                }
            }
        });
        self.text.push('>');
        self.events.push(Event::Open(Arc::clone(&frame)));
        let start = self.events.len();
        if depth > 0 {
            self.content(rng, Some(&frame), depth - 1);
        }
        let has_edge = frame.edge.iter().any(|edge| !edge.is_empty());
        if has_edge && !self.events[start..].iter().any(Self::is_box) {
            self.events.push(Event::Box(0));
        }
        self.events.push(Event::Close(frame));
        let _ = write!(self.text, "</fo:{name}>");
    }

    /// Where a page begins because a block asks for it: behind everything that ends
    /// with the last box or empty block before
    fn breaks(&self) -> Vec<usize> {
        let mut breaks = Vec::new();
        let mut last = None;
        for (at, event) in self.events.iter().enumerate() {
            if Self::is_forced(event) {
                let place = last.map_or(0, |last: usize| {
                    let after = self.events[last + 1..].iter();
                    last + 1 + after.take_while(|e| matches!(e, Event::Close(_))).count()
                });
                breaks.push(place);
            }
            let is_leaf = matches!(
                self.events[at..],
                [Event::Open(ref open), Event::Close(ref close), ..] if open.id == close.id
            );
            if Self::is_box(event) || is_leaf {
                last = Some(at);
            }
        }
        // A break at the end has nothing behind it.
        breaks.retain(|at| *at < self.events.len());
        breaks.dedup();
        breaks
    }

    /// An empty block that stands alone on its page has an area there.
    fn fill_pages(&mut self) {
        let mut ends = self.breaks();
        ends.push(self.events.len());
        for page in ends.windows(2).rev() {
            let content = &self.events[page[0]..page[1]];
            if content.iter().any(Self::is_box) {
                continue;
            }
            let leaf = content.windows(2).position(
                |two| matches!(two, [Event::Open(open), Event::Close(close)] if open.id == close.id),
            );
            let leaf = leaf.expect("test: an empty block");
            self.events.insert(page[0] + leaf + 1, Event::Box(0));
        }
    }
}

/// Whether an area is the text of a before-float
fn is_float(node: &PageNode) -> bool {
    matches!(&node.kind, PageNodeKind::Text(run) if run.line.text.contains('y'))
}

/// Blocks of every shape, from their attributes to the edges on the page
#[test]
fn random_documents_are_laid_out_as_the_model_has_it() {
    let mut rng = Rng(3);
    let (mut documents, mut areas, mut open, mut pages) = (0, 0, 0, 0);
    while documents < 800 {
        let mut writer = Writer::default();
        for _ in 0..3 {
            writer.content(&mut rng, None, 4);
        }
        if !writer.events.iter().any(Writer::is_box) {
            continue;
        }
        documents += 1;
        writer.fill_pages();
        let mut ends = writer.breaks();
        // Empty blocks alone do not make a first page.
        let first = writer.events.iter().position(Writer::is_box);
        ends.retain(|at| Some(*at) > first);
        ends.insert(0, 0);
        ends.push(writer.events.len());
        let text = &writer.text;
        let flow = Flow::new(std::mem::take(&mut writer.events));

        let tree = document((200, 4_000), text);
        let found = Job::new().pages(&tree);
        assert_eq!(found.len(), ends.len() - 1, "{text}");
        let mut floats = 0;
        for (number, (page, ends)) in found.iter().zip(ends.windows(2)).enumerate() {
            // Every before-float is a line at the top of a page. The text begins below them.
            let above = page.nodes.iter().filter(|node| is_float(node)).count();
            floats += above;
            let above = above as Mpt * LINE;
            let blocks = page.nodes.iter().filter_map(|node| {
                let PageNodeKind::Block(decoration) = &node.kind else {
                    return None;
                };
                let id = tree.get(node.node?)?.id.as_ref()?.parse().ok()?;
                let [_, top, _, height] = node.rect.map(Mpt::from);
                let top = top - Mpt::from(EDGE) - above;
                let [before, _, after, _] = decoration.open;
                Some((id, [top, top + height], [before, after]))
            });
            let blocks: Vec<Area> = blocks.collect();
            let expected = flow.areas(ends[0], ends[1], true);
            assert_eq!(blocks, expected, "page {number} of {text}");
            areas += blocks.len();
            open += blocks.iter().filter(|area| area.2 != [false; 2]).count();
        }
        assert_eq!(floats, text.matches("y<").count(), "{text}");
        pages += found.len();
    }
    assert!(
        areas > 6_000 && open > 1_500 && pages > 1_500,
        "{areas} {open} {pages}"
    );
}
