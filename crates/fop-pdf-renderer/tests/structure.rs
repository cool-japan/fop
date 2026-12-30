//! Document structure: references, page attributes, filters, cross-references

mod common;

use common::*;
use fop_pdf_renderer::{PdfRenderError, PdfRenderer};

/// Fills the lower left quarter of a 400 x 300 page.
const QUARTER: &str = "0 0 1 rg 0 0 200 150 re f";

fn assert_quarter(page: &fop_pdf_renderer::RasterPage) {
    assert_eq!((page.width, page.height), (400, 300));
    assert_eq!(ink(page), Some([0, 150, 200, 300]));
    assert_eq!(pixel(page, 100, 200), BLUE);
    assert_eq!(page.diagnostics, []);
}

// ---------------------------------------------------------------------------
// Indirect references (pdfrenderer-v02). ISO 32000-1 §7.3.10 allows them for
// any value in a dictionary or array.
// ---------------------------------------------------------------------------

#[test]
fn indirect_values_are_resolved() {
    let direct = Pdf::page(QUARTER);
    let page = "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /MediaBox 5 0 R >>";
    let cases = [
        direct
            .clone()
            .object(2, "<< /Type /Pages /Kids 5 0 R /Count 6 0 R >>")
            .object(5, "[3 0 R]")
            .object(6, "1"),
        direct
            .clone()
            .object(3, page)
            .object(5, "[0 0 6 0 R 300]")
            .object(6, "400"),
        direct
            .clone()
            .object(
                3,
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 400 300] /Contents 5 0 R >>",
            )
            .object(5, "[4 0 R 6 0 R]")
            .stream(6, "", " "),
        direct
            .clone()
            .stream(
                4,
                "/Filter 5 0 R",
                b"302030203120726720302030203230302031353020726520662A>",
            )
            .object(5, "[6 0 R]")
            .object(6, "/ASCIIHexDecode"),
        direct
            .object(
                4,
                format!("<< /Length 5 0 R >>\nstream\n{QUARTER}\nendstream"),
            )
            .object(5, QUARTER.len().to_string()),
    ];
    for pdf in &cases {
        assert_eq!(pdf.renderer().page_count(), 1);
        assert_eq!(pdf.renderer().diagnostics(), []);
        assert_quarter(&pdf.render());
    }
}

// ---------------------------------------------------------------------------
// Page attributes (pdfrenderer-12)
// ---------------------------------------------------------------------------

/// §7.7.3.4: Resources, MediaBox, CropBox and Rotate are inherited.
#[test]
fn page_attributes_are_inherited() {
    let tree = format!(
        "<< /Type /Pages /Kids [5 0 R] /Count 1 /MediaBox [0 0 400 300] /Rotate 180 \
         /Resources << /Font << /F1 {HELVETICA} >> >> >>"
    );
    let pdf = Pdf::page("0 0 1 rg 200 150 200 150 re f BT /F1 10 Tf (i) Tj ET")
        .object(2, tree)
        // Without /Type, the kind of a node follows from /Kids.
        .object(5, "<< /Kids [3 0 R] /Count 1 /Rotate 0 >>")
        .object(3, "<< /Rotate 180 /Contents 4 0 R >>");
    let page = pdf.render();
    assert_eq!((page.width, page.height), (400, 300));
    assert_eq!(pixel(&page, 100, 200), BLUE);
    assert_eq!(pixel(&page, 300, 100), WHITE);
    assert_eq!(pdf.glyphs().len(), 1);
}

#[test]
fn media_box_origin_and_corner_order() {
    let content = "0 0 1 rg 100 100 50 20 re f";
    for media_box in ["[100 100 500 400]", "[500 400 100 100]"] {
        let page = Pdf::page_with(&format!("/MediaBox {media_box}"), content).render();
        assert_eq!((page.width, page.height), (400, 300));
        assert_eq!(ink(&page), Some([0, 280, 50, 300]));
    }
}

#[test]
fn crop_box_and_user_unit() {
    let content = "0 0 1 rg 100 100 50 20 re f";
    let boxes = "/MediaBox [0 0 400 300] /CropBox [90 80 9999 280]";
    let page = Pdf::page_with(boxes, content).render();
    assert_eq!((page.width, page.height), (310, 200));
    assert_eq!(ink(&page), Some([10, 160, 60, 180]));
    let page = Pdf::page_with(&format!("{boxes} /UserUnit 2"), content).render();
    assert_eq!((page.width, page.height), (620, 400));
    assert_eq!(ink(&page), Some([20, 320, 120, 360]));
}

/// §14.11.2 and Table 30: /Rotate turns the page clockwise.
#[test]
fn rotation() {
    let content = "0 0 1 rg 10 20 50 30 re f";
    for (angle, size, expected) in [
        (0, (400, 300), [10, 250, 60, 280]),
        (90, (300, 400), [20, 10, 50, 60]),
        (180, (400, 300), [340, 20, 390, 50]),
        (270, (300, 400), [250, 340, 280, 390]),
        (-90, (300, 400), [250, 340, 280, 390]),
        (450, (300, 400), [20, 10, 50, 60]),
    ] {
        let attributes = format!("/MediaBox [0 0 400 300] /Rotate {angle}");
        let page = Pdf::page_with(&attributes, content).render();
        assert_eq!((page.width, page.height), size, "{angle}");
        assert_eq!(ink(&page), Some(expected), "{angle}");
    }
}

