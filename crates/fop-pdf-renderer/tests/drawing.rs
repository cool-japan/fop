//! Paths, colours, images, and the reporting of what is not drawn

mod common;

use common::*;
use fop_pdf_renderer::{DiagnosticKind, PdfRenderError, PdfRenderer, RenderOptions};

/// Page with XObject `Im` = object 5
fn page_with_image(dict: &str, data: &[u8], content: &str) -> Pdf {
    Pdf::page_with(
        "/MediaBox [0 0 100 100] /Resources << /XObject << /Im 5 0 R >> >>",
        content,
    )
    .stream(5, &format!("/Type /XObject /Subtype /Image {dict}"), data)
}

/// 2 x 2 pixels: red, green / blue, black
const RGB_2X2: (&str, [u8; 12]) = (
    "/Width 2 /Height 2 /ColorSpace /DeviceRGB /BitsPerComponent 8",
    [255, 0, 0, 0, 255, 0, 0, 0, 255, 0, 0, 0],
);

/// Colours of the image cells in the 40 x 40 square whose lower left corner is
/// at (20, 10): top left, top right, bottom left, bottom right
fn cells(content: &str) -> [[u8; 3]; 4] {
    let page = page_with_image(RGB_2X2.0, &RGB_2X2.1, content).render();
    assert_eq!(page.diagnostics, []);
    assert_eq!(ink(&page), Some([20, 50, 60, 90]), "{content}");
    [(30, 60), (50, 60), (30, 80), (50, 80)].map(|(x, y)| pixel(&page, x, y))
}

/// The image matrix used to be applied without flipping and without rotation.
#[test]
fn images_follow_the_matrix() {
    let upright = "40 0 0 40 20 10 cm /Im Do";
    assert_eq!(cells(upright), [RED, GREEN, BLUE, BLACK]);
    let mirrored = "-40 0 0 40 60 10 cm /Im Do";
    assert_eq!(cells(mirrored), [GREEN, RED, BLACK, BLUE]);
    let upside_down = "40 0 0 -40 20 50 cm /Im Do";
    assert_eq!(cells(upside_down), [BLUE, BLACK, RED, GREEN]);
    let turned_left = "0 40 -40 0 60 10 cm /Im Do";
    assert_eq!(cells(turned_left), [GREEN, BLACK, RED, BLUE]);
}

#[test]
fn image_samples_of_all_depths() {
    let gray = |bits: u32, data: &[u8]| {
        let dict = format!("/Width 3 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent {bits}");
        let page = page_with_image(&dict, data, "90 0 0 90 0 0 cm /Im Do").render();
        [15, 45, 75].map(|x| pixel(&page, x, 50)[0])
    };
    assert_eq!(gray(1, &[0b1010_0000]), [255, 0, 255]);
    assert_eq!(gray(2, &[0b0110_1100]), [85, 170, 255]);
    assert_eq!(gray(4, &[0x3C, 0xF0]), [0x33, 0xCC, 0xFF]);
    assert_eq!(
        gray(16, &[0x10, 0xFF, 0x20, 0, 0xFF, 0]),
        [0x10, 0x20, 0xFF]
    );
}

#[test]
fn unsupported_images_are_reported() {
    let draw = "90 0 0 90 0 0 cm /Im Do";
    let size = "/Width 1 /Height 1 /BitsPerComponent 8";
    for (dict, expected) in [
        ("/Width 1 /Height 1 /ImageMask true", "image masks"),
        (
            &format!("{size} /ColorSpace [/Indexed /DeviceRGB 0]"),
            "Indexed",
        ),
        (
            &format!("{size} /ColorSpace [/DeviceN [/A /B] /DeviceRGB 0 0]"),
            "DeviceN",
        ),
        (
            &format!("{size} /ColorSpace /DeviceGray /Filter /JPXDecode"),
            "JPXDecode",
        ),
        (
            "/Width 0 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray",
            "/Width",
        ),
        (
            &format!("{size} /ColorSpace /DeviceGray /Filter /DCTDecode"),
            "JPEG",
        ),
    ] {
        let page = page_with_image(dict, &[0], draw).render();
        assert_eq!(ink(&page), None, "{dict}");
        assert_eq!(page.diagnostics.len(), 1, "{:?}", page.diagnostics);
        assert_eq!(page.diagnostics[0].kind, DiagnosticKind::Image);
        assert_reports(&page.diagnostics, expected);
    }
    // These are drawn, but not faithfully.
    let gray = format!("{size} /ColorSpace /DeviceGray");
    for (extra, data, expected) in [
        ("/SMask << >>", &[0u8][..], "SMask"),
        ("/Mask [0 0]", &[0], "/Mask"),
        ("/Decode [1 /a]", &[0], "/Decode"),
        ("", &[], "shorter"),
    ] {
        let page = page_with_image(&format!("{gray} {extra}"), data, draw).render();
        assert_eq!(pixel(&page, 50, 50), BLACK);
        assert_reports(&page.diagnostics, expected);
    }
}

