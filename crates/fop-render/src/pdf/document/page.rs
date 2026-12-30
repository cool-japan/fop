//! PDF page operations
//!
//! Implements rendering operations on individual PDF pages.

use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::Range;

use fop_types::Length;

use crate::pdf::font::FontManager;
use crate::pdf::win_ansi;
use crate::pdf::writer::CachedFont;

use super::types::{LinkAnnotation, LinkDestination, PdfPage};

/// Build PDF character spacing (Tc) and word spacing (Tw) operator strings.
///
/// Returns a string with the appropriate operators for inclusion in a BT...ET block.
/// Non-zero spacing values produce "Tc" or "Tw" lines; zero values are omitted.
pub(super) fn build_spacing_ops(
    letter_spacing: Option<Length>,
    word_spacing: Option<Length>,
) -> String {
    let mut ops = String::new();
    if let Some(ls) = letter_spacing {
        let pt = ls.to_pt();
        if pt.abs() > 0.0001 {
            ops.push_str(&format!(
                "{:.4} Tc
",
                pt
            ));
        }
    }
    if let Some(ws) = word_spacing {
        let pt = ws.to_pt();
        if pt.abs() > 0.0001 {
            ops.push_str(&format!(
                "{:.4} Tw
",
                pt
            ));
        }
    }
    ops
}

/// How text in an embedded font starts while the page holds it as UTF-16.
///
/// The PDF needs glyph IDs, and a page does not know the fonts: they belong to
/// the document, which replaces the text when it writes the page.
const UTF16_TEXT: &[u8] = b"BT\n% UTF-16\n/F";

/// A piece of text that starts with [`UTF16_TEXT`].
struct Utf16Text {
    font_index: usize,
    text: String,
    /// Where the comment line is in the content
    comment: Range<usize>,
    /// Where the hex string is in the content, with its angle brackets
    hex: Range<usize>,
}

impl Utf16Text {
    /// The first one at or after `from`.
    fn find(content: &[u8], from: usize) -> Option<Self> {
        let rest = content.get(from..)?;
        let start = from
            + rest
                .windows(UTF16_TEXT.len())
                .position(|bytes| bytes == UTF16_TEXT)?;
        let until = |from: usize, end: u8| {
            let rest = content.get(from..)?;
            Some(from + rest.iter().position(|byte| *byte == end)?)
        };
        let number = start + UTF16_TEXT.len();
        let number_end = until(number, b' ')?;
        let hex = until(number_end, b'<')?;
        let hex_end = until(hex, b'>')?;

        let number = std::str::from_utf8(&content[number..number_end]).ok()?;
        let units = content[hex + 1..hex_end].chunks_exact(4).map(|digits| {
            let digits = std::str::from_utf8(digits).unwrap_or_default();
            u16::from_str_radix(digits, 16).unwrap_or_default()
        });
        Some(Self {
            font_index: number.parse::<usize>().ok()?.checked_sub(2)?,
            text: char::decode_utf16(units)
                .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
                .collect(),
            comment: start + 3..start + UTF16_TEXT.len() - 2,
            hex: hex..hex_end + 1,
        })
    }
}

impl PdfPage {
    /// Create a new PDF page
    pub fn new(width: Length, height: Length) -> Self {
        Self {
            width,
            height,
            content: Vec::new(),
            link_annotations: Vec::new(),
        }
    }

    /// Add a link annotation to the page
    ///
    /// # Arguments
    /// * `x` - X position (PDF coordinates: bottom-left origin)
    /// * `y` - Y position (PDF coordinates: bottom-left origin)
    /// * `width` - Width of the clickable area
    /// * `height` - Height of the clickable area
    /// * `destination` - Link destination (external URL or internal ID)
    pub fn add_link_annotation(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        destination: LinkDestination,
    ) {
        let rect = [
            x.to_pt(),
            y.to_pt(),
            (x + width).to_pt(),
            (y + height).to_pt(),
        ];
        self.link_annotations
            .push(LinkAnnotation { rect, destination });
    }

