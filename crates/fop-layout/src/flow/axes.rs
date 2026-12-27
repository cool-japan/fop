//! Logical coordinates, and how a reference area turns them into physical ones

use super::Mpt;
use fop_core::style::{Sides, WritingMode};

/// A point in the inline- and block-progression-direction
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LogicalPoint {
    /// From the start edge
    pub i: Mpt,
    /// From the before edge
    pub b: Mpt,
}

/// The size of an area
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LogicalSize {
    /// The inline-progression-dimension
    pub i: Mpt,
    /// The block-progression-dimension
    pub b: Mpt,
}

/// A rectangle in a reference area
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct LogicalRect {
    /// The corner at the start of the first line
    pub at: LogicalPoint,
    /// The size
    pub size: LogicalSize,
}

/// A rectangle with the origin at the top left, `y` downwards
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PhysicalRect {
    /// The left edge
    pub x: Mpt,
    /// The top edge
    pub y: Mpt,
    /// The width
    pub width: Mpt,
    /// The height
    pub height: Mpt,
}

/// The directions of a reference area
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Axes {
    /// `writing-mode`
    pub mode: WritingMode,
    /// `reference-orientation` in counterclockwise quarter turns, 0 to 3
    ///
    /// The viewport of the area turns its content; see [`Axes::physical`].
    pub turns: u8,
}

impl Axes {
    /// Where a rectangle is in a reference area of the given size.
    ///
    /// The result is relative to the area before it is turned.
    #[must_use]
    pub fn physical(self, rect: LogicalRect, area: LogicalSize) -> PhysicalRect {
        let LogicalRect { at, size } = rect;
        let [y, _, _, x] = Sides {
            before: at.b,
            after: area.b - at.b - size.b,
            start: at.i,
            end: area.i - at.i - size.i,
        }
        .physical(self.mode);
        let (width, height) = if self.mode.is_horizontal() {
            (size.i, size.b)
        } else {
            (size.b, size.i)
        };
        PhysicalRect {
            x,
            y,
            width,
            height,
        }
    }
}
