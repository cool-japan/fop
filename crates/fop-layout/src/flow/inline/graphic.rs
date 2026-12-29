//! `fo:external-graphic` and `fo:instream-foreign-object`: their sizes, and what of the
//! image can be seen (6.6.5, 6.6.6)
//!
//! The viewport is the content rectangle of the object. The image is scaled to its
//! content size and stands in the viewport as `text-align` and `display-align` say.

use crate::area::page::{close, open, PageNode, PageNodeKind};
use crate::flow::block::viewport::{clip, clips};
use crate::flow::Mpt;
use fop_core::style::{
    AutoLength, ContentSize, DisplayAlign, LengthConditional, LengthRange, Scaling, TextAlign,
    WritingMode,
};
use fop_core::{ComputedStyle, NodeId};
use fop_resources::ImageId;
use fop_types::Length;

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
    /// Nothing is painted outside of this part of the viewport (7.21.1, 7.21.2).
    pub window: Option<[Mpt; 4]>,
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
            window: clips(style).then(|| clip(style, [0, 0, width, inner])),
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
        let [left, down, width, height] = self.content;
        // An image that is inside of the window as a whole needs none.
        let window = self.window.filter(|[from, above, across, high]| {
            left < *from
                || down < *above
                || left + width > from + across
                || down + height > above + high
        });
        let viewport = window.map(|[from, above, across, high]| {
            let rect = [x + from, top + above, across, high].map(&points);
            let kind = PageNodeKind::Viewport {
                transform: None,
                clip: true,
            };
            open(nodes, PageNode::new(Some(node), rect, kind))
        });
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

#[cfg(test)]
mod tests;
