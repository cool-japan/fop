//! The areas of inline objects in one line: borders, backgrounds and links
//!
//! An object that is broken over lines has an area in each of them. If text of the other
//! direction parts it within a line, it has several there.

use super::items::ParagraphText;
use super::metrics::{is_decorated, Reach};
use super::place::points;
use crate::area::{close, open, Decoration, PageNode, PageNodeKind};
use crate::flow::frame::{Frame, FrameId};
use crate::flow::Mpt;
use fop_types::NumberMap;
use std::sync::Arc;

/// Where an edge of an object is on the page
#[derive(Clone, Copy, Debug)]
pub(super) struct EdgeMark {
    pub frame: FrameId,
    /// The outer side of its border
    pub x: Mpt,
    /// Whether the border is there. It is not if the object is broken, unless it is
    /// retained.
    pub border: bool,
}

/// An object that has begun
#[derive(Debug)]
struct OpenBox {
    frame: FrameId,
    left: Mpt,
    /// Whether it has its border at the left
    border: bool,
    link: Option<usize>,
    decoration: Option<usize>,
}

/// The objects around the place where a line is painted
#[derive(Debug)]
pub(super) struct BoxStack<'p> {
    text: &'p ParagraphText,
    baseline: i32,
    /// How far the line reaches without what is aligned with its edges
    reach: Reach,
    open: Vec<OpenBox>,
    /// Where each of them is in the stack
    places: NumberMap<FrameId, usize>,
    /// The edges since the last content
    pub marks: Vec<EdgeMark>,
    /// Where the last content ends
    pub end: Mpt,
}

impl<'p> BoxStack<'p> {
    pub fn new(text: &'p ParagraphText, (baseline, reach): (i32, Reach), x: Mpt) -> Self {
        Self {
            text,
            baseline,
            reach,
            open: Vec::new(),
            places: NumberMap::default(),
            marks: Vec::new(),
            end: x,
        }
    }

    /// Goes to content in a frame: ends the objects that are not around it, and begins
    /// the others.
    pub fn enter(&mut self, nodes: &mut Vec<PageNode>, frame: &Arc<Frame>, x: Mpt) {
        if self.text.boxes.is_empty() {
            return;
        }
        let mut inner = Vec::new();
        let mut next = Some(frame);
        let mut stay = 0;
        while let Some(frame) = next {
            super::collect::work(1);
            if let Some(at) = self.places.get(&frame.id) {
                stay = at + 1;
                break;
            }
            inner.push(frame);
            next = frame.around();
        }
        let marks = self.take_marks();
        self.leave(nodes, stay, &marks);
        // An object without an edge here begins where the first one in it does.
        let mut left = x;
        let lefts: Vec<_> = inner
            .iter()
            .map(|frame| {
                let mark = marks.get(&frame.id);
                left = mark.map_or(left, |mark| mark.x);
                (left, mark.is_some_and(|mark| mark.border))
            })
            .collect();
        for (frame, (left, border)) in inner.into_iter().zip(lefts).rev() {
            self.places.insert(frame.id, self.open.len());
            let mut own = OpenBox {
                frame: frame.id,
                left,
                border,
                link: None,
                decoration: None,
            };
            if self.text.boxes.contains_key(&frame.id) {
                let mut add = |kind| {
                    let node = PageNode::new(Some(frame.node), [0; 4], kind);
                    open(nodes, node)
                };
                let link = self.text.links.get(&frame.node);
                own.link = link.map(|link| add(PageNodeKind::Link(link.clone())));
                own.decoration = is_decorated(&frame.style).then(|| {
                    let style = Arc::clone(&frame.style);
                    let decoration = Decoration {
                        style,
                        open: [false; 4],
                        goes_on: false,
                    };
                    add(PageNodeKind::InlineBox(decoration))
                });
            }
            self.open.push(own);
        }
    }

    /// Ends all objects at the end of the line.
    pub fn finish(mut self, nodes: &mut Vec<PageNode>) {
        let marks = self.take_marks();
        self.leave(nodes, 0, &marks);
    }

    fn take_marks(&mut self) -> NumberMap<FrameId, EdgeMark> {
        let marks = std::mem::take(&mut self.marks);
        marks.into_iter().map(|mark| (mark.frame, mark)).collect()
    }

    /// Ends the objects above the first `stay` ones.
    fn leave(
        &mut self,
        nodes: &mut Vec<PageNode>,
        stay: usize,
        marks: &NumberMap<FrameId, EdgeMark>,
    ) {
        let mut right = self.end;
        while self.open.len() > stay {
            let Some(own) = self.open.pop() else {
                return;
            };
            self.places.remove(&own.frame);
            let mark = marks.get(&own.frame);
            right = mark.map_or(right, |mark| mark.x);
            let Some(&(edge, Reach { above, below })) = self.text.boxes.get(&own.frame) else {
                continue;
            };
            let baseline = Mpt::from(self.baseline) - self.reach.edge(edge);
            let rect = [
                points(own.left),
                points(baseline - above),
                points((right - own.left).max(0)),
                points((above + below).max(0)),
            ];
            if let Some(at) = own.decoration {
                close(nodes, at);
                if let Some(node) = nodes.get_mut(at) {
                    node.rect = rect;
                    if let PageNodeKind::InlineBox(decoration) = &mut node.kind {
                        let has_border = mark.is_some_and(|mark| mark.border);
                        decoration.open = [false, !has_border, false, !own.border];
                    }
                }
            }
            if let Some(at) = own.link {
                close(nodes, at);
                // What is higher than the text can be clicked as well.
                let inside = nodes.get(at + 1..).unwrap_or_default();
                let ends = inside.iter().map(|node| {
                    let [_, y, _, height] = node.rect;
                    (y, y.saturating_add(height))
                });
                let own_ends = (rect[1], rect[1].saturating_add(rect[3]));
                let (top, bottom) = ends.fold(own_ends, |(top, bottom), (from, to)| {
                    (top.min(from), bottom.max(to))
                });
                if let Some(node) = nodes.get_mut(at) {
                    node.rect = [rect[0], top, rect[2], bottom.saturating_sub(top)];
                }
            }
            // White space that vanished leaves nothing of an object.
            let first = own.link.or(own.decoration);
            if let Some(first) = first.filter(|_| rect[2] == 0) {
                let count = usize::from(own.link.is_some()) + usize::from(own.decoration.is_some());
                if nodes.len() == first + count {
                    nodes.truncate(first);
                }
            }
        }
    }
}
