//! Builders for small PDF and TrueType files
// Each test binary uses a part of this module.
#![allow(dead_code)]

use fop_pdf_renderer::content::{ContentInterpreter, DrawCommand};
use fop_pdf_renderer::parser::PdfDocument;
use fop_pdf_renderer::text::PositionedGlyph;
use fop_pdf_renderer::{Diagnostic, Diagnostics, PdfRenderer, RasterPage};
use std::collections::HashMap;

/// A PDF made of numbered objects. Object 1 is the document catalog.
#[derive(Clone)]
pub struct Pdf {
    objects: Vec<(u32, Vec<u8>)>,
    trailer: String,
}

pub const HELVETICA: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";

impl Pdf {
    pub fn new() -> Self {
        Self {
            objects: Vec::new(),
            trailer: String::new(),
        }
    }

    /// A document with one 400 x 300 page: catalog 1, page tree 2, page 3,
    /// content 4, and Helvetica as resource F1.
    pub fn page(content: impl AsRef<[u8]>) -> Self {
        Self::page_with(
            &format!("/MediaBox [0 0 400 300] /Resources << /Font << /F1 {HELVETICA} >> >>"),
            content,
        )
    }

    /// Like [`Pdf::page`], with other page attributes
    pub fn page_with(attributes: &str, content: impl AsRef<[u8]>) -> Self {
        Self::new()
            .object(1, "<< /Type /Catalog /Pages 2 0 R >>")
            .object(2, "<< /Type /Pages /Kids [3 0 R] /Count 1 >>")
            .object(
                3,
                format!("<< /Type /Page /Parent 2 0 R /Contents 4 0 R {attributes} >>"),
            )
            .stream(4, "", content)
    }

    /// Add an object with a number that is not used yet
    pub fn append(mut self, number: u32, body: impl AsRef<[u8]>) -> Self {
        self.objects.push((number, body.as_ref().to_vec()));
        self
    }

    /// Add an object, or replace the one with the same number
    pub fn object(mut self, number: u32, body: impl AsRef<[u8]>) -> Self {
        self.objects.retain(|(n, _)| *n != number);
        self.objects.push((number, body.as_ref().to_vec()));
        self
    }

    pub fn stream(self, number: u32, dict: &str, data: impl AsRef<[u8]>) -> Self {
        let data = data.as_ref();
        let mut body = format!("<< {dict} /Length {} >>\nstream\n", data.len()).into_bytes();
        body.extend_from_slice(data);
        body.extend_from_slice(b"\nendstream");
        self.object(number, body)
    }

    /// Additional trailer entries
    pub fn trailer(mut self, entries: &str) -> Self {
        self.trailer = entries.to_string();
        self
    }

    /// File without cross-reference table, and the offset of each object
    fn body(&self) -> (Vec<u8>, Vec<(u32, usize)>) {
        let mut out = b"%PDF-1.7\n".to_vec();
        let mut offsets = Vec::new();
        for (number, body) in &self.objects {
            offsets.push((*number, out.len()));
            out.extend_from_slice(format!("{number} 0 obj\n").as_bytes());
            out.extend_from_slice(body);
            out.extend_from_slice(b"\nendobj\n");
        }
        (out, offsets)
    }

