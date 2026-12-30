//! Malformed and hostile input: every call must return, quickly and without
//! panic, stack overflow or huge allocations. The cases come from an audit in
//! which each one crashed or hung the renderer.

mod common;
#[path = "../../../tests/support/cpu_time.rs"]
mod cpu_time;

use common::*;
use cpu_time::CpuTime;
use fop_pdf_renderer::{Limits, PdfRenderError, PdfRenderer, RenderOptions, Result};

const BLUE_SQUARE: &str = " 0 0 1 rg 0 0 50 50 re f";

fn with_limits(file: &[u8], limits: Limits) -> Result<PdfRenderer> {
    PdfRenderer::from_bytes_with_options(
        file,
        RenderOptions {
            strict: false,
            limits,
        },
    )
}

fn assert_limit<T>(result: Result<T>, expected: &str) {
    match result {
        Err(PdfRenderError::LimitExceeded(message)) => {
            assert!(message.contains(expected), "{message}");
        }
        Err(e) => panic!("unexpected error: {e}"),
        Ok(_) => panic!("the limit was not enforced"),
    }
}

/// The content after the malformed part is still drawn, and the text extractor
/// terminates as well.
fn assert_recovers(content: impl AsRef<[u8]>, expected: &str) {
    let mut content = content.as_ref().to_vec();
    content.extend_from_slice(BLUE_SQUARE.as_bytes());
    let pdf = Pdf::page(content);
    let page = pdf.render();
    assert_eq!(ink(&page), Some([0, 250, 50, 300]), "{expected}");
    assert_reports(&page.diagnostics, expected);
    assert_eq!(pdf.text(), "");
}

// ---------------------------------------------------------------------------
// Tokenizer (pdfrenderer-v01, pdf-35, bindings-v04, gap-a11y-structure-19)
// ---------------------------------------------------------------------------

#[test]
fn stray_delimiters_do_not_hang() {
    for stray in [")", ">", "{", "}", ")>{}"] {
        assert_recovers(stray, "stray delimiter");
    }
    assert_recovers("]", "unexpected ']'");
    assert_recovers("\u{e9} \u{1}", "unknown operator");
}

/// §14.6.2: a property list is a dictionary; its strings may contain `>>`.
#[test]
fn delimiters_in_property_list_strings() {
    let pdf = Pdf::page(
        "/Span << /ActualText (a>>b) /Alt <3E3E> /X << /Y [(>>)] >> >> BDC \
         BT /F1 10 Tf (hello) Tj ET EMC",
    );
    assert_eq!(pdf.text(), "hello");
    assert_eq!(pdf.render().diagnostics, []);
}

/// Each dictionary used to take a stack frame.
#[test]
fn many_dictionaries_do_not_overflow_the_stack() {
    let page = Pdf::page("<<>>".repeat(300_000) + " BMC" + BLUE_SQUARE).render();
    assert_eq!(ink(&page), Some([0, 250, 50, 300]));
}

#[test]
fn deep_nesting_in_content() {
    let nested = |open: &str, close: &str| open.repeat(100_000) + &close.repeat(100_000);
    let page = Pdf::page(nested("[", "]") + " TJ" + BLUE_SQUARE).render();
    assert_reports(&page.diagnostics, "nested too deeply");
    assert_eq!(pixel(&page, 10, 290), BLUE);
    let page = Pdf::page(nested("<<", ">>") + " BMC" + BLUE_SQUARE).render();
    assert_reports(&page.diagnostics, "malformed dictionary");
    let page = Pdf::page(nested("(", ")") + " Tj" + BLUE_SQUARE).render();
    assert_eq!(pixel(&page, 10, 290), BLUE);
}

#[test]
fn truncated_tokens() {
    for (content, expected) in [
        ("(abc", "unterminated string"),
        ("<4142", "hexadecimal string"),
        ("<< /A", "malformed dictionary"),
        ("[1 2", "operands without an operator"),
        ("BI /W 1 ID", "without EI"),
        ("1 2 3", "operands without an operator"),
    ] {
        assert_reports(&Pdf::page(content).render().diagnostics, expected);
    }
}

// ---------------------------------------------------------------------------
// Objects and page tree (robust-20)
// ---------------------------------------------------------------------------

#[test]
fn nesting_depth_of_objects_is_limited() {
    for (open, close) in [("[", "]"), ("<</A ", ">>")] {
        let value = open.repeat(200_000) + "0" + &close.repeat(200_000);
        let file = Pdf::page("").object(9, value).build();
        assert_limit(PdfRenderer::from_bytes(&file), "nested more than 100");
    }
}