    /// Encode text for PDF output using original glyph IDs as 2-byte CIDs.
    ///
    /// This is the CID of the module-level invariant in `fop_render::pdf::font`;
    /// `glyphs` has to cover the text. The returned string is a PDF hex string
    /// `<XXXX...>`, with no BOM.
    fn encode_glyph_ids(text: &str, glyphs: &HashMap<char, u16>) -> String {
        let mut result = String::from("<");
        for c in text.chars() {
            result.push_str(&format!("{:04X}", glyphs.get(&c).copied().unwrap_or(0)));
        }
        result.push('>');
        result
    }

    /// Text in an embedded font as UTF-16, for [`Self::content_with_glyph_ids`].
    fn utf16_text_ops(
        text: &str,
        x: Length,
        y: Length,
        font_size: Length,
        font_index: usize,
        spacing_ops: &str,
    ) -> Vec<u8> {
        let mut ops = UTF16_TEXT.to_vec();
        // Custom fonts are F2, F3, F4, etc. (F1 is reserved for Helvetica)
        let start = format!(
            "{} {} Tf\n{}{} {} Td\n<",
            font_index + 2,
            font_size.to_pt(),
            spacing_ops,
            x.to_pt(),
            y.to_pt(),
        );
        ops.extend_from_slice(start.as_bytes());
        for unit in text.encode_utf16() {
            ops.extend_from_slice(format!("{unit:04X}").as_bytes());
        }
        ops.extend_from_slice(b"> Tj\nET\n");
        ops
    }

    /// Record the characters of [`Self::add_text_with_font`] for the subsets of the fonts.
    pub(super) fn record_utf16_text(&self, fonts: &mut FontManager) {
        if fonts.font_count() == 0 {
            return;
        }
        let mut from = 0;
        while let Some(found) = Utf16Text::find(&self.content, from) {
            fonts.record_text(found.font_index, &found.text);
            from = found.hex.end;
        }
    }

