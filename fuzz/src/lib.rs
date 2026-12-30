//! Shared parts of the fuzz targets

use fop_pdf_renderer::{Limits, PdfRenderer, RenderOptions};

/// Read, render and extract the text of a PDF.
///
/// The limits are much smaller than the defaults, so that an input which the
/// limits stop correctly does not count as a timeout.
pub fn read_pdf(data: &[u8]) {
    let options = RenderOptions {
        strict: false,
        limits: Limits {
            max_object_values: 100_000,
            max_decoded_stream_bytes: 1 << 20,
            max_page_pixels: 250_000,
            max_image_pixels: 250_000,
            max_operators: 20_000,
            max_painted_pixels: 50_000_000,
            ..Limits::default()
        },
    };
    let Ok(renderer) = PdfRenderer::from_bytes_with_options(data, options) else {
        return;
    };
    for page in 0..renderer.page_count().min(4) {
        let _ = renderer.render_page(page, 72.0);
        let _ = renderer.extract_text(page);
    }
    let _ = renderer.extract_xmp_metadata();
}

/// Build a PDF file from numbered objects, starting with 1, the catalog
pub fn build_pdf(objects: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend_from_slice(format!("{} 0 obj\n", index + 1).as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    }
    let start = out.len();
    let size = objects.len() + 1;
    out.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
    for offset in offsets {
        out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").as_bytes(),
    );
    out
}

/// Body of a stream object
pub fn stream(dict: &str, data: &[u8]) -> Vec<u8> {
    let mut out = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
    out.extend_from_slice(data);
    out.extend_from_slice(b"\nendstream");
    out
}