#[test]
fn page_tree_cycles() {
    let cycle = Pdf::new()
        .object(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .object(2, "<< /Type /Pages /Kids [2 0 R] /Count 1 >>");
    // A document whose pages cannot be found is not an empty document.
    assert!(matches!(
        PdfRenderer::from_bytes(&cycle.build()),
        Err(PdfRenderError::Parse(_))
    ));
    let partial = Pdf::page("").object(2, "<< /Type /Pages /Kids [3 0 R 2 0 R] /Count 2 >>");
    let renderer = partial.renderer();
    assert_eq!(renderer.page_count(), 1);
    assert_reports(renderer.diagnostics(), "occurs twice");
    assert_reports(renderer.diagnostics(), "declares 2 page(s) but 1");
}

/// The page tree can be as deep as the file is long.
#[test]
fn deep_page_tree() {
    const DEPTH: u32 = 50_000;
    let mut pdf = Pdf::page("").object(2, "<< /Kids [10 0 R] /Count 1 >>");
    for number in 10..DEPTH {
        let kid = if number + 1 == DEPTH { 3 } else { number + 1 };
        pdf = pdf.append(number, format!("<< /Kids [{kid} 0 R] >>"));
    }
    assert_eq!(pdf.renderer().page_count(), 1);
}

#[test]
fn reference_loops() {
    let pdf = Pdf::page(BLUE_SQUARE)
        .object(5, "6 0 R")
        .object(6, "5 0 R")
        .object(
            3,
            "<< /Type /Page /MediaBox [0 0 99 99] /Resources 5 0 R /Contents 4 0 R >>",
        );
    assert_eq!(pixel(&pdf.render(), 10, 90), BLUE);
    let pdf = pdf.object(3, "<< /Type /Page /MediaBox 5 0 R /Contents 4 0 R >>");
    assert!(pdf.renderer().render_page(0, 72.0).is_err());
}

#[test]
fn wrong_stream_lengths() {
    let length = BLUE_SQUARE.len() as i64;
    for wrong in [
        -1,
        0,
        length - 5,
        length + 5,
        4_294_967_295,
        i64::MAX,
        i64::MIN,
    ] {
        let object = format!("<< /Length {wrong} >>\nstream\n{BLUE_SQUARE}\nendstream");
        let pdf = Pdf::page("").object(4, object);
        assert_eq!(pixel(&pdf.render(), 10, 290), BLUE, "{wrong}");
        assert_reports(pdf.renderer().diagnostics(), "object 4");
    }
}

#[test]
fn damaged_cross_references() {
    let file = Pdf::page(BLUE_SQUARE).build();
    let text = String::from_utf8_lossy(&file).into_owned();
    let start = text.find("xref\n0 5").expect("test: xref");

    let replace = |from: &str, to: &str| text.replacen(from, to, 1).into_bytes();
    let startxref = |value: &str| {
        replace(
            &format!("startxref\n{start}"),
            &format!("startxref\n{value}"),
        )
    };
    for value in ["-1", "0", "99999999", "99999999999999999999999", "x"] {
        assert!(
            PdfRenderer::from_bytes(&startxref(value)).is_err(),
            "{value}"
        );
    }
    assert!(PdfRenderer::from_bytes(&replace("0 5\n", "4294967290 5\n")).is_err());
    assert!(PdfRenderer::from_bytes(&replace("0 5\n", "0 99999999999\n")).is_err());
    // An entry that points into nowhere: the object is missing, not a panic.
    let offset = format!("{:010}", text.find("4 0 obj").expect("test: object 4"));
    let renderer = PdfRenderer::from_bytes(&replace(&offset, "9999999999")).expect("test: parse");
    assert_reports(renderer.diagnostics(), "object 4");
    assert!(renderer.render_page(0, 72.0).is_err());
    // /Prev that leads back to the same section
    let looped = replace("/Root 1 0 R", &format!("/Root 1 0 R /Prev {start}"));
    assert!(PdfRenderer::from_bytes(&looped).is_ok_and(|r| r.page_count() == 1));
}

/// Negative and huge field widths in a cross-reference stream used to panic.
#[test]
fn invalid_cross_reference_stream_fields() {
    for dict in [
        "/W [1 -4 1]",
        "/W [1 4]",
        "/W [0 0 0]",
        "/W [9223372036854775807 4 1]",
        "/W [1 4 1] /Index [-5 5]",
        "/W [1 4 1] /Index [4294967295 5]",
        "/W [1 4 1] /Index [0]",
    ] {
        let file = Pdf::page("").build_with_xref_stream(dict, |rows| rows.concat());
        assert!(PdfRenderer::from_bytes(&file).is_err(), "{dict}");
    }
}

// ---------------------------------------------------------------------------
// Sizes (pdfrenderer-14, -v05)
// ---------------------------------------------------------------------------

#[test]
fn page_size_is_limited() {
    let huge = Pdf::page_with("/MediaBox [0 0 2000000 2000000]", "");
    assert_limit(huge.renderer().render_page(0, 72.0), "page of");
    let normal = Pdf::page("").renderer();
    assert_limit(normal.render_page(0, 1e9), "page of");
    assert_limit(normal.render_page(0, f32::MAX), "page of");
    for dpi in [0.0, -72.0, f32::NAN, f32::INFINITY] {
        assert!(normal.render_page(0, dpi).is_err(), "{dpi}");
    }
    for media_box in ["[0 0 0 0]", "[1 2]", "[/A 0 9 9]", "[]", "7"] {
        let pdf = Pdf::page_with(&format!("/MediaBox {media_box}"), "");
        assert!(pdf.renderer().render_page(0, 72.0).is_err(), "{media_box}");
    }
}

#[test]
fn image_size_is_limited() {
    for (width, height) in [
        (60_000i64, 60_000i64),
        (4_294_967_295, 4_294_967_295),
        (-1, 5),
    ] {
        let pdf = Pdf::page_with(
            "/MediaBox [0 0 100 100] /Resources << /XObject << /Im 5 0 R >> >>",
            "50 0 0 50 0 0 cm /Im Do",
        )
        .stream(
            5,
            &format!(
                "/Subtype /Image /Width {width} /Height {height} /ColorSpace /DeviceRGB \
                 /BitsPerComponent 8"
            ),
            [0; 48],
        );
        let page = pdf.render();
        assert_eq!(ink(&page), None);
        assert_reports(&page.diagnostics, "image Im is not drawn");
    }
}

/// An image drawn over a million points used to be painted pixel by pixel.
#[test]
fn huge_image_matrix() {
    let started = CpuTime::start();
    let page = Pdf::page_with(
        "/MediaBox [0 0 100 100] /Resources << /XObject << /Im 5 0 R >> >>",
        "1000000 0 0 1000000 0 0 cm /Im Do",
    )
    .stream(
        5,
        "/Subtype /Image /Width 1 /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8",
        [0],
    )
    .render();
    assert_eq!(pixel(&page, 50, 50), BLACK);
    started.assert_below(5);
}

/// A deflate stream of zero bytes: 1 bit for the length code 285 (258 bytes) and
/// 1 bit for the distance code 0 (1 byte)
fn zlib_bomb(bytes: usize) -> Vec<u8> {
    let mut bits: Vec<bool> = Vec::new();
    let mut put = |value: u32, count: u32| {
        bits.extend((0..count).map(|i| value >> i & 1 == 1));
    };
    // Dynamic block with the literal/length codes 0, 256 (2 bits each) and 285
    // (1 bit), and the distance code 0 (1 bit)
    put(1, 1); // last block
    put(2, 2); // dynamic
    put(286 - 257, 5); // literal/length codes 0 to 285
    put(0, 5); // one distance code
    put(18 - 4, 4);
    // Lengths of the code length codes 16 17 18 0 8 7 9 6 10 5 11 4 12 3 13 2 14 1:
    // 18 has 1 bit; 1 and 2 have 2 bits.
    for length in [0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 2, 0, 2] {
        put(length, 3);
    }
    // Codes, sent from the most significant bit: 18 = 0, 1 = 10, 2 = 11
    let zeros = |n: u32| n - 11;
    put(0b11, 2); // literal 0: 2 bits
    put(0, 1); // 255 zeros
    put(zeros(138), 7);
    put(0, 1);
    put(zeros(117), 7);
    put(0b11, 2); // end of block, 256: 2 bits
    put(0, 1); // 28 zeros
    put(zeros(28), 7);
    put(0b01, 2); // length code 285: 1 bit
    put(0b01, 2); // distance code 0: 1 bit
                  // Codes: 285 = 0, literal 0 = 10, end of block = 11, distance 0 = 0
    put(0b01, 2); // one zero byte
    let mut out = vec![0x78, 0x9C];
    bits.resize(bits.len() + bytes / 258 * 2, false);
    out.extend(bits.chunks(8).map(|byte| {
        byte.iter()
            .enumerate()
            .fold(0u8, |value, (i, &bit)| value | u8::from(bit) << i)
    }));
    out
}

/// 1 GiB of data used to be decoded into memory.
#[test]
fn decompression_is_limited() {
    let bomb = zlib_bomb(1 << 30);
    assert!(bomb.len() < 1_100_000);
    let file = Pdf::page("")
        .stream(4, "/Filter /FlateDecode", bomb)
        .build();
    let limits = Limits {
        max_decoded_stream_bytes: 1 << 20,
        ..Limits::default()
    };
    let renderer = with_limits(&file, limits).expect("test: parse");
    assert_limit(renderer.render_page(0, 72.0), "decoded stream");
}

/// The same content stream may be listed any number of times.
#[test]
fn repeated_content_is_limited() {
    let content = "q Q ".repeat(1000);
    let pdf = Pdf::page_with("/MediaBox [0 0 9 9]", content).object(
        3,
        format!(
            "<< /Type /Page /MediaBox [0 0 9 9] /Contents [{}] >>",
            "4 0 R ".repeat(100_000)
        ),
    );
    assert_limit(pdf.renderer().render_page(0, 72.0), "page content");
}

/// Every clip used to copy all previous ones.
#[test]
fn many_clips() {
    let content = "0 0 90 90 re W n 0 0 90 90 re f ".repeat(2_000);
    let page = Pdf::page_with("/MediaBox [0 0 100 100]", content).render();
    assert_eq!(ink(&page), Some([0, 10, 90, 100]));
}

#[test]
fn work_per_page_is_limited() {
    let limited = |limits: Limits, content: &str| {
        with_limits(&Pdf::page(content).build(), limits)
            .expect("test: parse")
            .render_page(0, 72.0)
    };
    let operators = Limits {
        max_operators: 100,
        ..Limits::default()
    };
    assert_limit(limited(operators.clone(), &"n ".repeat(200)), "operators");
    let text = format!("BT /F1 1 Tf ({}) Tj ET", "x".repeat(200));
    assert_limit(limited(operators, &text), "operators");

    let painted = Limits {
        max_painted_pixels: 10_000_000,
        ..Limits::default()
    };
    let fills = "0 0 400 300 re f ".repeat(200);
    assert_limit(limited(painted.clone(), &fills), "repaints");
    let dashes = "[0.001 0.001] 0 d 0 0 m 400 300 l S ".repeat(100);
    assert_limit(limited(painted, &dashes), "repaints");

    assert_limit(limited(Limits::default(), &"q ".repeat(5000)), "nested");
}

// ---------------------------------------------------------------------------
// Fonts
// ---------------------------------------------------------------------------

/// A small font can describe an outline of 2^30 rectangles.
#[test]
fn composite_glyph_bomb() {
    let mut glyphs = vec![
        rectangle_glyph(0, 0, 100, 100),
        rectangle_glyph(0, 0, 500, 500),
    ];
    // Each glyph consists of the previous one, twice.
    glyphs.extend((1..31).map(|previous| composite_glyph(&[previous, previous])));
    let own = glyphs.len() as u16;
    glyphs.push(composite_glyph(&[1, own]));

    let started = CpuTime::start();
    let render = |cid: u16| {
        let content = format!("BT /F1 100 Tf <{cid:04X}> Tj ET");
        page_with_embedded_font("/DW 500", &glyphs, &content).render()
    };
    assert_eq!(ink(&render(3)), Some([0, 250, 50, 300]));
    for bad in [31, own] {
        let page = render(bad);
        assert_eq!(ink(&page), None);
        assert_reports(&page.diagnostics, "invalid composite glyph");
    }
    started.assert_below(20);
}

#[test]
fn hostile_font_dictionaries() {
    let composite = |descendant: &str| {
        format!(
            "<< /Type /Font /Subtype /Type0 /BaseFont /X /Encoding /Identity-H \
             /DescendantFonts [<< /Subtype /CIDFontType2 {descendant} >>] >>"
        )
    };
    for font in [
        composite("/W [0 4294967295 500]"),
        composite("/W [0 65535 1 0 65535 1 0 65535 1 0 65535 1 0 65535 1]"),
        composite("/W [5 1 0 [[] /A] -1 [1]]"),
        composite("/CIDToGIDMap /Other"),
        composite("/FontDescriptor << /FontFile2 4 0 R >>"),
        "<< /Subtype /TrueType /FirstChar -9223372036854775808 /Widths [1 2] >>".to_string(),
        "<< /Subtype /Type1 /Encoding << /Differences [300 /a -1 /b 255 /c /d] >> >>".to_string(),
        "<< /Subtype /Type3 /FontMatrix [0.001 0 0 0.001 0 0] >>".to_string(),
        "<< /Subtype /Type1 /FontDescriptor << /FontFile 4 0 R >> >>".to_string(),
        "<< /Subtype /Type1 /FontDescriptor << /FontFile3 4 0 R >> >>".to_string(),
    ] {
        let attributes = format!("/MediaBox [0 0 99 99] /Resources << /Font << /F1 {font} >> >>");
        let pdf = Pdf::page_with(&attributes, format!("BT /F1 9 Tf (ab) Tj ET{BLUE_SQUARE}"));
        let page = pdf.render();
        assert_eq!(pixel(&page, 10, 90), BLUE, "{font}");
        assert!(!page.diagnostics.is_empty(), "{font}");
    }
}

// ---------------------------------------------------------------------------
// Small files that multiply work or memory
// ---------------------------------------------------------------------------

/// Tree nodes that share one /Kids array used to add its elements once per
/// node: here 9 million of them, and gigabytes for a file of a few megabytes.
#[test]
fn shared_kids_array_is_limited() {
    const NODES: u32 = 3_000;
    let kids: String = (0..NODES).map(|i| format!("{} 0 R ", i + 10)).collect();
    let mut pdf = Pdf::page("")
        .object(2, "<< /Type /Pages /Kids 5 0 R /Count 1 >>")
        .object(5, format!("[{kids}]"));
    for i in 0..NODES {
        pdf = pdf.append(i + 10, "<< /Type /Pages /Kids 5 0 R >>");
    }
    assert_limit(PdfRenderer::from_bytes(&pdf.build()), "page tree");
}

/// A few compressed bytes used to give any number of cross-reference entries.
#[test]
fn cross_reference_stream_entries_are_limited() {
    let index = "0 8000000 ".repeat(9);
    let dict = format!("/W [0 1 0] /Index [{index}] /Filter /RunLengthDecode");
    let file = Pdf::page("").build_with_xref_stream(&dict, |_| run_length_zeros(1 << 23));
    assert_limit(PdfRenderer::from_bytes(&file), "too many entries");
}

/// `q` copies the graphics state. With a dash array of a million elements, 4000
/// of them needed 16 GB.
#[test]
fn large_dash_arrays_are_not_copied() {
    let started = CpuTime::start();
    let content = format!(
        "[{}] 0 d {} 0 10 m 400 10 l S",
        "1 ".repeat(900_000),
        "q ".repeat(4_000)
    );
    let page = Pdf::page(content).render();
    assert_reports(&page.diagnostics, "invalid dash pattern");
    assert_eq!(pixel(&page, 200, 289)[0], pixel(&page, 201, 289)[0]);
    started.assert_below(10);
}

/// Names are part of the graphics state as well (the font).
#[test]
fn long_names_are_cut_off() {
    let content = format!(
        "/{} 9 Tf {} {BLUE_SQUARE}",
        "a".repeat(5_000_000),
        "q ".repeat(4_000)
    );
    let page = Pdf::page(content).render();
    assert_reports(&page.diagnostics, "name in the content stream is too long");
    assert_eq!(pixel(&page, 10, 290), BLUE);
}

/// `gs` costs as much as its dictionary has entries.
#[test]
fn large_graphics_state_dictionaries_are_limited() {
    let entries: String = (0..5_000).map(|i| format!("/Key{i} 1 ")).collect();
    let attributes =
        format!("/MediaBox [0 0 9 9] /Resources << /ExtGState << /G << {entries} >> >> >>");
    let file = Pdf::page_with(&attributes, "/G gs ".repeat(100)).build();
    let limits = Limits {
        max_operators: 100_000,
        ..Limits::default()
    };
    let renderer = with_limits(&file, limits).expect("test: parse");
    assert_limit(renderer.render_page(0, 72.0), "operators");
}

/// Each `<<` used to be read again as the start of the next dictionary.
#[test]
fn nested_dictionaries_are_read_once() {
    let started = CpuTime::start();
    let part = format!("<</a[{}", "1 ".repeat(200));
    let content = part.repeat(30_000);
    let page = Pdf::page(content).render();
    assert_reports(&page.diagnostics, "malformed dictionary");
    started.assert_below(20);
}

/// The declared size of each image leads to the same run of whitespace.
#[test]
fn whitespace_after_inline_images_is_not_searched_again() {
    let started = CpuTime::start();
    let mut content = "BI /W 1 /H 1500000 /BPC 8 /CS /G ID x\nEI\n".repeat(20_000);
    content.push_str(&" ".repeat(10_000_000));
    let page = Pdf::page(content).render();
    assert_eq!(page.diagnostics[0].count, 20_000);
    started.assert_below(20);
}

/// RunLengthDecode data for zero bytes (§7.4.5): a run of 128 takes two bytes
fn run_length_zeros(count: usize) -> Vec<u8> {
    [129, 0].repeat(count / 128)
}

/// An image of one pixel may have any amount of data.
#[test]
fn image_data_is_limited_for_all_images_together() {
    let names: Vec<String> = (0..100).map(|i| format!("/I{i}")).collect();
    // One object with several names would be decoded once.
    let resources: String = (0..100).map(|i| format!("/I{i} {} 0 R ", i + 5)).collect();
    let content: String = names.iter().map(|name| format!("{name} Do ")).collect();
    let mut pdf = Pdf::page_with(
        &format!("/MediaBox [0 0 9 9] /Resources << /XObject << {resources} >> >>"),
        content,
    );
    for i in 0..100 {
        pdf = pdf.stream(
            i + 5,
            "/Subtype /Image /Width 1 /Height 1 /BitsPerComponent 8 /ColorSpace /DeviceGray \
             /Filter /RunLengthDecode",
            run_length_zeros(1 << 20),
        );
    }
    let file = pdf.build();
    let limits = Limits {
        max_image_pixels: 1 << 20,
        ..Limits::default()
    };
    let renderer = with_limits(&file, limits).expect("test: parse");
    assert_limit(renderer.render_page(0, 72.0), "images of a page");
}

/// Objects that are references to one content stream are the same stream.
#[test]
fn aliases_of_a_content_stream_are_decoded_once() {
    const ALIASES: u32 = 2_000;
    let started = CpuTime::start();
    let contents: String = (0..ALIASES).map(|i| format!("{} 0 R ", i + 10)).collect();
    let mut pdf = Pdf::page_with("/MediaBox [0 0 9 9]", "")
        .object(
            3,
            format!("<< /Type /Page /MediaBox [0 0 9 9] /Contents [{contents}] >>"),
        )
        .stream(4, "/Filter /AHx", " ".repeat(2_000_000));
    for i in 0..ALIASES {
        pdf = pdf.append(i + 10, "4 0 R");
    }
    assert_eq!(pdf.render().diagnostics, []);
    started.assert_below(10);
}

/// Each of these fonts needs far more memory or time than its size in the file.
#[test]
fn fonts_of_a_page_are_limited_together() {
    let junk = "/Junk ".repeat(200_000);
    for font in [
        "/Subtype /Type1 /ToUnicode 6 0 R".to_string(),
        "/Subtype /Type0 /Encoding /Identity-H \
         /DescendantFonts [<< /Subtype /CIDFontType2 /W [0 65535 1] >>]"
            .to_string(),
        "/Subtype /Type1 /Encoding << /Differences 7 0 R >>".to_string(),
        "/Subtype /Type1 /BaseFont 8 0 R".to_string(),
    ] {
        let names: Vec<String> = (0..200).map(|i| format!("/F{i}")).collect();
        // One dictionary with several names would be loaded once.
        let fonts: String = names
            .iter()
            .map(|name| format!("{name} << /Type /Font {font} >> "))
            .collect();
        let content: String = names.iter().map(|name| format!("{name} 1 Tf ")).collect();
        let cmap = format!(
            "1 beginbfrange <0000> <FFFF> <{}> endbfrange",
            "0041".repeat(250)
        );
        let file = Pdf::page_with(
            &format!("/MediaBox [0 0 9 9] /Resources << /Font << {fonts} >> >>"),
            content,
        )
        .stream(6, "", cmap)
        .object(7, format!("[{junk}]"))
        .object(8, format!("/{}", "n".repeat(1_000_000)))
        .build();
        let limits = Limits {
            max_decoded_stream_bytes: 1 << 26,
            ..Limits::default()
        };
        let renderer = with_limits(&file, limits).expect("test: parse");
        assert_limit(renderer.render_page(0, 72.0), "fonts of a page");
        assert_limit(renderer.extract_text(0), "fonts of a page");
    }
}

/// The tables of a font are searched one after the other for each glyph.
#[test]
fn fonts_with_excessive_tables_are_refused() {
    const EXTRA: u16 = 1_000;
    let font = truetype_font(&[
        rectangle_glyph(0, 0, 100, 100),
        rectangle_glyph(0, 0, 500, 500),
    ]);
    let tables = u16::from_be_bytes([font[4], font[5]]);
    let directory_end = 12 + usize::from(tables) * 16;
    let mut out = font[..4].to_vec();
    out.extend_from_slice(&(tables + EXTRA).to_be_bytes());
    out.extend_from_slice(&font[6..12]);
    for record in font[12..directory_end].chunks_exact(16) {
        let offset = u32::from_be_bytes([record[8], record[9], record[10], record[11]]);
        out.extend_from_slice(&record[..8]);
        out.extend_from_slice(&(offset + u32::from(EXTRA) * 16).to_be_bytes());
        out.extend_from_slice(&record[12..]);
    }
    for _ in 0..EXTRA {
        out.extend_from_slice(b"zzzz\0\0\0\0\0\0\0\0\0\0\0\0");
    }
    out.extend_from_slice(&font[directory_end..]);

    let pdf = page_with_embedded_font("/DW 500", &[], "BT /F1 100 Tf <0001> Tj ET");
    let page = pdf.clone().stream(8, "", &font).render();
    assert_eq!(ink(&page), Some([0, 250, 50, 300]));
    let page = pdf.stream(8, "", out).render();
    assert_eq!(ink(&page), None);
    assert_reports(&page.diagnostics, "too many tables");
}

/// Glyphs outside of the page cost work as well.
#[test]
fn glyphs_beside_the_page_are_limited() {
    let mut glyphs = vec![
        rectangle_glyph(0, 0, 100, 100),
        rectangle_glyph(0, 0, 500, 500),
    ];
    glyphs.extend((1..16).map(|previous| composite_glyph(&[previous, previous])));
    let content = format!("BT /F1 10 Tf 99999 0 Td <{}> Tj ET", "0010".repeat(200));
    let file = page_with_embedded_font("/DW 0", &glyphs, &content).build();
    let limits = Limits {
        max_painted_pixels: 50_000_000,
        ..Limits::default()
    };
    let renderer = with_limits(&file, limits).expect("test: parse");
    assert_limit(renderer.render_page(0, 72.0), "repaints");
}

// ---------------------------------------------------------------------------
// Random damage
// ---------------------------------------------------------------------------

/// xorshift64*: a fixed sequence, so that a failure can be repeated
struct Random(u64);

impl Random {
    fn below(&mut self, bound: usize) -> usize {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        (self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as usize % bound
    }
}

fn exercise(file: &[u8]) {
    let limits = Limits {
        max_decoded_stream_bytes: 1 << 20,
        max_page_pixels: 200_000,
        max_image_pixels: 100_000,
        max_operators: 20_000,
        max_painted_pixels: 20_000_000,
        ..Limits::default()
    };
    if let Ok(renderer) = with_limits(file, limits) {
        for page in 0..renderer.page_count().min(3) {
            // Errors are fine here; panics, hangs and aborts are not.
            let _ = renderer.render_page(page, 72.0);
            let _ = renderer.extract_text(page);
        }
        let _ = renderer.extract_xmp_metadata();
    }
}

#[test]
fn damaged_documents_do_not_crash() {
    let glyphs = [
        rectangle_glyph(0, 0, 100, 100),
        rectangle_glyph(0, 0, 500, 500),
        composite_glyph(&[1, 1]),
    ];
    let content = "q 1 0 0 1 5 5 cm 0.5 g 10 10 50 50 re W n 0 0 99 99 re B Q \
        /Span << /ActualText (a) >> BDC BT /F1 20 Tf 10 20 Td [<0001> -200 <0002>] TJ ET EMC \
        [3 1] 0 d 0 0 m 10 20 30 40 50 60 c S 20 0 0 20 0 0 cm /Im Do";
    let sample =
        page_with_embedded_font("/W [1 [500] 2 9 600] /CIDToGIDMap 9 0 R", &glyphs, content)
            .object(
                3,
                "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /MediaBox [0 0 100 100] /Resources \
             << /Font << /F1 5 0 R >> /XObject << /Im 10 0 R >> >> >>",
            )
            .stream(9, "", [0, 0, 0, 1, 0, 2])
            .stream(
                10,
                "/Subtype /Image /Width 2 /Height 2 /ColorSpace /DeviceGray /BitsPerComponent 4",
                [1, 2],
            );
    let samples = [
        sample.build(),
        sample.build_with_xref_stream("/W [1 4 1] /Index [0 11]", |rows| rows.concat()),
    ];
    assert_damage_is_survived(&samples, 3000);
}

/// The same for a page with forms, a mask, gradients, a pattern, a CFF font and an annotation
#[test]
fn damaged_drawings_do_not_crash() {
    let program = cff_font(
        Some(&[2]),
        &[vec![14], rectangle_charstring(0, 0, 400, 700)],
        &[],
    );
    let form =
        "/Type /XObject /Subtype /Form /BBox [0 0 90 90] /Group << /S /Transparency /I true >>";
    let shading = "<< /ShadingType 3 /ColorSpace /DeviceRGB /Coords [50 50 0 50 50 40] \
        /Extend [true true] /Function << /FunctionType 3 /Domain [0 1] /Bounds [0.5] \
        /Encode [0 1 0 1] /Functions [13 0 R << /FunctionType 2 /Domain [0 1] /N 2 \
        /C0 [0 1 0] /C1 [1 0 0] >>] >> >>";
    let sample = page_with_cff_font(
        &program,
        "/M gs /F Do /Pattern cs /P scn 0 0 50 50 re f \
        /T scn BT /F1 20 Tf 10 20 Td <0002> Tj ET /S sh",
    )
    .object(
        3,
        "<< /Type /Page /Parent 2 0 R /Contents 4 0 R /MediaBox [0 0 100 100] /Resources \
             << /Font << /F1 5 0 R >> /XObject << /F 9 0 R >> /Shading << /S 10 0 R >> \
             /Pattern << /P << /PatternType 2 /Shading 10 0 R >> /T 11 0 R >> \
             /ExtGState << /M << /ca 0.5 /BM /Screen /SMask << /S /Luminosity /G 12 0 R >> >> >> \
             >> /Annots [<< /Rect [5 5 50 50] /AP << /N 9 0 R >> >>] >>",
    )
    .stream(9, form, "0 0 1 rg 9 9 70 70 re B")
    .object(10, shading)
    .stream(
        11,
        "/PatternType 1 /PaintType 1 /TilingType 1 /BBox [0 0 9 9] /XStep 9 /YStep 9 \
             /Matrix [1 0.2 0 1 0 0] /Resources << >>",
        "1 0 0 rg 0 0 5 5 re f",
    )
    .stream(12, form, "1 g 0 0 60 60 re f")
    .object(
        13,
        "<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >>",
    );
    assert_eq!(sample.render().diagnostics, []);
    assert_damage_is_survived(&[sample.build()], 500);
}

#[track_caller]
fn assert_damage_is_survived(samples: &[Vec<u8>], rounds: usize) {
    let fragments: [&[u8]; 14] = [
        b"<<",
        b">>",
        b"[",
        b"]",
        b"(",
        b")",
        b"-1",
        b"99999999999",
        b" 0 R",
        b"4 0 R",
        b"/",
        b"stream",
        b"\x00",
        b"2 0 R",
    ];
    let mut random = Random(0x5EED);
    for round in 0..rounds {
        let mut file = samples[round % samples.len()].clone();
        for _ in 0..=random.below(4) {
            let at = random.below(file.len());
            match random.below(4) {
                0 => file[at] = random.below(256) as u8,
                1 => {
                    let fragment = fragments[random.below(fragments.len())];
                    // Overwrite, so that the offsets stay valid
                    let end = (at + fragment.len()).min(file.len());
                    file[at..end].copy_from_slice(&fragment[..end - at]);
                }
                2 => {
                    let length = random.below(8).min(file.len() - at);
                    file.drain(at..at + length);
                }
                _ => file[at] = file[at].wrapping_add(1),
            }
            if file.is_empty() {
                break;
            }
        }
        exercise(&file);
    }
    for end in 0..samples[0].len() {
        exercise(&samples[0][..end]);
    }
}

/// Content streams of random bytes, with a preference for delimiters
#[test]
fn random_content_terminates() {
    let alphabet = b"()<>[]{}/%0123456789.-+ \n\\qQWnSfTjdBIDEMC'\"\xE9\x00";
    let mut random = Random(0xC0FFEE);
    for _ in 0..500 {
        let content: Vec<u8> = (0..random.below(400))
            .map(|_| alphabet[random.below(alphabet.len())])
            .collect();
        exercise(&Pdf::page(content).build());
    }
}

/// Each subroutine calls the next one twenty times.
#[test]
fn charstrings_that_grow_exponentially_are_refused() {
    let started = CpuTime::start();
    // The numbers of subroutines are given minus 107: one byte 139 + n - 107.
    let subrs: Vec<Vec<u8>> = (0..9u8)
        .map(|n| match n {
            8 => vec![11],
            _ => [[139 + n + 1 - 107, 29].repeat(20), vec![11]].concat(),
        })
        .collect();
    let program = cff_font(None, &[vec![14], vec![139 - 107, 29, 14]], &subrs);
    let one = page_with_cff_font(&program, "BT /F1 9 Tf <0001> Tj ET").render();
    assert_reports(&one.diagnostics, "a damaged glyph");
    let many = format!("BT /F1 9 Tf <{}> Tj ET", "0001".repeat(100_000));
    let limits = Limits {
        max_painted_pixels: 1_000_000_000,
        ..Limits::default()
    };
    let many = page_with_cff_font(&program, &many).build();
    let many = with_limits(&many, limits).expect("test: parse");
    assert_limit(many.render_page(0, 72.0), "");
    started.assert_below(60);
}

/// Forms, layers and cells use a limited amount of time and memory in total.
#[test]
fn forms_and_layers_are_limited() {
    // Each form paints the next one ten times.
    let started = CpuTime::start();
    let mut pdf = Pdf::page_with(
        "/MediaBox [0 0 100 100] /Resources << /XObject << /F 5 0 R >> >>",
        "/F Do",
    );
    for i in 0..20 {
        let dict = format!(
            "/Subtype /Form /BBox [0 0 100 100] /Group << /S /Transparency /I true >> \
             /Resources << /XObject << /F {} 0 R >> >>",
            i + 6
        );
        pdf = pdf.stream(i + 5, &dict, "/F Do ".repeat(10));
    }
    let limits = Limits {
        max_painted_pixels: 10_000_000,
        ..Limits::default()
    };
    let renderer = with_limits(&pdf.build(), limits).expect("test: parse");
    assert_limit(renderer.render_page(0, 72.0), "");

    // Deeper than allowed
    let mut deep = Pdf::page_with(
        "/MediaBox [0 0 9 9] /Resources << /XObject << /F 5 0 R >> >>",
        "/F Do",
    );
    for i in 0..40 {
        let next = i + 6;
        let resources = format!("/Resources << /XObject << /F {next} 0 R >> >>");
        let dict = format!("/Subtype /Form /BBox [0 0 9 9] {resources}");
        deep = deep.stream(i + 5, &dict, "/F Do");
    }
    assert_limit(
        deep.renderer().render_page(0, 72.0),
        "nested deeper than 32",
    );
    assert_limit(deep.renderer().extract_text(0), "nested deeper than 32");

    // Thirty layers as large as the page need more memory than twice the largest page.
    let mut layers = Pdf::page_with(
        "/MediaBox [0 0 1000 1000] /Resources << /XObject << /F 5 0 R >> >>",
        "/F Do",
    );
    for i in 0..30 {
        let dict = format!(
            "/Subtype /Form /BBox [0 0 1000 1000] /Group << /S /Transparency /I true >> \
             /Resources << /XObject << /F {} 0 R >> >>",
            i + 6
        );
        layers = layers.stream(i + 5, &dict, "/F Do");
    }
    let limits = Limits {
        max_page_pixels: 1_000_000,
        ..Limits::default()
    };
    let renderer = with_limits(&layers.build(), limits).expect("test: parse");
    assert_limit(renderer.render_page(0, 72.0), "too many pixels");
    started.assert_below(60);
}

/// Each pixel of a gradient is compared with all of its colours, and each use hands them over.
#[test]
fn gradients_with_many_colours_cost_more() {
    let gradient = |parts: usize, content: &str| {
        let list = |item: fn(usize, usize) -> String, first: usize| -> String {
            (first..parts).map(|i| item(i, parts)).collect()
        };
        let bounds = list(|i, parts| format!("{} ", i as f64 / parts as f64), 1);
        let encode = list(|_, _| "0 1 ".to_string(), 0);
        let functions = list(|_, _| "6 0 R ".to_string(), 0);
        let file = Pdf::page_with(
            "/MediaBox [0 0 100 100] /Resources << /Pattern << /P << /PatternType 2 \
             /Shading 5 0 R >> >> >>",
            format!("/Pattern cs /P scn {content}"),
        )
        .object(
            5,
            format!(
                "<< /ShadingType 2 /ColorSpace /DeviceRGB /Coords [0 0 100 0] \
                 /Extend [true true] /Function << /FunctionType 3 /Domain [0 1] \
                 /Bounds [{bounds}] /Encode [{encode}] /Functions [{functions}] >> >>"
            ),
        )
        .object(
            6,
            "<< /FunctionType 2 /Domain [0 1] /C0 [1 0 0] /C1 [0 0 1] /N 1 >>",
        )
        .build();
        let limits = Limits {
            max_painted_pixels: 1_000_000,
            ..Limits::default()
        };
        let renderer = with_limits(&file, limits).expect("test: parse");
        renderer.render_page(0, 72.0)
    };
    // 10 000 pixels, and then 100 places with hardly any
    for content in ["0 0 100 100 re f".to_string(), "0 0 1 1 re f ".repeat(100)] {
        let few = gradient(2, &content).expect("test: a gradient of four colours");
        assert_eq!(few.diagnostics, []);
        assert_limit(gradient(4000, &content), "repaints");
    }
}