// ---------------------------------------------------------------------------
// Encryption (pdfrenderer-15, -v01, pdf-35, bindings-v04)
// ---------------------------------------------------------------------------

/// Encrypted documents used to hang, or to give a blank page and success.
#[test]
fn encryption_is_an_error() {
    let pdf = Pdf::page(QUARTER).object(
        5,
        "<< /Filter /Standard /V 2 /R 3 /Length 128 /P -4 /O (x) /U (y) >>",
    );
    for trailer in ["/Encrypt 5 0 R", "/Encrypt << /Filter /Standard >>"] {
        let file = pdf.clone().trailer(trailer).build();
        assert!(matches!(
            PdfRenderer::from_bytes(&file),
            Err(PdfRenderError::Encrypted)
        ));
    }
    let file = pdf.build_with_xref_stream("/W [1 4 1] /Encrypt 5 0 R", |rows| rows.concat());
    assert!(matches!(
        PdfRenderer::from_bytes(&file),
        Err(PdfRenderError::Encrypted)
    ));
}

// ---------------------------------------------------------------------------
// Filters (pdfrenderer-16)
// ---------------------------------------------------------------------------

#[test]
fn filter_chain() {
    let hex: String = QUARTER.bytes().map(|b| format!("{b:02x} ")).collect();
    // RunLengthDecode: literal runs of up to 128 bytes, then the end marker
    let mut data = vec![hex.len().min(128) as u8 - 1];
    assert!(hex.len() <= 128);
    data.extend_from_slice(hex.as_bytes());
    data.push(128);
    let filters = "/Filter [/RunLengthDecode /ASCIIHexDecode]";
    assert_quarter(&Pdf::page("").stream(4, filters, data).render());
}

/// The encoded bytes used to be interpreted as page content.
#[test]
fn unsupported_filters_are_errors() {
    for filter in ["LZWDecode", "JBIG2Decode", "Crypt", "NoSuchFilter"] {
        let pdf = Pdf::page("").stream(4, &format!("/Filter /{filter}"), QUARTER);
        let result = pdf.renderer().render_page(0, 72.0);
        match result {
            Err(PdfRenderError::Unsupported(message)) => {
                assert!(message.contains(filter), "{message}");
            }
            other => panic!("{filter}: {:?}", other.map(|page| page.diagnostics)),
        }
    }
    let pdf = Pdf::page("").stream(4, "/F (other.bin)", QUARTER);
    assert!(matches!(
        pdf.renderer().render_page(0, 72.0),
        Err(PdfRenderError::Unsupported(_))
    ));
}

/// zlib data without compression (RFC 1951 §3.2.4)
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    let length = data.len() as u16;
    let mut out = vec![0x78, 0x01, 0x01];
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(&(!length).to_le_bytes());
    out.extend_from_slice(data);
    out.extend_from_slice(&((b << 16) | a).to_be_bytes());
    out
}

/// Most PDF writers use the PNG "Up" predictor here (§7.4.4.4).
#[test]
fn cross_reference_stream_with_predictor() {
    let pdf = Pdf::page(QUARTER);
    let plain = pdf.build_with_xref_stream("/W [1 4 1]", |rows| rows.concat());
    let predicted = pdf.build_with_xref_stream(
        "/W [1 4 1] /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 6 >>",
        |rows| {
            let mut previous = [0u8; 6];
            let mut out = Vec::new();
            for row in rows {
                out.push(2);
                out.extend(row.iter().zip(previous).map(|(a, b)| a.wrapping_sub(b)));
                previous = *row;
            }
            zlib_stored(&out)
        },
    );
    for file in [plain, predicted] {
        let renderer = PdfRenderer::from_bytes(&file).expect("test: parse");
        assert_quarter(&renderer.render_page(0, 72.0).expect("test: render"));
    }
}

/// §7.5.6: a later section replaces objects of the earlier ones.
#[test]
fn incremental_update_and_trailing_bytes() {
    let mut file = Pdf::page("1 0 0 rg 0 0 400 300 re f").build();
    let text = String::from_utf8_lossy(&file).into_owned();
    let previous = text.find("xref\n").expect("test: xref");
    let object = file.len();
    file.extend_from_slice(
        format!(
            "4 0 obj\n<< /Length {} >>\nstream\n{QUARTER}\nendstream\nendobj\n",
            QUARTER.len()
        )
        .as_bytes(),
    );
    let start = file.len();
    file.extend_from_slice(
        format!(
            "xref\n4 1\n{object:010} 00000 n \ntrailer\n<< /Size 5 /Root 1 0 R /Prev {previous} >>\n\
             startxref\n{start}\n%%EOF\n"
        )
        .as_bytes(),
    );
    file.extend_from_slice(&[0; 600]);
    let renderer = PdfRenderer::from_bytes(&file).expect("test: parse");
    assert_quarter(&renderer.render_page(0, 72.0).expect("test: render"));
}

/// Object streams are not supported. This used to be "Catalog not found".
#[test]
fn object_streams_are_reported() {
    let file = Pdf::page("").build_with_xref_stream("/W [1 4 1]", |rows| {
        let mut rows = rows.to_vec();
        rows[1] = [2, 0, 0, 0, 9, 0];
        rows.concat()
    });
    match PdfRenderer::from_bytes(&file) {
        Err(PdfRenderError::Unsupported(message)) => assert!(message.contains("object streams")),
        other => panic!("{:?}", other.map(|r| r.page_count())),
    }
}
