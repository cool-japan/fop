//! Random containers in each other, with the places that a model of their geometry gives
//!
//! The model knows nothing of boxes and pages: every container is a rectangle in the
//! coordinates of the one around it, and a turn maps its own coordinates to that rectangle.

use super::super::references::{events, flow, Pages};
use super::super::support::Rng;
use crate::area::page::PageNodeKind;
use std::fmt::Write;

/// The page is 10pt larger than its body on all sides.
const BODY: [f64; 2] = [400.0, 600.0];

/// The inside of a container
#[derive(Clone, Copy)]
struct Area {
    /// Where the point (x, y) in it is on the page: at `at + x * right + y * down`
    at: [f64; 2],
    right: [f64; 2],
    down: [f64; 2],
    /// The length of its lines and its other size
    size: [f64; 2],
    /// Whether lines begin at the right
    is_from_right: bool,
}

impl Area {
    fn page(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [0, 1].map(|axis| self.at[axis] + x * self.right[axis] + y * self.down[axis])
    }

    /// The inside of the rectangle at (x, y) in this area, turned to the left by so many
    /// quarters
    /// The upper left corner of a rectangle in it, as it is seen on the page
    fn corner(&self, [x, y, width, height]: [f64; 4]) -> [f64; 2] {
        let ends = [self.page([x, y]), self.page([x + width, y + height])];
        [0, 1].map(|axis| ends[0][axis].min(ends[1][axis]))
    }

    fn inside(&self, [x, y, width, height]: [f64; 4], quarters: u64, is_from_right: bool) -> Self {
        let (right, down) = (self.right, self.down);
        let back = |axis: [f64; 2]| axis.map(|a| -a);
        let (corner, right, down, size) = match quarters {
            0 => ([x, y], right, down, [width, height]),
            1 => ([x, y + height], back(down), right, [height, width]),
            2 => (
                [x + width, y + height],
                back(right),
                back(down),
                [width, height],
            ),
            _ => ([x + width, y], down, back(right), [height, width]),
        };
        Self {
            at: self.page(corner),
            right,
            down,
            size,
            is_from_right,
        }
    }
}

struct Model {
    rng: Rng,
    fo: String,
    count: usize,
    /// The names of blocks with their upper left corners as they are seen on the page
    ids: Vec<(String, [f64; 2])>,
    /// The words with the upper left corners of their lines
    words: Vec<(String, [f64; 2])>,
}

impl Model {
    fn below(&mut self, most: u64) -> f64 {
        self.rng.below(most) as f64
    }

    /// Fills an area. How high its content is has to be known before it can be aligned, so
    /// that this is done twice from the same random numbers.
    fn fill(&mut self, area: Area, align: u64, depth: u32) {
        let before = (self.rng.0, self.fo.len(), self.count);
        let marks = (self.ids.len(), self.words.len());
        let height = self.content(area, 0.0, depth);
        let rest = (area.size[1] - height).max(0.0);
        self.rng.0 = before.0;
        self.fo.truncate(before.1);
        self.count = before.2;
        self.ids.truncate(marks.0);
        self.words.truncate(marks.1);
        self.content(area, [0.0, rest / 2.0, rest][align as usize], depth);
    }

    /// Gives the height of the content, which begins at `top`.
    fn content(&mut self, area: Area, top: f64, depth: u32) -> f64 {
        let mut y = top;
        for _ in 0..=self.rng.below(3) {
            y += match self.rng.below(4) {
                0 | 1 if depth < 4 => self.container(area, y, depth + 1),
                2 if depth < 4 => {
                    self.placed(area, depth + 1);
                    0.0
                }
                _ => self.word(area, y),
            };
        }
        // A block that is sure to be there after what takes no room
        y += self.word(area, y);
        y - top
    }

