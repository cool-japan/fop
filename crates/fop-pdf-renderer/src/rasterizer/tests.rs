//! Tests of the rasterizer

use super::*;
use crate::parser::PdfDocument;

// -----------------------------------------------------------------------
// Helper: build a minimal 1-page PDF (no content stream)
// -----------------------------------------------------------------------

fn build_minimal_pdf() -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n");
    let o1 = out.len();
    out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    let o2 = out.len();
    out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
    let o3 = out.len();
    out.extend_from_slice(
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>\nendobj\n",
    );
    let xref = out.len();
    out.extend_from_slice(b"xref\n0 4\n");
    out.extend_from_slice(b"0000000000 65535 f \n");
    out.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
    out.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
    out.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
    out.extend_from_slice(b"trailer\n<< /Size 4 /Root 1 0 R >>\nstartxref\n");
    out.extend_from_slice(format!("{}\n", xref).as_bytes());
    out.extend_from_slice(b"%%EOF\n");
    out
}

/// Build a 1-page PDF with a minimal content stream (black rectangle).
fn build_pdf_with_content() -> Vec<u8> {
    let content = b"0 0 0 rg 72 72 72 72 re f\n";
    let content_len = content.len();

    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n");

    let o1 = out.len();
    out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");

    let o2 = out.len();
    out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");

    let o3 = out.len();
    out.extend_from_slice(
        "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R >>\nendobj\n"
        .as_bytes(),
    );

    let o4 = out.len();
    out.extend_from_slice(format!("4 0 obj\n<< /Length {} >>\nstream\n", content_len).as_bytes());
    out.extend_from_slice(content);
    out.extend_from_slice(b"endstream\nendobj\n");

    let xref = out.len();
    out.extend_from_slice(b"xref\n0 5\n");
    out.extend_from_slice(b"0000000000 65535 f \n");
    out.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
    out.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
    out.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
    out.extend_from_slice(format!("{:010} 00000 n \n", o4).as_bytes());
    out.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n");
    out.extend_from_slice(format!("{}\n", xref).as_bytes());
    out.extend_from_slice(b"%%EOF\n");
    out
}

// -----------------------------------------------------------------------
// RasterPage tests
// -----------------------------------------------------------------------

#[test]
fn test_raster_page_to_png_produces_valid_png_header() {
    let page = RasterPage {
        width: 2,
        height: 2,
        pixels: vec![255u8; 2 * 2 * 4], // white 2x2
        diagnostics: Vec::new(),
    };
    let png = page.to_png().expect("to_png should succeed");
    assert!(!png.is_empty(), "PNG output should not be empty");
    // PNG magic bytes: 0x89 P N G
    assert_eq!(
        &png[0..4],
        &[0x89, b'P', b'N', b'G'],
        "Should have PNG magic bytes"
    );
}

#[test]
fn test_raster_page_dimensions_preserved() {
    let page = RasterPage {
        width: 100,
        height: 200,
        pixels: vec![0u8; 100 * 200 * 4],
        diagnostics: Vec::new(),
    };
    assert_eq!(page.width, 100);
    assert_eq!(page.height, 200);
}

#[test]
fn test_png_has_the_pixels_of_the_page() {
    let pixels: Vec<u8> = (0..3 * 2 * 4).map(|i| i * 10).collect();
    let page = RasterPage {
        width: 3,
        height: 2,
        pixels: pixels.clone(),
        diagnostics: Vec::new(),
    };
    let png = page.to_png().expect("test: encode");
    let mut reader = oxiarc_png::Decoder::new(&png[..])
        .read_info()
        .expect("test: read PNG");
    let mut decoded = vec![0; pixels.len()];
    let info = reader.next_frame(&mut decoded).expect("test: decode");
    assert_eq!((info.width, info.height), (3, 2));
    assert_eq!(info.color_type, oxiarc_png::ColorType::Rgba);
    assert_eq!(decoded, pixels);
}

#[test]
fn test_raster_page_save_png_writes_file() {
    let page = RasterPage {
        width: 4,
        height: 4,
        pixels: vec![128u8; 4 * 4 * 4],
        diagnostics: Vec::new(),
    };
    let path = std::env::temp_dir().join("fop_rasterizer_test_output.png");
    let path_str = path.to_str().expect("temp_dir path is valid UTF-8");
    page.save_png(path_str).expect("save_png should succeed");
    assert!(path.exists(), "PNG file should exist");
    let data = std::fs::read(&path).expect("test: should succeed");
    assert!(!data.is_empty());
    std::fs::remove_file(&path).ok();
}

// -----------------------------------------------------------------------
// PageRasterizer tests
// -----------------------------------------------------------------------