/// Samples that begin with FF D8 FF used to be taken for a JPEG file.
#[test]
fn samples_are_not_mistaken_for_a_jpeg_file() {
    let data = [255, 216, 255, 0, 255, 0, 0, 0, 255, 0, 0, 0];
    let page = page_with_image(RGB_2X2.0, &data, "40 0 0 40 20 10 cm /Im Do").render();
    assert_eq!(page.diagnostics, []);
    let colours = [(30, 60), (50, 60), (30, 80), (50, 80)].map(|(x, y)| pixel(&page, x, y));
    assert_eq!(colours, [[255, 216, 255], GREEN, BLUE, BLACK]);
}

/// `sc`, `scn` and `cs` used to be ignored.
#[test]
fn general_colour_operators() {
    let content = "/DeviceRGB cs 0 1 0 sc 0 0 20 20 re f \
        /DeviceCMYK cs 0 1 1 0 scn 20 0 20 20 re f \
        0 0 1 rg /DeviceGray cs 40 0 20 20 re f \
        0 0 1 rg 1 0 0 scn 60 0 20 20 re f";
    let page = Pdf::page(content).render();
    let colours = [10, 30, 50, 70].map(|x| pixel(&page, x, 290));
    assert_eq!(colours, [GREEN, RED, BLACK, RED]);
    assert_eq!(page.diagnostics, []);
}

#[test]
fn graphics_state_dictionary() {
    let states = "/ExtGState << /Half << /Type /ExtGState /ca 0.5 /LW 8 >> \
        /Odd << /BM /Odd /HT /Default >> >>";
    let attributes = format!("/MediaBox [0 0 100 100] /Resources << {states} >>");
    let page = Pdf::page_with(
        &attributes,
        "q /Half gs 0 0 40 40 re f Q 60 0 40 40 re f /Half gs 0 70 m 100 70 l S",
    )
    .render();
    let gray = pixel(&page, 20, 80)[0];
    assert!((126..=129).contains(&gray), "{gray}");
    assert_eq!(pixel(&page, 80, 80), BLACK);
    assert_eq!(pixel(&page, 50, 27), BLACK);
    assert_eq!(pixel(&page, 50, 24), WHITE);
    assert_eq!(page.diagnostics, []);
    let page = Pdf::page_with(&attributes, "/Odd gs /Missing gs").render();
    assert_reports(&page.diagnostics, "blend mode Odd");
    assert_reports(&page.diagnostics, "parameter HT");
    assert_reports(&page.diagnostics, "Missing is not in the resources");
}

/// §8.4.3.2: the line width is measured in user space, and so are dashes.
#[test]
fn strokes_scale_with_the_matrix() {
    let page = Pdf::page("10 0 0 20 0 0 cm 1 w [2 1] 0 d 0 5 m 9 5 l S").render();
    // Centre at y = 100, 20 wide; dashes of 20 and gaps of 10
    assert_eq!(ink(&page), Some([0, 190, 80, 210]));
    assert_eq!(pixel(&page, 25, 200), WHITE);
    assert_eq!(pixel(&page, 40, 200), BLACK);
}

/// tiny-skia overflows on such coordinates, so they are cut off before.
#[test]
fn shapes_far_larger_than_the_page() {
    let page = Pdf::page(
        "1 0 0 RG 40 w 1 J 1 j -999999999 100 m 999999999 100 l S \
         0 0 1 RG 20 w 0 J [30 10] 0 d 0 200 m 100000 200 l S \
         0 1 0 rg -99999999 0 m 0 -99999999 l 99999999 0 l 0 20 l f",
    )
    .render();
    assert_eq!(page.diagnostics, []);
    let column = [185, 195, 215, 225].map(|y| pixel(&page, 200, y));
    assert_eq!(column, [RED, RED, RED, WHITE]);
    assert_eq!(pixel(&page, 200, 175), WHITE);
    let row = [25, 35, 45, 385, 395].map(|x| pixel(&page, x, 100));
    assert_eq!(row, [BLUE, WHITE, BLUE, BLUE, WHITE]);
    assert_eq!(pixel(&page, 200, 290), GREEN);
    assert_eq!(pixel(&page, 200, 270), WHITE);

    // Found by fuzzing
    let page = Pdf::page(
        "[3 1] 0 d 5 w 0 0 m 1 2 3 42222222222.2222222222 5 6 c b* \
         0 0 1 rg 100 100 50 50 re f",
    )
    .render();
    assert_eq!(pixel(&page, 120, 170), BLUE);
}

