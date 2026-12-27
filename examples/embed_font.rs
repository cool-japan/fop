//! Places text in an embedded TrueType or OpenType font on a page.
//!
//! `cargo run --example embed_font FONT [TEXT] [OUTPUT]`
//!
//! This uses the PDF writer directly, without XSL-FO; the `fop` command cannot
//! embed fonts yet. Known defect: every character gets the width of the
//! "missing glyph" box, in units of the font. So only full-width characters of a
//! font with 1000 units per em, such as most Japanese OpenType fonts, are spaced
//! right.

use fop_render::pdf::document::PdfPage;
use fop_render::PdfDocument;
use fop_types::Length;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let Some(font) = arguments.next() else {
        return Err("usage: embed_font FONT [TEXT] [OUTPUT]".into());
    };
    let text = match arguments.next() {
        Some(text) => text.into_string().map_err(|_| "TEXT is not Unicode")?,
        None => "日本語".to_string(),
    };
    let output = arguments.next().map_or_else(
        || std::env::temp_dir().join("fop_embed_font.pdf"),
        PathBuf::from,
    );

    let mut pdf = PdfDocument::new();
    let font = pdf.embed_font(std::fs::read(font)?)?;

    // Records the characters, so that only their glyphs are embedded
    let mut page = PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0));
    page.add_text_with_font_tracked(
        &text,
        Length::from_mm(20.0),
        Length::from_mm(260.0),
        Length::from_pt(24.0),
        font,
        &mut pdf.font_manager,
    );
    pdf.add_page(page);

    let bytes = pdf.to_bytes()?;
    std::fs::write(&output, &bytes)?;
    println!("{} bytes written to {}", bytes.len(), output.display());
    Ok(())
}
