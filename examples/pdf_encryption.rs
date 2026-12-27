//! Writes an encrypted PDF that may be printed, but not copied or changed.
//!
//! `cargo run --example pdf_encryption [OUTPUT]`
//!
//! The algorithm is RC4 with 128 bits, which is no longer considered secure.
//! Encryption is incomplete for now: only page contents are encrypted, so
//! documents with bookmarks, links, images or XMP metadata are damaged. The
//! `fop` command refuses to encrypt them; a program must check this itself.

use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::pdf::security::generate_file_id;
use fop_render::{PdfPermissions, PdfRenderer, PdfSecurity};
use std::io::Cursor;
use std::path::PathBuf;

const DOCUMENT: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm"
                           margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="14pt">This page is encrypted.</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output = std::env::args_os().nth(1).map_or_else(
        || std::env::temp_dir().join("fop_encrypted.pdf"),
        PathBuf::from,
    );

    let fo_tree = FoTreeBuilder::new().parse(Cursor::new(DOCUMENT))?;
    let area_tree = LayoutEngine::new().layout(&fo_tree)?;
    let mut pdf = PdfRenderer::new().render(&area_tree)?;

    let permissions = PdfPermissions {
        allow_print: true,
        allow_print_high_quality: true,
        allow_accessibility: true,
        allow_copy: false,
        allow_modify: false,
        allow_annotations: false,
        allow_fill_forms: false,
        allow_assemble: false,
    };
    let security = PdfSecurity::new("owner-secret", "user-secret", permissions);
    // The key depends on the ID, so every document needs an ID of its own
    let file_id = generate_file_id(DOCUMENT);
    let dictionary = security.compute_encryption_dict(&file_id);
    pdf.set_encryption(dictionary, file_id)?;

    std::fs::write(&output, pdf.to_bytes()?)?;
    println!("Written to {}", output.display());
    println!("Password for opening: user-secret, for full access: owner-secret");
    Ok(())
}