    pub fn build(&self) -> Vec<u8> {
        let (mut out, offsets) = self.body();
        let start = out.len();
        let size = offsets.iter().map(|(n, _)| n + 1).max().unwrap_or(1);
        let offsets: HashMap<u32, usize> = offsets.into_iter().collect();
        out.extend_from_slice(format!("xref\n0 {size}\n0000000000 65535 f \n").as_bytes());
        for number in 1..size {
            let entry = match offsets.get(&number) {
                Some(offset) => format!("{offset:010} 00000 n \n"),
                None => "0000000000 65535 f \n".to_string(),
            };
            out.extend_from_slice(entry.as_bytes());
        }
        let trailer = &self.trailer;
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {size} /Root 1 0 R {trailer} >>\nstartxref\n{start}\n%%EOF\n"
            )
            .as_bytes(),
        );
        out
    }

    /// Build with a cross-reference stream whose rows (type, offset in four
    /// bytes, generation) are encoded by `encode`
    pub fn build_with_xref_stream(
        &self,
        dict: &str,
        encode: impl Fn(&[[u8; 6]]) -> Vec<u8>,
    ) -> Vec<u8> {
        let (mut out, offsets) = self.body();
        let start = out.len();
        let size = offsets.iter().map(|(n, _)| n + 1).max().unwrap_or(1);
        let rows: Vec<[u8; 6]> = (0..size)
            .map(|number| match offsets.iter().find(|(n, _)| *n == number) {
                Some((_, offset)) => {
                    let [a, b, c, d] = (*offset as u32).to_be_bytes();
                    [1, a, b, c, d, 0]
                }
                None => [0; 6],
            })
            .collect();
        let data = encode(&rows);
        out.extend_from_slice(
            format!(
                "{size} 0 obj\n<< /Type /XRef /Size {size} /Root 1 0 R {dict} /Length {} >>\nstream\n",
                data.len()
            )
            .as_bytes(),
        );
        out.extend_from_slice(&data);
        out.extend_from_slice(
            format!("\nendstream\nendobj\nstartxref\n{start}\n%%EOF\n").as_bytes(),
        );
        out
    }

    pub fn renderer(&self) -> PdfRenderer {
        PdfRenderer::from_bytes(&self.build()).expect("test: parse PDF")
    }

    /// Render the first page with one pixel per point
    pub fn render(&self) -> RasterPage {
        self.renderer()
            .render_page(0, 72.0)
            .expect("test: render page")
    }

    pub fn text(&self) -> String {
        self.renderer().extract_text(0).expect("test: extract text")
    }

    /// The glyphs of the first page
    pub fn glyphs(&self) -> Vec<PositionedGlyph> {
        let doc = PdfDocument::from_bytes(&self.build()).expect("test: parse PDF");
        let page = doc.get_page(0).expect("test: page");
        let height = (page.media_box[3] - page.media_box[1]) as f32;
        let diagnostics = Diagnostics::default();
        ContentInterpreter::new(&doc, &page.resources, height, &diagnostics)
            .interpret(&page.content)
            .expect("test: interpret")
            .into_iter()
            .filter_map(|command| match command {
                DrawCommand::DrawGlyph { glyph, .. } => Some(glyph),
                _ => None,
            })
            .collect()
    }

    /// Horizontal positions of the glyphs of the first page
    pub fn glyph_xs(&self) -> Vec<f32> {
        self.glyphs().iter().map(|glyph| glyph.x).collect()
    }
}

pub fn assert_close(actual: &[f32], expected: &[f32]) {
    let is_close = actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .all(|(a, b)| (a - b).abs() < 0.01);
    assert!(is_close, "got {actual:?}, expected {expected:?}");
}

/// Whether some diagnostic contains `text`
pub fn reports(diagnostics: &[Diagnostic], text: &str) -> bool {
    diagnostics.iter().any(|d| d.to_string().contains(text))
}

pub fn assert_reports(diagnostics: &[Diagnostic], text: &str) {
    assert!(
        reports(diagnostics, text),
        "{text:?} not in {diagnostics:?}"
    );
}

pub const WHITE: [u8; 3] = [255, 255, 255];
pub const BLACK: [u8; 3] = [0, 0, 0];
pub const RED: [u8; 3] = [255, 0, 0];
pub const GREEN: [u8; 3] = [0, 255, 0];
pub const BLUE: [u8; 3] = [0, 0, 255];

/// Colour of a pixel, counted from the top left
pub fn pixel(page: &RasterPage, x: u32, y: u32) -> [u8; 3] {
    let i = ((y * page.width + x) * 4) as usize;
    [page.pixels[i], page.pixels[i + 1], page.pixels[i + 2]]
}