    fn word(&mut self, area: Area, y: f64) -> f64 {
        let name = format!("w{:03}", self.count);
        self.count += 1;
        write!(
            self.fo,
            r#"<fo:block id="{name}" start-indent="0pt" end-indent="0pt">{name}</fo:block>"#
        )
        .expect("test: written");
        let at = area.corner([0.0, y, area.size[0], 12.0]);
        self.ids.push((name.clone(), at));
        let x = if area.is_from_right {
            area.size[0] - 24.0
        } else {
            0.0
        };
        self.words.push((name, area.page([x, y])));
        12.0
    }

    /// The attributes that all containers have, and what they are
    fn inside(&mut self) -> (String, u64, bool, u64) {
        let quarters = self.rng.below(4);
        let is_from_right = self.rng.one_in(3);
        let align = self.rng.below(3);
        let mode = if is_from_right { "rl-tb" } else { "lr-tb" };
        let words = ["before", "center", "after"][align as usize];
        // A turn to the right can be given as a negative one.
        let turn = if quarters == 3 && self.rng.one_in(2) {
            "-90".to_owned()
        } else {
            (quarters * 90).to_string()
        };
        let given = format!(
            r#"reference-orientation="{turn}" writing-mode="{mode}" display-align="{words}""#
        );
        (given, quarters, is_from_right, align)
    }