/// A rotated rectangle used to be replaced by its bounding box.
#[test]
fn rotated_rectangle() {
    let page = Pdf::page("0.7071 0.7071 -0.7071 0.7071 200 100 cm 0 0 100 100 re f").render();
    assert_eq!(pixel(&page, 200, 130), BLACK);
    assert_eq!(pixel(&page, 140, 190), WHITE);
}

/// §8.5.4: a clip path without extent leaves nothing to paint.
#[test]
fn empty_clip_hides_everything() {
    let page = Pdf::page("10 10 0 0 re W n 0 0 400 300 re f").render();
    assert_eq!(ink(&page), None);
}

// ---------------------------------------------------------------------------
// Diagnostics (pdfrenderer-21)
// ---------------------------------------------------------------------------

/// All of these used to be skipped without a trace.
#[test]
fn skipped_content_is_reported() {
    let attributes = format!(
        "/MediaBox [0 0 400 300] /Resources << /Font << /F1 {HELVETICA} >> \
         /XObject << /Fm 5 0 R >> >>"
    );
    for (content, expected) in [
        ("/Fm Do", "form Fm has no usable /BBox"),
        ("/Sh0 sh", "shading Sh0 is not in the resources"),
        ("/None Do", "XObject None"),
        ("BT /F9 10 Tf (x) Tj ET", "font F9"),
        ("BT (x) Tj ET", "without a font"),
        ("BT /F1 10 Tf 2 Tr (x) Tj ET", "text rendering mode 2"),
        ("/Pattern cs /P0 scn", "pattern P0 is not in the resources"),
        ("frobnicate", "unknown operator frobnicate"),
        ("1 0 rg", "operator rg"),
        ("BI /W 1 /H 1 /BPC 8 /CS /G ID x EI", "inline images"),
        ("Q", "Q without"),
        ("q", "more q than Q"),
        ("/OC /MC0 BDC EMC", "optional content"),
        ("10 10 l", "no current point"),
    ] {
        let form = "/Type /XObject /Subtype /Form";
        let pdf = Pdf::page_with(&attributes, content).stream(5, form, "");
        let diagnostics = pdf.render().diagnostics;
        assert_reports(&diagnostics, expected);

        let options = RenderOptions {
            strict: true,
            ..RenderOptions::default()
        };
        let strict = PdfRenderer::from_bytes_with_options(&pdf.build(), options)
            .expect("test: the structure is fine");
        assert!(
            matches!(
                strict.render_page(0, 72.0),
                Err(PdfRenderError::Incomplete(_))
            ),
            "{content}"
        );
    }
    // Unknown operators are allowed here (§7.8.2).
    let page = Pdf::page("BX frobnicate EX").render();
    assert_eq!(page.diagnostics, []);
}

#[test]
fn damaged_objects_are_reported() {
    let renderer = Pdf::page("").object(9, "<< /Unclosed (").renderer();
    assert_reports(renderer.diagnostics(), "object 9");
    let annotated = Pdf::page_with(
        "/MediaBox [0 0 9 9] /Annots [<< /Subtype /Widget /AP << /N 4 0 R >> >>]",
        "",
    );
    assert_reports(&annotated.render().diagnostics, "annotation");
}

/// Problems of the page itself also make the extracted text incomplete.
#[test]
fn text_extraction_reports_problems_of_the_page() {
    let pdf = Pdf::page("").object(
        3,
        format!(
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 99 99] /Contents [4 0 R 9 0 R] \
             /Resources << /Font << /F1 {HELVETICA} >> >> >>"
        ),
    );
    let pdf = pdf.stream(4, "", "BT /F1 9 Tf (a) Tj ET");
    let (text, diagnostics) = pdf
        .renderer()
        .extract_text_with_diagnostics(0)
        .expect("test: extract text");
    assert_eq!(text, "a");
    assert_reports(&diagnostics, "element of /Contents");
    let options = RenderOptions {
        strict: true,
        ..RenderOptions::default()
    };
    let strict = PdfRenderer::from_bytes_with_options(&pdf.build(), options).expect("test: parse");
    assert!(matches!(
        strict.extract_text(0),
        Err(PdfRenderError::Incomplete(_))
    ));
}

/// Data after `ID` used to be interpreted as operators.
#[test]
fn inline_image_data_is_skipped() {
    let mut content = b"BI /W 2 /H 2 /CS /RGB /BPC 8 ID ".to_vec();
    content.extend_from_slice(b"\xff\x00\x00)>\x00 EI \xff<{");
    content.extend_from_slice(b" EI 0 0 1 rg 0 0 50 50 re f");
    let page = Pdf::page(content).render();
    assert_eq!(ink(&page), Some([0, 250, 50, 300]));
    assert_eq!(pixel(&page, 20, 280), BLUE);
    assert_eq!(page.diagnostics.len(), 1, "{:?}", page.diagnostics);
}
