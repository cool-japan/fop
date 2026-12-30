//! What shapes are painted with: gradients, repeated cells, masks and modes of mixing

use crate::graphics::{Color, Matrix};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};
use tiny_skia::BlendMode;

/// Something other than one colour that a shape is filled with (ISO 32000-1, 8.7)
#[derive(Debug, Clone)]
pub enum Shader {
    /// An axial or radial shading
    Gradient(Arc<Gradient>),
    /// A cell that is repeated in both directions
    Tiles {
        /// The cell
        tile: Arc<Tile>,
        /// Maps the cell, with its upper left corner at the origin and Y pointing down, to
        /// screen space
        matrix: Matrix,
    },
}

/// A gradient that goes on with its last colours beyond both ends
#[derive(Debug, Clone)]
pub struct Gradient {
    /// `x`, `y` and radius of the beginning
    pub from: [f32; 3],
    /// `x`, `y` and radius of the end
    pub to: [f32; 3],
    /// Whether it goes from circle to circle, not along a line
    pub is_radial: bool,
    /// Places from 0 to 1, ascending, and their colours
    pub stops: Vec<(f32, Color)>,
    /// Maps the coordinates of the gradient to screen space
    pub matrix: Matrix,
}

/// The cell of a tiling pattern. The rasterizer fills it in.
#[derive(Debug, Default)]
pub struct Tile {
    pub(crate) pixels: OnceLock<TilePixels>,
}

#[derive(Debug)]
pub(crate) struct TilePixels {
    pub pixmap: tiny_skia::Pixmap,
    /// Width and height of the cell in its own coordinates
    pub size: (f32, f32),
    pub _memory: Reservation,
}

/// How something is mixed with what is below it, apart from its opacity
#[derive(Debug, Clone, Default)]
pub struct Effects {
    /// The mode of mixing (`/BM`)
    pub blend: BlendMode,
    /// The soft mask (`/SMask`)
    pub mask: Option<Arc<SoftMask>>,
}

impl Effects {
    /// Whether there are none
    pub fn is_empty(&self) -> bool {
        self.blend == BlendMode::SourceOver && self.mask.is_none()
    }
}

/// A soft mask (ISO 32000-1, 11.6.5.3). The rasterizer fills it in.
#[derive(Debug, Default)]
pub struct SoftMask {
    pub(crate) values: OnceLock<MaskValues>,
}

#[derive(Debug)]
pub(crate) struct MaskValues {
    /// Place of the first value among the pixels of the page
    pub origin: (i32, i32),
    pub width: u32,
    pub height: u32,
    /// Opacities, row by row
    pub values: Vec<u8>,
    /// The opacity beyond the edges
    pub outside: u8,
    pub _memory: Reservation,
}

impl MaskValues {
    /// Multiplies a mask whose first value has the place `origin` with this one.
    pub(crate) fn multiply(&self, mask: &mut tiny_skia::Mask, origin: (i32, i32)) {
        let width = mask.width() as usize;
        let (dx, dy) = (origin.0 - self.origin.0, origin.1 - self.origin.1);
        for (y, row) in mask.data_mut().chunks_exact_mut(width.max(1)).enumerate() {
            let line = usize::try_from(y as i64 + i64::from(dy))
                .ok()
                .filter(|line| *line < self.height as usize)
                .and_then(|line| {
                    let start = line * self.width as usize;
                    self.values.get(start..start + self.width as usize)
                });
            for (x, value) in row.iter_mut().enumerate() {
                let factor = line
                    .and_then(|line| line.get(usize::try_from(x as i64 + i64::from(dx)).ok()?))
                    .copied()
                    .unwrap_or(self.outside);
                *value = scale(*value, factor);
            }
        }
    }
}

/// `value * factor / 255`, rounded
pub(crate) fn scale(value: u8, factor: u8) -> u8 {
    ((u32::from(value) * u32::from(factor) + 127) / 255) as u8
}

/// What a group of objects becomes when it is complete
#[derive(Debug, Clone)]
pub enum MaskKind {
    /// The opacity of the group is the mask (`/S /Alpha`)
    Alpha,
    /// The brightness of the group over this colour is the mask (`/S /Luminosity`)
    Luminosity(Color),
}

/// Pixels of layers, masks and cells that are in memory at the same time
#[derive(Debug, Clone)]
pub(crate) struct Memory {
    left: Arc<AtomicU64>,
}

impl Memory {
    pub(crate) fn new(pixels: u64) -> Self {
        Self {
            left: Arc::new(AtomicU64::new(pixels)),
        }
    }

    /// `None` if there is not enough
    pub(crate) fn reserve(&self, pixels: u64) -> Option<Reservation> {
        let (set, fetch) = (Ordering::Relaxed, Ordering::Relaxed);
        self.left
            .fetch_update(set, fetch, |left| left.checked_sub(pixels))
            .ok()?;
        Some(Reservation {
            memory: self.clone(),
            pixels,
        })
    }
}

/// Gives its pixels back when it is dropped
#[derive(Debug)]
pub(crate) struct Reservation {
    memory: Memory,
    pixels: u64,
}

impl Drop for Reservation {
    fn drop(&mut self) {
        self.memory.left.fetch_add(self.pixels, Ordering::Relaxed);
    }
}