/// Smallest rectangle (left, top, right, bottom; exclusive) around all pixels
/// that are not white
pub fn ink(page: &RasterPage) -> Option<[u32; 4]> {
    let mut result: Option<[u32; 4]> = None;
    for y in 0..page.height {
        for x in 0..page.width {
            if pixel(page, x, y) != WHITE {
                let [l, t, r, b] = result.unwrap_or([x, y, x + 1, y + 1]);
                result = Some([l.min(x), t.min(y), r.max(x + 1), b.max(y + 1)]);
            }
        }
    }
    result
}

// ---------------------------------------------------------------------------
// TrueType
// ---------------------------------------------------------------------------

/// Outline of a glyph that is a filled rectangle, in units of 1/1000 em
pub fn rectangle_glyph(left: i16, bottom: i16, right: i16, top: i16) -> Vec<u8> {
    let mut out = Vec::new();
    for value in [1, left, bottom, right, top] {
        out.extend_from_slice(&i16::to_be_bytes(value));
    }
    out.extend_from_slice(&[0, 3, 0, 0]); // last point; no instructions
    out.extend_from_slice(&[1; 4]); // four points on the curve, 16-bit deltas
    for value in [
        left,
        0,
        right - left,
        0,
        bottom,
        top - bottom,
        0,
        bottom - top,
    ] {
        out.extend_from_slice(&i16::to_be_bytes(value));
    }
    out
}

/// A glyph that consists of other glyphs
pub fn composite_glyph(components: &[u16]) -> Vec<u8> {
    let mut out = vec![0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0, 0];
    for (i, component) in components.iter().enumerate() {
        let more = if i + 1 < components.len() { 0x20 } else { 0 };
        // Arguments are offsets in bytes.
        out.extend_from_slice(&[0, 0x02 | more]);
        out.extend_from_slice(&component.to_be_bytes());
        out.extend_from_slice(&[0, 0]);
    }
    out
}

/// A TrueType font with 1000 units per em and the given glyph outlines. Each
/// glyph is 500 units wide. There is no `cmap`.
pub fn truetype_font(glyphs: &[Vec<u8>]) -> Vec<u8> {
    let count = glyphs.len() as u16;
    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&[0x5F, 0x0F, 0x3C, 0xF5]);
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[51] = 1; // long offsets in loca
    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&[0, 1, 0, 0]);
    hhea[4..6].copy_from_slice(&800i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-200i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&count.to_be_bytes());
    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&[0, 1, 0, 0]);
    maxp[4..6].copy_from_slice(&count.to_be_bytes());
    let (mut glyf, mut loca, mut hmtx) = (Vec::new(), Vec::new(), Vec::new());
    for glyph in glyphs {
        loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());
        glyf.extend_from_slice(glyph);
        glyf.resize(glyf.len().next_multiple_of(4), 0);
        hmtx.extend_from_slice(&500u16.to_be_bytes());
        hmtx.extend_from_slice(&[0, 0]);
    }
    loca.extend_from_slice(&(glyf.len() as u32).to_be_bytes());

    let tables = [
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
    ];
    let mut out = vec![0, 1, 0, 0, 0, tables.len() as u8, 0, 0, 0, 0, 0, 0];
    let mut offset = out.len() + tables.len() * 16;
    let mut data = Vec::new();
    for (tag, table) in tables {
        out.extend_from_slice(tag);
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&(table.len() as u32).to_be_bytes());
        let padded = table.len().next_multiple_of(4);
        offset += padded;
        data.extend_from_slice(&table);
        data.resize(data.len() + padded - table.len(), 0);
    }
    out.extend_from_slice(&data);
    out
}

