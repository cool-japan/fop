//! Writes a PDF whose text is in the font of a file.
//!
//! `cargo run --example embed_font FONT [TEXT] [OUTPUT]`
//!
//! The fonts belong to an `Engine`. Layout measures the text with them, and the PDF gets the
//! glyphs that are in use.

use fop_context::Context;
use fop_core::FoTreeBuilder;
use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
use fop_render::{Engine, PdfRenderer};
use std::path::PathBuf;

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;")
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut arguments = std::env::args_os().skip(1);
    let Some(font) = arguments.next().map(PathBuf::from) else {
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

    let context = Context::default();
    let fonts = FontSetBuilder::new().add_file(&font).build(&context)?;
    let Some(family) = fonts
        .faces()
        .find_map(|(_, face)| face.families.first().cloned())
    else {
        return Err(format!("{} is not a font", font.display()).into());
    };
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm" margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-family="'{family}'" font-size="24pt">{}</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#,
        escaped(&text)
    );

    let fo_tree = FoTreeBuilder::new().parse_str(&document)?;
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::ByName,
    };
    let conversion = Engine::new(fonts).conversion(context, policy);
    let bytes = PdfRenderer::for_conversion(&conversion).convert(&fo_tree)?;
    std::fs::write(&output, &bytes)?;
    println!("{} bytes written to {}", bytes.len(), output.display());
    Ok(())
}