    fn open(&mut self, attributes: &str) -> String {
        let name = format!("c{:03}", self.count);
        self.count += 1;
        write!(self.fo, r#"<fo:block-container id="{name}" {attributes}>"#).expect("test: written");
        name
    }

    fn container(&mut self, area: Area, y: f64, depth: u32) -> f64 {
        let [width, height] = [60.0 + self.below(60), 60.0 + self.below(60)];
        let (margin, padding) = (1.0 + self.below(8), self.below(4));
        // The side where the lines of the area around it begin
        let side = if area.is_from_right { "right" } else { "left" };
        let (given, quarters, is_from_right, align) = self.inside();
        let name = self.open(&format!(
            r#"margin-{side}="{margin}pt" padding="{padding}pt" width="{width}pt" height="{height}pt" {given}"#
        ));
        let x = if area.is_from_right {
            area.size[0] - margin - padding - width
        } else {
            margin + padding
        };
        let outer = [
            x - padding,
            y,
            width + 2.0 * padding,
            height + 2.0 * padding,
        ];
        self.ids.push((name, area.corner(outer)));
        let rect = [x, y + padding, width, height];
        self.fill(area.inside(rect, quarters, is_from_right), align, depth);
        self.fo.push_str("</fo:block-container>");
        height + 2.0 * padding
    }

    fn placed(&mut self, area: Area, depth: u32) {
        let is_fixed = self.rng.one_in(4);
        let around = if is_fixed {
            Area {
                at: [0.0; 2],
                right: [1.0, 0.0],
                down: [0.0, 1.0],
                size: BODY.map(|size| size + 20.0),
                is_from_right: false,
            }
        } else {
            area
        };
        let padding = self.below(4);
        let mut given = format!(
            r#"absolute-position="{}" padding="{padding}pt""#,
            if is_fixed { "fixed" } else { "absolute" }
        );
        let mut rect = [0.0; 4];
        for (axis, [first, second, size]) in
            [["left", "right", "width"], ["top", "bottom", "height"]]
                .into_iter()
                .enumerate()
        {
            let whole = around.size[axis];
            let (near, far, len) = (self.below(20), self.below(20), 40.0 + self.below(60));
            // Words need 24pt.
            let is_wide = whole - near - far >= 24.0;
            let (at, len) = match self.rng.below(3) {
                kind if kind == 0 || kind == 2 && !is_wide => {
                    write!(given, r#" {first}="{near}pt" {size}="{len}pt""#)
                        .expect("test: written");
                    (near, len)
                }
                1 => {
                    write!(given, r#" {second}="{far}pt" {size}="{len}pt""#)
                        .expect("test: written");
                    (whole - far - len, len)
                }
                _ => {
                    write!(given, r#" {first}="{near}pt" {second}="{far}pt""#)
                        .expect("test: written");
                    (near, whole - near - far)
                }
            };
            (rect[axis], rect[axis + 2]) = (at, len);
        }
        let (inside, quarters, is_from_right, align) = self.inside();
        let name = self.open(&format!("{given} {inside}"));
        let [x, y, width, height] = rect;
        let outer = [
            x - padding,
            y - padding,
            width + 2.0 * padding,
            height + 2.0 * padding,
        ];
        self.ids.push((name, around.corner(outer)));
        self.fill(around.inside(rect, quarters, is_from_right), align, depth);
        self.fo.push_str("</fo:block-container>");
    }
}

/// The lines of the first page with their upper left corners on it, through all turns
fn words(pages: &Pages) -> Vec<(String, [f64; 2])> {
    let mut words = Vec::new();
    // The matrices around a node, from the outermost one on, with the ends of their windows
    let mut turns: Vec<(u32, [f64; 6])> = Vec::new();
    let mut top = 0.0;
    for (number, node) in (0..).zip(&pages.pages[0].nodes) {
        turns.retain(|&(end, _)| number < end);
        let rect = node.rect.map(|at| f64::from(at) / 1000.0);
        match &node.kind {
            PageNodeKind::Viewport {
                transform: Some(matrix),
                ..
            } => {
                let [a, b, c, d, e, f] = matrix.map(f64::from);
                turns.push((node.end, [a, b, c, d, e / 1000.0, f / 1000.0]));
            }
            PageNodeKind::Line { .. } => top = rect[1],
            PageNodeKind::Text(run) => {
                let text = run.line.positions().map(|glyph| glyph.cluster_text);
                let out = |[x, y]: [f64; 2], (_, m): &(u32, [f64; 6])| {
                    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
                };
                let at = turns.iter().rev().fold([rect[0], top], out);
                words.push((text.collect(), at));
            }
            _ => {}
        }
    }
    words
}

/// Containers with a size or a position, turned or not, with lines from both sides, inside of
/// each other. The corner of each of them and of every block is where the model has it.
#[test]
fn nested_containers_are_where_the_model_has_them() {
    for seed in 1..=120 {
        let mut model = Model {
            rng: Rng(seed * 0x9E37_79B9 + 11),
            fo: String::new(),
            count: 0,
            ids: Vec::new(),
            words: Vec::new(),
        };
        let body = Area {
            at: [10.0; 2],
            right: [1.0, 0.0],
            down: [0.0, 1.0],
            size: BODY,
            is_from_right: false,
        };
        model.content(body, 0.0, 0);
        let tree = flow(BODY.map(|size| size as u32).into(), &model.fo);
        let (pages, found) = events(&tree);
        let context = |what: &str| format!("{what}, seed {seed}, {found:?}\n{}", model.fo);
        assert_eq!(pages.pages.len(), 1, "{}", context("pages"));
        assert!(
            found.iter().all(|(id, _)| id == "layout.content-overflow"),
            "{}",
            context("events")
        );
        model.ids.sort_by(|a, b| a.0.cmp(&b.0));
        let ids = pages.ids();
        assert_eq!(ids.len(), model.ids.len(), "{}", context("ids"));
        for ((name, at), (id, _, x, y)) in model.ids.iter().zip(&ids) {
            let is_near = (at[0] - x).abs() < 0.02 && (at[1] - y).abs() < 0.02;
            assert!(
                name == id && is_near,
                "{}",
                context(&format!("{name} at {at:?}, {id} at {x} {y}"))
            );
        }
        let mut words = words(&pages);
        words.sort_by(|a, b| a.0.cmp(&b.0));
        model.words.sort_by(|a, b| a.0.cmp(&b.0));
        assert_eq!(words.len(), model.words.len(), "{}", context("words"));
        for (word, expected) in words.iter().zip(&model.words) {
            let is_near = (0..2).all(|axis| (word.1[axis] - expected.1[axis]).abs() < 0.02);
            assert!(
                word.0 == expected.0 && is_near,
                "{}",
                context(&format!("{word:?} for {expected:?}"))
            );
        }
    }
}
