#![no_main]
//! The full pipeline: FO document, layout, PDF output, and the PDF reader on
//! that output

use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::PdfRenderer;
use libfuzzer_sys::fuzz_target;
use std::io::Cursor;

fuzz_target!(|data: &[u8]| {
    let Ok(tree) = FoTreeBuilder::new().parse(Cursor::new(data)) else {
        return;
    };
    let Ok(areas) = LayoutEngine::new().layout(&tree) else {
        return;
    };
    let Ok(document) = PdfRenderer::new().render_with_fo(&areas, &tree) else {
        return;
    };
    if let Ok(pdf) = document.to_bytes() {
        fop_fuzz::read_pdf(&pdf);
    }
});