/// A CFF program with 1000 units per em, as for `/FontFile3`. With `cids`, it is a
/// CID-keyed one whose glyphs from 1 on have these CIDs.
pub fn cff_font(
    cids: Option<&[u16]>,
    charstrings: &[Vec<u8>],
    global_subrs: &[Vec<u8>],
) -> Vec<u8> {
    fn index(items: &[Vec<u8>]) -> Vec<u8> {
        let mut out = (items.len() as u16).to_be_bytes().to_vec();
        if items.is_empty() {
            return out;
        }
        out.push(4);
        let mut offset = 1u32;
        out.extend(offset.to_be_bytes());
        for item in items {
            offset += item.len() as u32;
            out.extend(offset.to_be_bytes());
        }
        out.extend(items.concat());
        out
    }
    // Numbers with the prefix 29 always have five bytes.
    let number = |value: usize| [&[29][..], &(value as u32).to_be_bytes()].concat();
    let start = [vec![1, 0, 4, 4], index(&[b"T".to_vec()])].concat();
    let middle = [index(&[]), index(global_subrs)].concat();
    let glyphs = index(charstrings);
    let Some(cids) = cids else {
        let offset = start.len() + 2 + 1 + 8 + 6 + middle.len();
        let top = [number(offset), vec![17]].concat();
        return [start, index(&[top]), middle, glyphs].concat();
    };
    let charset = [
        &[0][..],
        &cids
            .iter()
            .flat_map(|cid| cid.to_be_bytes())
            .collect::<Vec<_>>(),
    ];
    let charset = charset.concat();
    let select = [vec![0], vec![0; charstrings.len()]].concat();
    // An empty private dictionary at the beginning of the file
    let private = [number(0), number(0), vec![18]].concat();
    let fonts = index(&[private]);
    let top_length = 15 + 2 + 6 + 6 + 7 + 7;
    let glyphs_at = start.len() + 2 + 1 + 8 + top_length + middle.len();
    let charset_at = glyphs_at + glyphs.len();
    let select_at = charset_at + charset.len();
    let fonts_at = select_at + select.len();
    let top = [
        [number(1), number(2), number(0), vec![12, 30]].concat(),
        [number(glyphs_at), vec![17]].concat(),
        [number(charset_at), vec![15]].concat(),
        [number(select_at), vec![12, 37]].concat(),
        [number(fonts_at), vec![12, 36]].concat(),
    ]
    .concat();
    assert_eq!(top.len(), top_length);
    [start, index(&[top]), middle, glyphs, charset, select, fonts].concat()
}

/// Type 2 charstring of a filled rectangle
pub fn rectangle_charstring(left: i16, bottom: i16, right: i16, top: i16) -> Vec<u8> {
    let number = |value: i16| [&[28][..], &value.to_be_bytes()].concat();
    let (width, height) = (right - left, top - bottom);
    [
        [number(left), number(bottom), vec![21]].concat(), // rmoveto
        [number(width), number(height), number(-width), vec![6]].concat(), // hlineto
        vec![14],                                          // endchar
    ]
    .concat()
}

/// A page whose font F1 is an embedded CFF program. Objects 5 to 8 are used.
pub fn page_with_cff_font(program: &[u8], content: &str) -> Pdf {
    page_with_embedded_font("/W [0 65535 500]", &[], content)
        .object(
            7,
            "<< /Type /FontDescriptor /FontName /Test /Flags 4 /FontFile3 8 0 R >>",
        )
        .stream(8, "/Subtype /CIDFontType0C", program)
}

/// A page whose font F1 is an embedded composite font. `descendant` holds more
/// entries of the CIDFont dictionary. Objects 5 to 8 are used.
pub fn page_with_embedded_font(descendant: &str, glyphs: &[Vec<u8>], content: &str) -> Pdf {
    let font = truetype_font(glyphs);
    Pdf::page_with(
        "/MediaBox [0 0 400 300] /Resources << /Font << /F1 5 0 R >> >>",
        content,
    )
    .object(
        5,
        "<< /Type /Font /Subtype /Type0 /BaseFont /Test /Encoding /Identity-H \
         /DescendantFonts [6 0 R] >>",
    )
    .object(
        6,
        format!(
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Test /FontDescriptor 7 0 R \
             {descendant} >>"
        ),
    )
    .object(
        7,
        "<< /Type /FontDescriptor /FontName /Test /Flags 4 /FontFile2 8 0 R >>",
    )
    .stream(8, "", font)
}
