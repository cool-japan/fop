//! `fo:external-graphic` and `fo:instream-foreign-object`: their sizes, and what of the
//! image can be seen (6.6.5, 6.6.6)
//!
//! The viewport is the content rectangle of the object. The image is scaled to its
//! content size and stands in the viewport as `text-align` and `display-align` say.

use crate::area::page::{close, open, PageNode, PageNodeKind};
use crate::flow::Mpt;
use fop_core::style::{
    AutoLength, ContentSize, DisplayAlign, LengthConditional, LengthRange, Overflow, Scaling,
    TextAlign, WritingMode,
};
use fop_core::{ComputedStyle, NodeId};
use fop_resources::ImageId;
use fop_types::Length;

/// The resolution of images that do not have one, in dots per inch
pub(super) const DEFAULT_DPI: f64 = 72.0;

/// A graphic with its sizes
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Graphic {
    /// The image; `None` if it cannot be shown and only has its room
    pub image: Option<ImageId>,
    /// The width of the viewport. Borders and padding at its sides belong to the line.
    pub width: Mpt,
    /// The height of the border rectangle
    pub height: Mpt,
    /// Border and padding under the viewport
    pub below: Mpt,
    /// The height of the viewport
    pub inner: Mpt,
    /// Where the image is in the viewport: x and y from its upper left corner, width
    /// and height
    pub content: [Mpt; 4],
    /// Whether nothing is painted outside of the viewport
    pub clip: bool,
}

impl Graphic {
    /// The graphic for an image that has this size of its own.
    ///
    /// Percentages of widths refer to `base`. Those of heights count as `auto`, since
    /// the height of the block around it is not known before it is laid out (7.15.6).
    pub fn new(
        style: &ComputedStyle,
        base: Length,
        image: Option<ImageId>,
        intrinsic: (Length, Length),
    ) -> Self {
        let own = [intrinsic.0.to_mpt().max(0), intrinsic.1.to_mpt().max(0)];
        let given = &style.graphic;
        let limits = [
            Limits::new(&style.dimensions.inline_progression, Some(base)),
            Limits::new(&style.dimensions.block_progression, None),
        ];
        let sizes = [given.content_width, given.content_height];
        let factors = [0, 1].map(|axis| factor(sizes[axis], own[axis], &limits[axis]));
        let factors = match (factors, given.scaling) {
            ([None, None], _) => [1.0; 2],
            ([Some(one), None] | [None, Some(one)], Scaling::Uniform) => [one; 2],
            // With both, the image keeps its shape and fits into both.
            ([Some(x), Some(y)], Scaling::Uniform) => [x.min(y); 2],
            ([x, y], Scaling::NonUniform) => [x.unwrap_or(1.0), y.unwrap_or(1.0)],
        };
        let content = [0, 1].map(|axis| (own[axis] as f64 * factors[axis]).round() as Mpt);
        let [width, inner] = [0, 1].map(|axis| limits[axis].size(content[axis]));

        let is_from_right = matches!(
            style.language.writing_mode,
            WritingMode::RlTb | WritingMode::RlBt
        );
        let at_start = if is_from_right { width - content[0] } else { 0 };
        let x = match style.text.align {
            TextAlign::Center => (width - content[0]) / 2,
            TextAlign::End | TextAlign::Outside => width - content[0] - at_start,
            _ => at_start,
        };
        let y = match style.stacking.display_align {
            DisplayAlign::Center => (inner - content[1]) / 2,
            DisplayAlign::After => inner - content[1],
            _ => 0,
        };

        let length = |given: &LengthConditional| given.length.resolve(base).to_mpt();
        let (border, padding) = (&style.border.sides, &style.border.padding);
        let above = length(&border.before.width) + length(&padding.before);
        let below = length(&border.after.width) + length(&padding.after);
        Self {
            image,
            width,
            height: above + inner + below,
            below,
            inner,
            content: [x, y, content[0], content[1]],
            clip: matches!(
                style.dimensions.overflow,
                Overflow::Hidden | Overflow::Scroll | Overflow::ErrorIfOverflow
            ),
        }
    }

    /// How much larger the image is than the viewport, in the direction where that is
    /// most
    pub fn overflow(&self) -> Mpt {
        let [_, _, width, height] = self.content;
        (width - self.width).max(height - self.inner)
    }

    /// Adds the image to a page. `x` is where the viewport begins, and `bottom` is the
    /// lower edge of the border rectangle.
    pub(super) fn paint(
        &self,
        nodes: &mut Vec<PageNode>,
        node: NodeId,
        x: Mpt,
        bottom: Mpt,
        points: impl Fn(Mpt) -> i32,
    ) {
        let Some(image) = self.image else {
            return;
        };
        let top = bottom - self.below - self.inner;
        let viewport = (self.clip && self.overflow() > 0).then(|| {
            let rect = [x, top, self.width, self.inner].map(&points);
            let kind = PageNodeKind::Viewport {
                transform: None,
                clip: true,
            };
            open(nodes, PageNode::new(Some(node), rect, kind))
        });
        let [left, down, width, height] = self.content;
        if width > 0 && height > 0 {
            let rect = [x + left, top + down, width, height].map(&points);
            open(
                nodes,
                PageNode::new(Some(node), rect, PageNodeKind::Image(image)),
            );
        }
        if let Some(viewport) = viewport {
            close(nodes, viewport);
        }
    }
}