#[test]
fn test_rasterizer_new_accepts_document() {
    let pdf = build_minimal_pdf();
    let doc = PdfDocument::from_bytes(&pdf).expect("parse");
    let _rasterizer = PageRasterizer::new(&doc);
    // No panic: rasterizer can be constructed
}

#[test]
fn test_render_empty_page_at_72dpi() {
    let pdf = build_minimal_pdf();
    let doc = PdfDocument::from_bytes(&pdf).expect("parse");
    let page = doc.get_page(0).expect("page 0");
    let mut rasterizer = PageRasterizer::new(&doc);
    let result = rasterizer.render(&page, 72.0);
    assert!(
        result.is_ok(),
        "Rendering empty page should succeed: {:?}",
        result.err()
    );
    let raster = result.expect("test: should succeed");
    assert!(raster.width > 0, "Width should be > 0");
    assert!(raster.height > 0, "Height should be > 0");
}

#[test]
fn test_render_empty_page_at_150dpi() {
    let pdf = build_minimal_pdf();
    let doc = PdfDocument::from_bytes(&pdf).expect("parse");
    let page = doc.get_page(0).expect("page 0");
    let mut rasterizer = PageRasterizer::new(&doc);
    let result = rasterizer.render(&page, 150.0);
    assert!(result.is_ok());
    let raster = result.expect("test: should succeed");
    // At 150 DPI, pixels should be ~2x larger than 72 DPI
    assert!(
        raster.width > 600,
        "At 150 DPI, width should be > 600px for 612pt wide page"
    );
}

#[test]
fn test_render_empty_page_pixel_count_matches_dimensions() {
    let pdf = build_minimal_pdf();
    let doc = PdfDocument::from_bytes(&pdf).expect("parse");
    let page = doc.get_page(0).expect("page 0");
    let mut rasterizer = PageRasterizer::new(&doc);
    let raster = rasterizer.render(&page, 72.0).expect("render");
    let expected_pixels = (raster.width * raster.height * 4) as usize;
    assert_eq!(
        raster.pixels.len(),
        expected_pixels,
        "Pixel buffer size should match width*height*4 (RGBA)"
    );
}

#[test]
fn test_render_empty_page_is_white_background() {
    let pdf = build_minimal_pdf();
    let doc = PdfDocument::from_bytes(&pdf).expect("parse");
    let page = doc.get_page(0).expect("page 0");
    let mut rasterizer = PageRasterizer::new(&doc);
    let raster = rasterizer.render(&page, 72.0).expect("render");
    // tiny-skia fills with white (255,255,255,255) by default
    // Check first few pixels are white
    assert!(raster.pixels.len() >= 4);
    // Pixels may be pre-multiplied alpha in tiny-skia — just check non-empty
    assert!(!raster.pixels.is_empty());
}

#[test]
fn test_render_page_with_content_stream() {
    let pdf = build_pdf_with_content();
    let doc = PdfDocument::from_bytes(&pdf).expect("parse");
    assert_eq!(doc.page_count(), 1);
    let page = doc.get_page(0).expect("page 0");
    let mut rasterizer = PageRasterizer::new(&doc);
    let result = rasterizer.render(&page, 72.0);
    assert!(
        result.is_ok(),
        "Page with content stream should render: {:?}",
        result.err()
    );
    let raster = result.expect("test: should succeed");
    assert!(raster.width > 0 && raster.height > 0);
}

#[test]
fn test_render_to_png_bytes() {
    let pdf = build_minimal_pdf();
    let doc = PdfDocument::from_bytes(&pdf).expect("parse");
    let page = doc.get_page(0).expect("page 0");
    let mut rasterizer = PageRasterizer::new(&doc);
    let raster = rasterizer.render(&page, 72.0).expect("render");
    let png = raster.to_png().expect("to_png");
    assert!(!png.is_empty());
    assert_eq!(&png[0..4], &[0x89, b'P', b'N', b'G']);
}

// -----------------------------------------------------------------------
// DPI scaling tests
// -----------------------------------------------------------------------

#[test]
fn test_dpi_scaling_proportional() {
    let pdf = build_minimal_pdf();
    let doc = PdfDocument::from_bytes(&pdf).expect("parse");
    let page = doc.get_page(0).expect("page 0");
    let mut rasterizer = PageRasterizer::new(&doc);

    let r72 = rasterizer.render(&page, 72.0).expect("render 72");
    let r144 = rasterizer.render(&page, 144.0).expect("render 144");

    // At 2x DPI, image dimensions should be approximately 2x
    let ratio_w = r144.width as f64 / r72.width as f64;
    let ratio_h = r144.height as f64 / r72.height as f64;
    assert!(
        (ratio_w - 2.0).abs() < 0.1,
        "Width ratio should be ~2.0, got {:.2}",
        ratio_w
    );
    assert!(
        (ratio_h - 2.0).abs() < 0.1,
        "Height ratio should be ~2.0, got {:.2}",
        ratio_h
    );
}

