#![no_main]
//! The full pipeline: FO document, layout, PDF output, and the PDF reader on
//! that output, which is tagged for some documents

use fop_core::FoTreeBuilder;
use fop_render::{PdfRenderer, PdfValidator};
use libfuzzer_sys::fuzz_target;
use std::io::Cursor;

fuzz_target!(|data: &[u8]| {
    let Ok(tree) = FoTreeBuilder::new().parse(Cursor::new(data)) else {
        return;
    };
    let renderer = PdfRenderer::new();
    let mut settings = renderer.document(&tree);
    settings.accessible = data.len() % 2 == 1;
    let is_tagged = settings.accessible;
    if let Ok(pdf) = renderer.convert_with(settings, &tree) {
        if is_tagged {
            // The elements, the marked content and the parent tree belong together.
            let result = PdfValidator::new().validate_pdf(&pdf);
            assert!(!result.has_errors(), "{:?}", result.issues());
        }
        fop_fuzz::read_pdf(&pdf);
    }
});