/// A size with its minimum and maximum, where they are given
#[derive(Clone, Copy, Debug)]
struct Limits {
    min: Mpt,
    given: Option<Mpt>,
    max: Mpt,
}

impl Limits {
    fn new(range: &LengthRange, base: Option<Length>) -> Self {
        let length = |length: AutoLength| {
            let given = length.given()?;
            match base {
                Some(base) => Some(given.resolve(base)),
                None => given.as_length(),
            }
            .map(|length| length.to_mpt().max(0))
        };
        Self {
            min: length(range.minimum).unwrap_or(0),
            given: length(range.optimum),
            max: length(range.maximum).unwrap_or(Mpt::MAX),
        }
    }

    /// The size of the viewport for content of this size. The minimum wins (7.15.3).
    fn size(&self, content: Mpt) -> Mpt {
        self.given.unwrap_or(content).min(self.max).max(self.min)
    }
}

/// How much `content-width` or `content-height` scales the image; `None` for `auto`
fn factor(size: ContentSize, own: Mpt, viewport: &Limits) -> Option<f64> {
    if own == 0 {
        return None;
    }
    // Without a viewport of its own size there is nothing to fit into, except for a
    // limit that the image goes beyond.
    let limited = || {
        let size = viewport.size(own);
        (viewport.given.is_some() || size != own).then_some(size as f64 / own as f64)
    };
    match size {
        ContentSize::Auto => None,
        ContentSize::Length(length) => {
            let size = length.resolve(Length::from_mpt(own)).to_mpt().max(0);
            Some(size as f64 / own as f64)
        }
        ContentSize::ScaleToFit => limited(),
        ContentSize::ScaleDownToFit => limited().map(|factor| factor.min(1.0)),
        ContentSize::ScaleUpToFit => limited().map(|factor| factor.max(1.0)),
    }
}

/// The size that the root element of an SVG image gives itself, from its `width` and
/// `height` or else its `viewBox`
pub(super) fn svg_size(xml: &str) -> Option<(Length, Length)> {
    let tag = root_tag(xml)?;
    let size = |name| attribute(tag, name).and_then(svg_length);
    let shape = attribute(tag, "viewBox").and_then(|value| {
        let numbers = value.split(|c: char| c == ',' || c.is_ascii_whitespace());
        let numbers = numbers.filter(|number| !number.is_empty());
        let numbers: Result<Vec<f64>, _> = numbers.map(str::parse).collect();
        match numbers.ok()?[..] {
            [_, _, width, height] if width > 0.0 && height > 0.0 => Some((width, height)),
            _ => None,
        }
    });
    let points = |pixels: f64| Length::from_pt(pixels * PIXEL);
    match (size("width"), size("height"), shape) {
        (Some(width), Some(height), _) => Some((width, height)),
        (Some(width), None, Some((x, y))) => Some((width, Length::from_pt(width.to_pt() * y / x))),
        (None, Some(height), Some((x, y))) => {
            Some((Length::from_pt(height.to_pt() * x / y), height))
        }
        (None, None, Some((x, y))) => Some((points(x), points(y))),
        _ => None,
    }
}

/// A pixel in points, as in the properties of the document
const PIXEL: f64 = 0.75;

/// The start tag of the root element if that is `svg`, without its brackets
fn root_tag(xml: &str) -> Option<&str> {
    let mut rest = xml;
    loop {
        rest = &rest[rest.find('<')? + 1..];
        let skipped = if rest.starts_with("!--") {
            "-->"
        } else if rest.starts_with(['?', '!']) {
            ">"
        } else {
            break;
        };
        rest = &rest[rest.find(skipped)? + skipped.len()..];
    }
    let mut quote = None;
    let end = rest.find(|c| {
        match quote {
            Some(open) if open == c => quote = None,
            None if matches!(c, '"' | '\'') => quote = Some(c),
            _ => {}
        }
        c == '>' && quote.is_none()
    })?;
    let tag = &rest[..end];
    let name = tag
        .split(|c: char| c.is_ascii_whitespace() || c == '/')
        .next()?;
    (name.rsplit(':').next() == Some("svg")).then_some(tag)
}

/// The value of an attribute without a prefix in a start tag
fn attribute<'x>(tag: &'x str, name: &str) -> Option<&'x str> {
    let mut rest = tag;
    while let Some((before, after)) = rest.split_once('=') {
        let after = after.trim_start();
        let quote = after.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, next) = after[1..].split_once(quote)?;
        if before.split_ascii_whitespace().next_back() == Some(name) {
            return Some(value);
        }
        rest = next;
    }
    None
}

/// A length of SVG; percentages have nothing to refer to here.
fn svg_length(value: &str) -> Option<Length> {
    let value = value.trim();
    let unit = value.trim_start_matches(|c: char| c.is_ascii_digit() || "+-.".contains(c));
    let number: f64 = value[..value.len() - unit.len()].parse().ok()?;
    let points = match unit {
        "" | "px" => PIXEL,
        "pt" => 1.0,
        "pc" => 12.0,
        "in" => 72.0,
        "cm" => 72.0 / 2.54,
        "mm" => 72.0 / 25.4,
        _ => return None,
    };
    (number > 0.0).then(|| Length::from_pt(number * points))
}

#[cfg(test)]
mod tests;