    /// The content of the page with the text of [`Self::add_text_with_font`] as glyph IDs.
    pub(super) fn content_with_glyph_ids(&self, fonts: &FontManager) -> Cow<'_, [u8]> {
        let mut content = Cow::Borrowed(self.content.as_slice());
        if fonts.font_count() == 0 {
            return content;
        }
        let (mut from, mut copied) = (0, 0);
        while let Some(found) = Utf16Text::find(&self.content, from) {
            from = found.hex.end;
            let Some(font) = fonts.get_font(found.font_index) else {
                continue;
            };
            if copied == 0 {
                content = Cow::Owned(Vec::with_capacity(self.content.len()));
            }
            let out = content.to_mut();
            out.extend_from_slice(&self.content[copied..found.comment.start]);
            out.extend_from_slice(&self.content[found.comment.end..found.hex.start]);
            out.extend_from_slice(font.encode_text_with_glyph_ids(&found.text).as_bytes());
            copied = found.hex.end;
        }
        if copied > 0 {
            content.to_mut().extend_from_slice(&self.content[copied..]);
        }
        content
    }

    /// Add text to the page using the default Helvetica font (F1)
    pub fn add_text(&mut self, text: &str, x: Length, y: Length, font_size: Length) {
        self.add_text_with_spacing(text, x, y, font_size, None, None);
    }

    /// Add text to the page using the default Helvetica font (F1) with optional letter/word spacing
    ///
    /// The text is written in WinAnsiEncoding; see [`win_ansi::encode`] for the
    /// treatment of characters outside it.
    ///
    /// # Arguments
    /// * `letter_spacing` - Optional character spacing in points (Tc operator)
    /// * `word_spacing` - Optional word spacing in points (Tw operator)
    pub fn add_text_with_spacing(
        &mut self,
        text: &str,
        x: Length,
        y: Length,
        font_size: Length,
        letter_spacing: Option<Length>,
        word_spacing: Option<Length>,
    ) {
        // Build optional Tc/Tw spacing operators
        let spacing_ops = build_spacing_ops(letter_spacing, word_spacing);
        let ops = format!(
            "BT\n/F1 {} Tf\n{}{} {} Td\n({}) Tj\nET\n",
            font_size.to_pt(),
            spacing_ops,
            x.to_pt(),
            y.to_pt(),
            win_ansi::encode_literal(text)
        );
        self.content.extend_from_slice(ops.as_bytes());
    }

    /// Add text to the page using a custom embedded font
    ///
    /// # Arguments
    /// * `text` - The text to display
    /// * `x` - X position
    /// * `y` - Y position
    /// * `font_size` - Font size
    /// * `font_index` - Index of the embedded font (from `embed_font`)
    ///
    /// [`PdfDocument::add_page`](super::types::PdfDocument::add_page) records the
    /// characters for the subset of the font. Until the document is written,
    /// `content` holds the text as UTF-16.
    pub fn add_text_with_font(
        &mut self,
        text: &str,
        x: Length,
        y: Length,
        font_size: Length,
        font_index: usize,
    ) {
        self.add_text_with_font_and_spacing(text, x, y, font_size, font_index, None, None);
    }

    /// Add text to the page using a custom embedded font with optional letter/word spacing
    ///
    /// # Arguments
    /// * `text` - The text to display
    /// * `x` - X position
    /// * `y` - Y position
    /// * `font_size` - Font size
    /// * `font_index` - Index of the embedded font (from `embed_font`)
    /// * `letter_spacing` - Optional character spacing in points (Tc operator)
    /// * `word_spacing` - Optional word spacing in points (Tw operator)
    #[allow(clippy::too_many_arguments)]
    pub fn add_text_with_font_and_spacing(
        &mut self,
        text: &str,
        x: Length,
        y: Length,
        font_size: Length,
        font_index: usize,
        letter_spacing: Option<Length>,
        word_spacing: Option<Length>,
    ) {
        let spacing_ops = build_spacing_ops(letter_spacing, word_spacing);
        self.content.extend(Self::utf16_text_ops(
            text,
            x,
            y,
            font_size,
            font_index,
            &spacing_ops,
        ));
    }

    /// Add text in a font of the document's font cache.
    ///
    /// `font.glyphs` must cover the text: its characters are written as glyph IDs
    /// of the original font, which is how the embedded font is addressed.
    pub(crate) fn add_text_with_cached_font(
        &mut self,
        text: &str,
        x: Length,
        y: Length,
        font_size: Length,
        font: &CachedFont,
        [letter_spacing, word_spacing]: [Option<Length>; 2],
    ) {
        let ops = format!(
            "BT\n/F{} {} Tf\n{}{} {} Td\n{} Tj\nET\n",
            font.index + 2,
            font_size.to_pt(),
            build_spacing_ops(letter_spacing, word_spacing),
            x.to_pt(),
            y.to_pt(),
            Self::encode_glyph_ids(text, &font.glyphs)
        );
        self.content.extend_from_slice(ops.as_bytes());
    }

    /// Add text to the page using a custom embedded font and track character usage.
    ///
    /// This is the primary method for Unicode text (including astral/non-BMP
    /// characters).  It both records character usage for subsetting and encodes
    /// the text using **original glyph IDs** as 2-byte CIDs — consistent with the
    /// module-level CID invariant in `fop_render::pdf::font`.
    ///
    /// The glyph IDs are obtained from the original (non-subsetted) embedded font
    /// by parsing its `font_data` via `ttf_parser`.  Astral characters such as
    /// U+1F600 (😀) or U+20000 (𠀀) map to their original u16 GIDs which always
    /// fit in the 2-byte CID space.
    ///
    /// # Arguments
    /// * `text` - The text to display (any Unicode, including non-BMP)
    /// * `x` - X position
    /// * `y` - Y position
    /// * `font_size` - Font size
    /// * `font_index` - Index of the embedded font (from `embed_font`)
    /// * `font_manager` - FontManager to record character usage and look up glyph IDs
    pub fn add_text_with_font_tracked(
        &mut self,
        text: &str,
        x: Length,
        y: Length,
        font_size: Length,
        font_index: usize,
        font_manager: &mut FontManager,
    ) {
        // Record character usage for subsetting.
        font_manager.record_text(font_index, text);

        let Some(font) = font_manager.get_font(font_index) else {
            return self.add_text_with_font(text, x, y, font_size, font_index);
        };
        // Encode text using original glyph IDs (CID = orig GID invariant).
        // This correctly handles all Unicode scalars including astral characters.
        let encoded_text = font.encode_text_with_glyph_ids(text);

        let font_name = format!("F{}", font_index + 2);
        let ops = format!(
            "BT\n/{} {} Tf\n{} {} Td\n{} Tj\nET\n",
            font_name,
            font_size.to_pt(),
            x.to_pt(),
            y.to_pt(),
            encoded_text
        );
        self.content.extend_from_slice(ops.as_bytes());
    }

    /// Add background color to an area
    pub fn add_background(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        color: fop_types::Color,
    ) {
        self.add_background_with_radius(x, y, width, height, color, None);
    }

    /// Add background color to an area with optional rounded corners
    pub fn add_background_with_radius(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        color: fop_types::Color,
        border_radius: Option<[Length; 4]>,
    ) {
        use crate::pdf::graphics::PdfGraphics;
        if color.is_transparent() {
            return;
        }
        // Text is shown in the current fill colour, so the background's colour
        // must not outlive its rectangle.
        let mut graphics = PdfGraphics::new();
        let _ = graphics.save_state();
        let _ = graphics.set_fill_color(color);
        let _ = graphics.fill_rectangle_with_radius(x, y, width, height, border_radius);
        let _ = graphics.restore_state();
        self.content
            .extend_from_slice(graphics.content().as_bytes());
    }

    /// Add background color with opacity to an area with optional rounded corners
    ///
    /// # Arguments
    /// * `x, y` - Bottom-left corner of the area (PDF coordinates)
    /// * `width, height` - Dimensions of the area
    /// * `color` - Fill color
    /// * `border_radius` - Optional corner radii
    /// * `gs_index` - Index of the ExtGState resource for opacity
    #[allow(clippy::too_many_arguments)]
    pub fn add_background_with_opacity(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        color: fop_types::Color,
        border_radius: Option<[Length; 4]>,
        gs_index: usize,
    ) {
        use crate::pdf::graphics::PdfGraphics;
        if color.is_transparent() {
            return;
        }
        let mut graphics = PdfGraphics::new();
        let _ = graphics.save_state();
        let _ = graphics.set_opacity(&format!("GS{}", gs_index));
        let _ = graphics.set_fill_color(color);
        let _ = graphics.fill_rectangle_with_radius(x, y, width, height, border_radius);
        let _ = graphics.restore_state();
        self.content
            .extend_from_slice(graphics.content().as_bytes());
    }

    /// Add gradient background to an area
    ///
    /// # Arguments
    /// * `x, y` - Bottom-left corner of the area (PDF coordinates)
    /// * `width, height` - Dimensions of the area
    /// * `gradient_index` - Index of the gradient in the document's gradient list
    pub fn add_gradient_background(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        gradient_index: usize,
    ) {
        self.add_gradient_background_with_radius(x, y, width, height, gradient_index, None);
    }

    /// Add gradient background to an area with optional rounded corners
    ///
    /// # Arguments
    /// * `x, y` - Bottom-left corner of the area (PDF coordinates)
    /// * `width, height` - Dimensions of the area
    /// * `gradient_index` - Index of the gradient in the document's gradient list
    /// * `border_radius` - Optional corner radii [top-left, top-right, bottom-right, bottom-left]
    pub fn add_gradient_background_with_radius(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        gradient_index: usize,
        border_radius: Option<[Length; 4]>,
    ) {
        use crate::pdf::graphics::PdfGraphics;
        let mut graphics = PdfGraphics::new();
        let _ =
            graphics.fill_gradient_with_radius(x, y, width, height, gradient_index, border_radius);
        self.content
            .extend_from_slice(graphics.content().as_bytes());
    }

    /// Add borders to an area
    #[allow(clippy::too_many_arguments)]
    pub fn add_borders(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        border_widths: [Length; 4],
        border_colors: [fop_types::Color; 4],
        border_styles: [fop_layout::area::BorderStyle; 4],
    ) {
        self.add_borders_with_radius(
            x,
            y,
            width,
            height,
            border_widths,
            border_colors,
            border_styles,
            None,
        );
    }

    /// Add borders to an area with optional rounded corners
    #[allow(clippy::too_many_arguments)]
    pub fn add_borders_with_radius(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        border_widths: [Length; 4],
        border_colors: [fop_types::Color; 4],
        border_styles: [fop_layout::area::BorderStyle; 4],
        border_radius: Option<[Length; 4]>,
    ) {
        use crate::pdf::graphics::PdfGraphics;
        let mut graphics = PdfGraphics::new();
        let _ = graphics.draw_borders_with_radius(
            x,
            y,
            width,
            height,
            border_widths,
            border_colors,
            border_styles,
            border_radius,
        );
        self.content
            .extend_from_slice(graphics.content().as_bytes());
    }

    /// Add borders with opacity to an area with optional rounded corners
    #[allow(clippy::too_many_arguments)]
    pub fn add_borders_with_opacity(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        border_widths: [Length; 4],
        border_colors: [fop_types::Color; 4],
        border_styles: [fop_layout::area::BorderStyle; 4],
        border_radius: Option<[Length; 4]>,
        gs_index: usize,
    ) {
        use crate::pdf::graphics::PdfGraphics;
        let mut graphics = PdfGraphics::new();
        let _ = graphics.set_stroke_opacity(&format!("GS{}", gs_index));
        let _ = graphics.draw_borders_with_radius(
            x,
            y,
            width,
            height,
            border_widths,
            border_colors,
            border_styles,
            border_radius,
        );
        self.content
            .extend_from_slice(graphics.content().as_bytes());
    }

    /// Save the graphics state and apply the opacity of ExtGState `gs_index` to
    /// everything painted until [`Self::end_opacity`].
    pub fn begin_opacity(&mut self, gs_index: usize) {
        self.content
            .extend_from_slice(format!("q\n/GS{} gs\n", gs_index).as_bytes());
    }

    /// Restore the graphics state saved by [`Self::begin_opacity`].
    pub fn end_opacity(&mut self) {
        self.content.extend_from_slice(b"Q\n");
    }

    /// Add an image to the page
    ///
    /// # Arguments
    /// * `image_index` - The index of the image XObject in the document's image_xobjects list
    /// * `x` - X position in PDF coordinates (bottom-left origin)
    /// * `y` - Y position in PDF coordinates (bottom-left origin)
    /// * `width` - Display width
    /// * `height` - Display height
    pub fn add_image(
        &mut self,
        image_index: usize,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
    ) {
        use std::fmt::Write;
        let mut ops = String::new();

        // Save graphics state
        let _ = writeln!(&mut ops, "q");

        // Set up transformation matrix: translate, then scale
        // PDF images are 1x1 unit square by default, so we scale to width/height
        let _ = writeln!(
            &mut ops,
            "{:.3} 0 0 {:.3} {:.3} {:.3} cm",
            width.to_pt(),
            height.to_pt(),
            x.to_pt(),
            y.to_pt()
        );

        // Draw the image
        let _ = writeln!(&mut ops, "/Im{} Do", image_index);

        // Restore graphics state
        let _ = writeln!(&mut ops, "Q");

        self.content.extend_from_slice(ops.as_bytes());
    }

    /// Add a horizontal rule (line) to the page
    ///
    /// # Arguments
    /// * `x` - Left edge x-coordinate
    /// * `y` - Bottom edge y-coordinate (PDF coordinate system)
    /// * `width` - Rule width
    /// * `thickness` - Line thickness
    /// * `color` - Line color
    /// * `style` - Line style (solid, dashed, dotted)
    pub fn add_rule(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        thickness: Length,
        color: fop_types::Color,
        style: &str,
    ) {
        use std::fmt::Write;
        let mut ops = String::new();

        // Set stroke color
        let _ = writeln!(
            &mut ops,
            "{:.3} {:.3} {:.3} RG",
            color.r_f32(),
            color.g_f32(),
            color.b_f32()
        );

        // Set line width
        let _ = writeln!(&mut ops, "{:.3} w", thickness.to_pt());

        // Set dash pattern based on style
        match style {
            "dashed" => {
                let _ = writeln!(&mut ops, "[6 3] 0 d");
            }
            "dotted" => {
                let _ = writeln!(&mut ops, "[1 2] 0 d");
            }
            _ => {
                // solid or unknown - use solid line
                let _ = writeln!(&mut ops, "[] 0 d");
            }
        }

        // Draw the line (move to start, line to end, stroke)
        let _ = writeln!(
            &mut ops,
            "{:.3} {:.3} m {:.3} {:.3} l S",
            x.to_pt(),
            y.to_pt(),
            (x + width).to_pt(),
            y.to_pt()
        );

        self.content.extend_from_slice(ops.as_bytes());
    }

    /// Save graphics state and set clipping path
    ///
    /// This method saves the current graphics state and establishes a rectangular
    /// clipping path. Content drawn after this call will be clipped to the specified
    /// rectangle until restore_clip_state() is called.
    ///
    /// PDF operators used:
    /// - q: Save graphics state
    /// - re: Rectangle path
    /// - W: Set clipping path (intersect with current path)
    /// - n: End path without stroking or filling
    ///
    /// # Arguments
    /// * `x, y` - Bottom-left corner of clipping rectangle (PDF coordinates)
    /// * `width, height` - Dimensions of clipping rectangle
    ///
    /// # PDF Reference
    /// See PDF specification section 8.5 for clipping path details.
    pub fn save_clip_state(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
    ) -> fop_types::Result<()> {
        use std::fmt::Write;
        let mut ops = String::new();

        // Save graphics state
        writeln!(&mut ops, "q").map_err(|e| fop_types::FopError::Generic(e.to_string()))?;

        // Define rectangle path and set as clipping path
        writeln!(
            &mut ops,
            "{:.3} {:.3} {:.3} {:.3} re W n",
            x.to_pt(),
            y.to_pt(),
            width.to_pt(),
            height.to_pt()
        )
        .map_err(|e| fop_types::FopError::Generic(e.to_string()))?;

        self.content.extend_from_slice(ops.as_bytes());
        Ok(())
    }

    /// Restore graphics state after clipping
    ///
    /// This restores the graphics state that was saved by save_clip_state(),
    /// removing the clipping path.
    ///
    /// PDF operator used:
    /// - Q: Restore graphics state
    pub fn restore_clip_state(&mut self) -> fop_types::Result<()> {
        use std::fmt::Write;
        let mut ops = String::new();

        writeln!(&mut ops, "Q").map_err(|e| fop_types::FopError::Generic(e.to_string()))?;

        self.content.extend_from_slice(ops.as_bytes());
        Ok(())
    }
}
