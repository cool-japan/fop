//! Resource limits and rendering options
//!
//! Every size, count and depth in a PDF comes from the file, so each one that
//! drives a loop, a recursion or an allocation is checked against [`Limits`].

/// Upper bounds applied while a PDF is parsed and rendered.
///
/// Exceeding a limit gives [`crate::PdfRenderError::LimitExceeded`] when the
/// document or page cannot be used at all, or a [`crate::Diagnostic`] when only
/// one image or font is affected.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// Nesting depth of arrays and dictionaries.
    pub max_nesting_depth: usize,
    /// Number of values (numbers, names, arrays, ...) in all objects together.
    pub max_object_values: usize,
    /// Decoded size of one stream, and of all content streams of one page.
    pub max_decoded_stream_bytes: usize,
    /// Pixels (width x height) of a rendered page.
    pub max_page_pixels: u64,
    /// Pixels (width x height) of one image XObject.
    pub max_image_pixels: u64,
    /// Operators and glyphs interpreted for one page.
    pub max_operators: u64,
    /// Depth of the `q`/`Q` graphics state stack.
    pub max_graphics_state_depth: usize,
    /// Pixels touched by all painting and clipping of one page. This bounds the
    /// time spent on pages that repaint large areas again and again. Pixels of pictures,
    /// patterns and gradients count several times, because they take longer.
    pub max_painted_pixels: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_nesting_depth: 100,
            max_object_values: 4_000_000,
            max_decoded_stream_bytes: 256 * 1024 * 1024,
            // ISO A0 at 300 dpi is about 140 million pixels.
            max_page_pixels: 160_000_000,
            max_image_pixels: 100_000_000,
            max_operators: 10_000_000,
            max_graphics_state_depth: 4096,
            max_painted_pixels: 50_000_000_000,
        }
    }
}

/// Options for [`crate::PdfRenderer::from_bytes_with_options`]
#[derive(Debug, Clone, Default)]
pub struct RenderOptions {
    /// Turn every [`crate::Diagnostic`] into
    /// [`crate::PdfRenderError::Incomplete`], so that `Ok` means that the whole
    /// page was interpreted.
    pub strict: bool,
    /// Resource limits
    pub limits: Limits,
}