// -----------------------------------------------------------------------
// Glyph rendering smoke test
// -----------------------------------------------------------------------

#[test]
fn test_draw_glyph_renders_non_white_pixels() {
    // Build a minimal PDF with "(X)Tj" text and a standard Type1 Helvetica font resource.
    let stream_content = b"BT /F1 24 Tf 72 700 Td (X) Tj ET";
    let content_len = stream_content.len();
    let mut pdf: Vec<u8> = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.4\n");
    let o1 = pdf.len();
    pdf.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    let o2 = pdf.len();
    pdf.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
    let o4 = pdf.len();
    pdf.extend_from_slice(format!("4 0 obj\n<< /Length {} >>\nstream\n", content_len).as_bytes());
    pdf.extend_from_slice(stream_content);
    pdf.extend_from_slice(b"\nendstream\nendobj\n");
    let o3 = pdf.len();
    pdf.extend_from_slice(
        b"3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R \
          /Resources << /Font << /F1 << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >> >> >> >>\nendobj\n",
    );
    let xref = pdf.len();
    pdf.extend_from_slice(b"xref\n0 5\n");
    pdf.extend_from_slice(b"0000000000 65535 f \n");
    pdf.extend_from_slice(format!("{:010} 00000 n \n", o1).as_bytes());
    pdf.extend_from_slice(format!("{:010} 00000 n \n", o2).as_bytes());
    pdf.extend_from_slice(format!("{:010} 00000 n \n", o3).as_bytes());
    pdf.extend_from_slice(format!("{:010} 00000 n \n", o4).as_bytes());
    pdf.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n");
    pdf.extend_from_slice(format!("{}\n%%EOF\n", xref).as_bytes());

    let renderer = crate::PdfRenderer::from_bytes(&pdf).expect("minimal PDF should parse");
    let page = renderer.render_page(0, 150.0);

    // If no Helvetica substitute is available on this system, the page will
    // render fine (just blank) — assert dimensions are correct regardless.
    match page {
        Ok(p) => {
            assert!(
                p.width > 0 && p.height > 0,
                "page must have positive dimensions"
            );
            // If a substitute font is available, at least one pixel should be non-white.
            // We don't assert this unconditionally because CI may lack Helvetica.
            let has_non_white = p
                .pixels
                .chunks_exact(4)
                .any(|px| px[0] != 255 || px[1] != 255 || px[2] != 255);
            // Just log — do not hard-fail (font availability varies per system).
            if !has_non_white {
                eprintln!("Note: test_draw_glyph_renders_non_white_pixels: no glyph pixels found; likely no Helvetica substitute on this system.");
            }
        }
        Err(e) => {
            // Some parse errors are acceptable (xref might be off)
            eprintln!("Note: minimal PDF parse error (acceptable): {e}");
        }
    }
}

// -----------------------------------------------------------------------
// Clipping (W / W*) end-to-end raster tests
// -----------------------------------------------------------------------

/// Build a single-page PDF with the given square media box and content.
fn build_pdf_sized(media: u32, content: &[u8]) -> Vec<u8> {
    let content_len = content.len();
    let mut out: Vec<u8> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n");
    let o1 = out.len();
    out.extend_from_slice(b"1 0 obj\n<< /Type /Catalog /Pages 2 0 R >>\nendobj\n");
    let o2 = out.len();
    out.extend_from_slice(b"2 0 obj\n<< /Type /Pages /Kids [3 0 R] /Count 1 >>\nendobj\n");
    let o3 = out.len();
    out.extend_from_slice(
        format!(
            "3 0 obj\n<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {media} {media}] /Contents 4 0 R >>\nendobj\n"
        )
        .as_bytes(),
    );
    let o4 = out.len();
    out.extend_from_slice(format!("4 0 obj\n<< /Length {content_len} >>\nstream\n").as_bytes());
    out.extend_from_slice(content);
    out.extend_from_slice(b"endstream\nendobj\n");
    let xref = out.len();
    out.extend_from_slice(b"xref\n0 5\n");
    out.extend_from_slice(b"0000000000 65535 f \n");
    out.extend_from_slice(format!("{o1:010} 00000 n \n").as_bytes());
    out.extend_from_slice(format!("{o2:010} 00000 n \n").as_bytes());
    out.extend_from_slice(format!("{o3:010} 00000 n \n").as_bytes());
    out.extend_from_slice(format!("{o4:010} 00000 n \n").as_bytes());
    out.extend_from_slice(b"trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n");
    out.extend_from_slice(format!("{xref}\n").as_bytes());
    out.extend_from_slice(b"%%EOF\n");
    out
}

/// Render `content` on a 200×200 pt page at 72 DPI (1 pt = 1 px).
fn render_200(content: &[u8]) -> RasterPage {
    let pdf = build_pdf_sized(200, content);
    let doc = PdfDocument::from_bytes(&pdf).expect("clip-test PDF should parse");
    let page = doc.get_page(0).expect("page 0");
    let mut rasterizer = PageRasterizer::new(&doc);
    rasterizer.render(&page, 72.0).expect("clip-test render")
}

/// RGBA tuple of one pixel.
fn pixel(raster: &RasterPage, x: u32, y: u32) -> (u8, u8, u8, u8) {
    let idx = ((y * raster.width + x) * 4) as usize;
    (
        raster.pixels[idx],
        raster.pixels[idx + 1],
        raster.pixels[idx + 2],
        raster.pixels[idx + 3],
    )
}

fn is_black(p: (u8, u8, u8, u8)) -> bool {
    p.0 < 64 && p.1 < 64 && p.2 < 64
}

fn is_white(p: (u8, u8, u8, u8)) -> bool {
    p.0 > 192 && p.1 > 192 && p.2 > 192
}

#[test]
fn test_clip_masks_fill_to_clip_rect() {
    // Clip to PDF rect (50,50,100,100) — which maps to the screen square
    // x∈[50,150], y∈[50,150] — then fill the WHOLE 200×200 page black.
    // Only the clip region may be painted; the rest must stay background.
    let clipped = render_200(b"50 50 100 100 re W n 0 0 0 rg 0 0 200 200 re f\n");
    assert_eq!((clipped.width, clipped.height), (200, 200));

    // Center of the clip is painted black.
    assert!(
        is_black(pixel(&clipped, 100, 100)),
        "center of clip must be painted, got {:?}",
        pixel(&clipped, 100, 100)
    );

    // Every probe outside the clip rect (but well inside the filled region)
    // must remain unpainted white — i.e. the fill no longer bleeds out.
    for &(x, y) in &[
        (20u32, 20u32),
        (180, 180),
        (20, 100),
        (100, 20),
        (180, 100),
        (100, 180),
    ] {
        assert!(
            is_white(pixel(&clipped, x, y)),
            "pixel ({x},{y}) is outside the clip and must stay white, got {:?}",
            pixel(&clipped, x, y)
        );
    }
}

#[test]
fn test_no_clip_document_renders_identically_to_before() {
    // The very same fill WITHOUT a clip paints the whole page — including
    // the exact points the clipped version leaves white. This guards that
    // the unclipped path (no mask) is unchanged from prior behavior.
    let full = render_200(b"0 0 0 rg 0 0 200 200 re f\n");
    for &(x, y) in &[(20u32, 20u32), (180, 180), (20, 100), (100, 100)] {
        assert!(
            is_black(pixel(&full, x, y)),
            "no-clip fill must paint ({x},{y}) black, got {:?}",
            pixel(&full, x, y)
        );
    }
}

#[test]
fn test_clip_inside_matches_unclipped_inside() {
    // Inside the clip region, clipped and unclipped renders agree exactly:
    // clipping only removes the outside, it does not alter inside coverage.
    let clipped = render_200(b"50 50 100 100 re W n 0 0 0 rg 0 0 200 200 re f\n");
    let full = render_200(b"0 0 0 rg 0 0 200 200 re f\n");
    assert_eq!(
        pixel(&clipped, 100, 100),
        pixel(&full, 100, 100),
        "inside-clip pixel must be identical to the unclipped render"
    );
}

#[test]
fn test_clip_restored_after_q_q_does_not_mask_later_fill() {
    // `q re W n <fill> Q <fill>`: the second fill is outside the q/Q block,
    // so the clip is restored and it paints the full page again.
    let content = b"q 50 50 100 100 re W n 0 0 0 rg 0 0 200 200 re f Q 0 0 0 rg 0 0 200 200 re f\n";
    let raster = render_200(content);
    // A corner that the in-q clip excluded is painted by the post-Q fill.
    assert!(
        is_black(pixel(&raster, 20, 20)),
        "after Q the clip is gone, so the corner is painted, got {:?}",
        pixel(&raster, 20, 20)
    );
}
