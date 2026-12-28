//! Proof that the harness reads PDF files correctly and notices mistakes.
//!
//! The PDF files are written by hand; every expected number below is worked out
//! from the operators and the AFM widths (in thousandths of the font size).

use crate::expect::{self, evaluate, Engine, Failure, Outcome};
use crate::runner::judge;
use crate::source::painted_words;
use crate::support::content::{interpret_page, Painted};
use crate::support::object::Document;
use crate::support::probe::{differences, overprinted, reading_order, Probe, Target, Word};
use crate::support::toml::{self, Value};

pub mod fixtures {
    /// Assemble a PDF from object bodies; object `n` is `objects[n - 1]` and
    /// object 1 is the catalog.
    pub fn file(objects: &[String]) -> Vec<u8> {
        let mut pdf = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, body) in objects.iter().enumerate() {
            offsets.push(pdf.len());
            pdf.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).into_bytes());
        }
        let xref = pdf.len();
        pdf.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).into_bytes());
        for offset in offsets {
            pdf.extend(format!("{offset:010} 00000 n \n").into_bytes());
        }
        pdf.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .into_bytes(),
        );
        pdf
    }

    pub fn stream(entries: &str, data: &str) -> String {
        format!(
            "<< {entries} /Length {} >>\nstream\n{data}\nendstream",
            data.len()
        )
    }

    pub fn standard_font(name: &str) -> String {
        format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>")
    }

    /// One page of 400 x 500pt. F1 is Helvetica, F2 Times-Bold, F3 a composite
    /// font that maps code 1 to "語" and code 2 to "fi".
    pub fn page(content: &str) -> Vec<u8> {
        page_with(content, "", &[])
    }

    /// `page` with extra page entries and extra objects, numbered from 11.
    pub fn page_with(content: &str, page_entries: &str, extra: &[String]) -> Vec<u8> {
        let to_unicode = "/CIDInit /ProcSet findresource begin\n12 dict begin\nbegincmap\n\
            1 begincodespacerange\n<0000> <FFFF>\nendcodespacerange\n\
            2 beginbfchar\n<0001> <8A9E>\n<0002> <00660069>\nendbfchar\n\
            2 beginbfrange\n<0010> <0012> <0041>\n<0020> <0021> [<0058> <0059>]\nendbfrange\n\
            endcmap\nend\nend";
        let mut objects = vec![
            "<< /Type /Catalog /Pages 2 0 R /Outlines 10 0 R /Names << /Dests << /Names \
             [(here) [3 0 R /XYZ 0 450 null]] >> >> >>"
                .to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 400 500] >>".to_string(),
            format!(
                "<< /Type /Page /Parent 2 0 R /Contents 4 0 R {page_entries} /Resources << /Font \
                 << /F1 5 0 R /F2 6 0 R /F3 7 0 R >> /XObject << /Fm0 11 0 R /Im0 12 0 R >> >> >>"
            ),
            stream("", content),
            standard_font("Helvetica"),
            standard_font("Times-Bold"),
            "<< /Type /Font /Subtype /Type0 /BaseFont /ABCDEF+Demo /Encoding /Identity-H \
             /DescendantFonts [8 0 R] /ToUnicode 9 0 R >>"
                .to_string(),
            "<< /Type /Font /Subtype /CIDFontType2 /BaseFont /ABCDEF+Demo /DW 500 \
             /W [1 [1000 600] 16 18 700] >>"
                .to_string(),
            stream("", to_unicode),
            "<< /Type /Outlines /Count 0 >>".to_string(),
        ];
        objects.extend_from_slice(extra);
        file(&objects)
    }

    /// Text placed through every positioning operator.
    pub fn text_operators() -> Vec<u8> {
        page(
            "BT /F1 10 Tf 50 450 Td (Alpha) Tj 0 -20 Td (Beta) Tj ET\n\
             BT /F1 10 Tf 1 0 0 1 200 450 Tm (Gamma) Tj 5 -12 TD (Delta) Tj T* (Eps) Tj ET\n\
             BT /F1 10 Tf 14 TL 50 380 Td (Zeta) Tj (Eta) ' 0 0 (Theta) \" ET\n\
             BT /F1 10 Tf 200 380 Td [(Io) -1000 (ta) 100 (x)] TJ ET\n\
             q 2 0 0 2 0 0 cm BT /F1 5 Tf 25 150 Td (Kappa) Tj ET Q\n\
             BT /F1 10 Tf 200 300 Td <4C616D62646120> Tj <4D75> Tj ET\n\
             q BT /F2 20 Tf 2 Tc 50 250 Td (NuXi) Tj ET Q\n\
             BT /F1 10 Tf 5 Tw 50 Tz 200 250 Td (Pi Rho) Tj ET",
        )
    }

    /// Text, left, right, baseline from the top and size.
    ///
    /// Widths used: Alpha = 667+222+556+556+556 = 2557, Beta = 667+556+278+556
    /// = 2057, Gamma = 778+556+833+833+556 = 3556, Delta = 722+556+222+278+556
    /// = 2334, Eps = 667+556+500 = 1723, Zeta = 611+556+278+556 = 2001, Eta =
    /// 667+278+556 = 1501, Theta = 611+556+556+278+556 = 2557, Io = 278+556 =
    /// 834, ta = 834, x = 500, Kappa = 667+556+556+556+556 = 2891, Lambda =
    /// 556+556+833+556+556+556 = 3613, Mu = 833+556 = 1389, Pi = 667+222 = 889,
    /// Rho = 722+556+556 = 1834, a space 278; Times-Bold N 722, u 556, X 722,
    /// i 278.
    pub const TEXT_OPERATOR_WORDS: [(&str, f64, f64, f64, f64); 16] = [
        ("Alpha", 50.0, 75.57, 50.0, 10.0),
        ("Beta", 50.0, 70.57, 70.0, 10.0),
        ("Gamma", 200.0, 235.56, 50.0, 10.0),
        // TD moves by (5, -12) from the line start and sets the leading to 12.
        ("Delta", 205.0, 228.34, 62.0, 10.0),
        ("Eps", 205.0, 222.23, 74.0, 10.0),
        // TL 14: ' and " each move down 14.
        ("Zeta", 50.0, 70.01, 120.0, 10.0),
        ("Eta", 50.0, 65.01, 134.0, 10.0),
        ("Theta", 50.0, 75.57, 148.0, 10.0),
        // -1000 opens a gap of one em; 100 closes up by a tenth.
        ("Io", 200.0, 208.34, 120.0, 10.0),
        ("tax", 218.34, 230.68, 120.0, 10.0),
        // Everything doubles: origin (50, 300), size 10.
        ("Kappa", 50.0, 78.91, 200.0, 10.0),
        // The hex string ends with a space of 2.78.
        ("Lambda", 200.0, 236.13, 200.0, 10.0),
        ("Mu", 238.91, 252.80, 200.0, 10.0),
        // 2pt of letter spacing after N, u and X: 45.56 + 6.
        ("NuXi", 50.0, 101.56, 250.0, 20.0),
        // Half width; the space advances (2.78 + 5) / 2 = 3.89.
        ("Pi", 200.0, 204.445, 250.0, 10.0),
        ("Rho", 208.335, 217.505, 250.0, 10.0),
    ];
}

fn probe(pdf: &[u8]) -> Probe {
    Probe::load(pdf).expect("test: readable PDF")
}

fn words(content: &str) -> Vec<Word> {
    probe(&fixtures::page(content)).pages.remove(0).words
}

fn texts(words: &[Word]) -> Vec<&str> {
    words.iter().map(|w| w.text.as_str()).collect()
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() < 0.006
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

#[test]
fn every_text_operator_places_its_words() {
    let page = probe(&fixtures::text_operators()).pages.remove(0);
    assert_eq!((page.width, page.height), (400.0, 500.0));
    for (word, (text, x0, x1, baseline, size)) in
        page.words.iter().zip(fixtures::TEXT_OPERATOR_WORDS)
    {
        assert_eq!(word.text, text);
        assert!(near(word.x0, x0), "{text}: left {} != {x0}", word.x0);
        assert!(near(word.x1, x1), "{text}: right {} != {x1}", word.x1);
        assert!(near(word.baseline, baseline), "{text}: {}", word.baseline);
        assert!(near(word.size, size), "{text}: size {}", word.size);
    }
    assert_eq!(page.words.len(), fixtures::TEXT_OPERATOR_WORDS.len());
    assert_eq!(page.words[13].font, "Times-Bold");
}

#[test]
fn composite_fonts_are_read_through_to_unicode() {
    // Codes 1, 2, 0x10, 0x12, 0x21 and 5, which has no mapping.
    let words = words("BT /F3 10 Tf 100 400 Td <000100020010001200210005> Tj ET");
    assert_eq!(texts(&words), ["語fiACY\u{FFFD}"]);
    // 1000 + 600 + 700 + 700 + 500 + 500 (the last two use /DW).
    assert!(near(words[0].x1, 140.0), "{:?}", words[0]);
    assert_eq!(words[0].font, "Demo", "the subset tag is removed");
}

#[test]
fn win_ansi_codes_and_string_escapes_are_decoded() {
    let words = words(r"BT /F1 10 Tf 10 400 Td (\200\226\374\(a\)\\ (n)est) Tj ET");
    assert_eq!(texts(&words), ["€–ü(a)\\", "(n)est"]);
}

#[test]
fn colour_follows_the_graphics_state() {
    let words = words(
        "q 1 0 0 rg BT /F1 10 Tf 10 400 Td (red) Tj ET Q BT /F1 10 Tf 10 380 Td (black) Tj ET \
         0.5 g BT /F1 10 Tf 10 360 Td (grey) Tj ET 0 1 1 0 k BT /F1 10 Tf 10 340 Td (cmyk) Tj ET \
         /DeviceRGB cs 0 0 1 sc BT /F1 10 Tf 10 320 Td (blue) Tj ET",
    );
    let fills: Vec<[f64; 3]> = words.iter().map(|w| w.fill).collect();
    assert_eq!(
        fills,
        [
            [1.0, 0.0, 0.0],
            [0.0; 3],
            [0.5; 3],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0]
        ]
    );
}

#[test]
fn text_state_survives_bt_but_not_q() {
    // Tc is part of the graphics state, so it leaks from one text object into
    // the next one (the defect pdf-05 depends on this being visible).
    let words = words(
        "BT /F1 10 Tf 3 Tc 10 400 Td (ii) Tj ET BT /F1 10 Tf 10 380 Td (ii) Tj ET \
         q 0 Tc BT /F1 10 Tf 10 360 Td (ii) Tj ET Q BT /F1 10 Tf 10 340 Td (ii) Tj ET",
    );
    let widths: Vec<f64> = words.iter().map(|w| w.x1 - w.x0).collect();
    for (width, expected) in widths.iter().zip([7.44, 7.44, 4.44, 7.44]) {
        assert!(near(*width, expected), "{widths:?}");
    }
}

#[test]
fn a_word_split_by_a_style_change_stays_one_word() {
    // "bo" is 11.12 wide, so "ld" at 21.12 continues it and "x" at 40 does not.
    let words = words(
        "BT /F1 10 Tf 10 400 Td (bo) Tj ET BT /F2 10 Tf 21.12 400 Td (ld) Tj ET \
         BT /F1 10 Tf 40 400 Td (x) Tj ET",
    );
    assert_eq!(texts(&words), ["bold", "x"]);
}

#[test]
fn dot_leaders_do_not_join_the_words_around_them() {
    let words = words("BT /F1 10 Tf 10 400 Td (One.....2 a.b..c ...) Tj ET");
    assert_eq!(texts(&words), ["One", ".....", "2", "a.b..c", "..."]);
    // "One" is 18.90 wide and every dot 2.78.
    assert!(near(words[2].x0, 10.0 + 18.90 + 13.90), "{:?}", words[2]);
}

#[test]
fn rotated_text_keeps_its_extent() {
    // 90 degrees counter-clockwise: the word runs up the page from (100, 200).
    let words = words("BT /F1 10 Tf 0 1 -1 0 100 200 Tm (Up on) Tj ET");
    assert_eq!(texts(&words), ["Up", "on"]);
    let up = &words[0];
    assert!(near(up.x0, 100.0) && near(up.baseline, 300.0), "{up:?}");
    // "Up" is 722 + 556 = 12.78 long; the glyphs stand to the left of x = 100.
    let expected = [93.5, 287.22, 101.0, 300.0];
    for (a, b) in up.ink.iter().zip(expected) {
        assert!(near(*a, b), "{:?}", up.ink);
    }
}

#[test]
fn rectangles_strokes_and_clips_are_recorded() {
    let pdf = fixtures::page(
        "0 1 0 rg 10 20 30 40 re f 1 0 0 RG 2 w 50 60 m 150 60 l S \
         q 2 0 0 2 0 0 cm 10 10 5 5 re S Q 0 0 m 10 0 l 5 9 l h f \
         q 0 0 100 100 re W n BT /F1 10 Tf 10 50 Td (in) Tj 0 100 Td (out) Tj ET Q",
    );
    let document = Document::load(&pdf).expect("test: load");
    let pages = document.pages().expect("test: pages");
    let painted = interpret_page(&document, 0, &pages[0]).expect("test: interpret");
    assert_eq!(
        painted[0],
        Painted::Rect {
            fill: [0.0, 1.0, 0.0],
            rect: [10.0, 20.0, 30.0, 40.0],
            opaque: true,
        }
    );
    assert_eq!(
        painted[1],
        Painted::Line {
            stroke: [1.0, 0.0, 0.0],
            from: (50.0, 60.0),
            to: (150.0, 60.0),
            width: 2.0
        }
    );
    // The stroked rectangle has four sides, scaled by two.
    assert!(matches!(
        painted[2],
        Painted::Line { from: (20.0, 20.0), to: (30.0, 20.0), width, .. } if width == 4.0
    ));
    assert!(
        matches!(painted[6], Painted::Shape { rect: [0.0, 0.0, w, h], .. }
        if w == 10.0 && h == 9.0)
    );
    let page = &probe(&pdf).pages[0];
    // 60 from the bottom of a 500pt page is 440 from the top.
    let rule = page.rules.iter().find(|r| r.at == 440.0).expect("rule");
    assert!(rule.horizontal && rule.from == 50.0 && rule.to == 150.0);
    assert_eq!(page.fills[0].1, [10.0, 440.0, 40.0, 480.0]);
    assert!(page.words[0].visible && !page.words[1].visible);
}

/// A border is one path with a hole if all sides are alike, and otherwise a trapezoid for
/// each side.
#[test]
fn the_sides_of_a_border_are_rules() {
    let page = &probe(&fixtures::page(
        "1 0 0 rg 10 20 100 50 re 12 22 96 46 re f*\n\
         0 0 1 rg 200 20 m 300 20 l 297 24 l 204 24 l h f",
    ))
    .pages[0];
    let rules: Vec<_> = page
        .rules
        .iter()
        .map(|r| (r.horizontal, r.at, r.from, r.to, r.width))
        .collect();
    // The page is 500pt high.
    let expected = [
        (true, 500.0 - 69.0, 10.0, 110.0, 2.0),
        (false, 109.0, 430.0, 480.0, 2.0),
        (true, 500.0 - 21.0, 10.0, 110.0, 2.0),
        (false, 11.0, 430.0, 480.0, 2.0),
        (true, 500.0 - 22.0, 200.0, 300.0, 4.0),
    ];
    assert_eq!(rules, expected);
    // Nothing is painted in the middle.
    assert_eq!(page.fills.len(), 4);
}

#[test]
fn form_and_image_objects_are_placed() {
    let form = fixtures::stream(
        "/Type /XObject /Subtype /Form /BBox [0 0 90 9] /Matrix [1 0 0 1 100 0]",
        "BT /F1 10 Tf 5 0 Td (Form) Tj ET",
    );
    let image = fixtures::stream("/Type /XObject /Subtype /Image /Width 1 /Height 1", "x");
    let pdf = fixtures::page_with(
        "q 1 0 0 1 20 300 cm /Fm0 Do Q q 60 0 0 40 50 100 cm /Im0 Do Q",
        "",
        &[form, image],
    );
    let page = probe(&pdf).pages.remove(0);
    let word = &page.words[0];
    assert!(
        near(word.x0, 125.0) && near(word.baseline, 200.0),
        "{word:?}"
    );
    assert_eq!(page.images, [[50.0, 360.0, 110.0, 400.0]]);
}

#[test]
fn links_destinations_and_bookmarks_are_resolved() {
    let link = |rest: &str| format!("<< /Type /Annot /Subtype /Link /Rect [30 90 10 80] {rest} >>");
    let mut pdf = fixtures::page_with(
        "",
        "/Annots [13 0 R 14 0 R 15 0 R 16 0 R]",
        &[
            "null".into(),
            "null".into(),
            link("/A << /S /URI /URI (http://example.com/\\(a\\)) >>"),
            link("/Dest (here)"),
            link("/A << /S /GoTo /D [3 0 R /FitH 100] >>"),
            link("/Dest (nowhere)"),
        ],
    );
    let page = probe(&pdf).pages.remove(0);
    assert_eq!(page.links[0].area, [10.0, 410.0, 30.0, 420.0]);
    let targets: Vec<Target> = page.links.into_iter().map(|l| l.target).collect();
    assert_eq!(
        targets,
        [
            Target::Uri("http://example.com/(a)".into()),
            Target::Page(0, Some(50.0)),
            Target::Page(0, Some(400.0)),
            Target::Dead("nowhere".into()),
        ]
    );

    let objects = [
        "<< /Type /Catalog /Pages 2 0 R /Outlines 5 0 R >>",
        "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 100 100] >>",
        "<< /Type /Page /Parent 2 0 R >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [10 10 60 90] >>",
        "<< /First 6 0 R /Last 8 0 R /Count 3 >>",
        "<< /Title (One) /Parent 5 0 R /Next 8 0 R /First 7 0 R /Last 7 0 R /Dest [3 0 R /Fit] >>",
        "<< /Title <FEFF7B2C4E8C> /Parent 6 0 R /Dest [4 0 R /XYZ 0 80 0] >>",
        "<< /Title (Three) /Parent 5 0 R >>",
    ]
    .map(String::from);
    pdf = fixtures::file(&objects);
    let result = probe(&pdf);
    // An own MediaBox beats the inherited one, and its origin is subtracted.
    assert_eq!(
        (result.pages[1].width, result.pages[1].height),
        (50.0, 80.0)
    );
    let outline: Vec<(usize, &str, Option<Target>)> = result
        .outline
        .iter()
        .map(|b| (b.level, b.title.as_str(), b.target.clone()))
        .collect();
    assert_eq!(
        outline,
        [
            (1, "One", Some(Target::Page(0, None))),
            (2, "第二", Some(Target::Page(1, Some(10.0)))),
            (1, "Three", None),
        ]
    );
}

#[test]
fn damaged_files_are_errors_not_empty_pages() {
    let good = fixtures::page("BT /F1 10 Tf 10 10 Td (x) Tj ET");
    let text = String::from_utf8(good).expect("test: ASCII fixture");
    let broken = |from: &str, to: &str| {
        assert!(text.contains(from), "test: {from:?} is in the fixture");
        Probe::load(text.replacen(from, to, 1).as_bytes())
            .expect_err(&format!("{from:?} -> {to:?} must be an error"))
    };
    // One extra byte moves every later object away from its xref offset.
    assert!(broken("%PDF-1.4\n", "%PDF-1.4\n%\n").contains("no cross-reference table"));
    assert!(broken("/Length 31", "/Length 30").contains("Length"));
    assert!(broken("(x) Tj", "(x) Tq").contains("unknown operator"));
    assert!(broken("/F1 10 Tf", "/F9 10 Tf").contains("not in the page"));
    assert!(broken("10 10 Td", "10 1a Td").contains("unknown operator"));
    let unbalanced = Probe::load(&fixtures::page("q")).expect_err("test: unbalanced q");
    assert!(unbalanced.contains("unbalanced q"), "{unbalanced}");
}

/// The zlib form, in hexadecimal, of `BT /F1 12 Tf 100 700 Td (Zip) Tj ET`,
/// written by zlib itself and not by the crate that decodes it here.
const COMPRESSED: &str =
    "78da730a51d0773354303452084953303430503007e29014058da8cc024d85902c05d710008ae50835>";

/// The object bodies of `page` with its content stream replaced.
fn page_objects(stream: String) -> Vec<String> {
    let page = fixtures::page("PLACEHOLDER");
    let text = String::from_utf8(page).expect("test: ASCII fixture");
    let mut objects: Vec<String> = text
        .split(" 0 obj\n")
        .skip(1)
        .map(|part| part.split("\nendobj").next().unwrap_or_default().into())
        .collect();
    objects[3] = stream;
    objects
}

fn page_with_stream(stream: String) -> Vec<u8> {
    fixtures::file(&page_objects(stream))
}

#[test]
fn compressed_content_is_read() {
    // The hex filter comes first, so the fixture stays ASCII.
    let entries = "/Filter [/ASCIIHexDecode /FlateDecode]";
    let pdf = page_with_stream(fixtures::stream(entries, COMPRESSED));
    let word = probe(&pdf).pages.remove(0).words.remove(0);
    // 700 from the bottom is above the top of the 500pt page. Z 611, i 222 and
    // p 556 are 16.668 wide at 12pt.
    assert_eq!((word.text.as_str(), word.size), ("Zip", 12.0));
    assert!(
        near(word.x0, 100.0) && near(word.x1, 116.668) && near(word.baseline, -200.0),
        "{word:?}"
    );
}

#[test]
fn damaged_or_unsupported_compression_is_an_error() {
    let error = |entries: &str, data: &str| {
        Probe::load(&page_with_stream(fixtures::stream(entries, data)))
            .expect_err("test: must be an error")
    };
    let filters = "/Filter [/ASCIIHexDecode /FlateDecode]";
    // Cut short, and with one changed digit in the checksum.
    let short = format!("{}>", &COMPRESSED[..40]);
    assert!(error(filters, &short).contains("FlateDecode"));
    let changed = COMPRESSED.replace("50835>", "50836>");
    assert_ne!(changed, COMPRESSED);
    assert!(error(filters, &changed).contains("FlateDecode"));
    // The parameters of the second filter stand second in the array.
    let predicted = format!("{filters} /DecodeParms [null << /Predictor 12 >>]");
    assert!(error(&predicted, COMPRESSED).contains("predictors"));
}

#[test]
fn hidden_text_counts_as_not_painted() {
    let visible = |content: &str| -> Vec<bool> {
        let words = words(content);
        assert_eq!(texts(&words), ["Text"], "{content}");
        words.iter().map(|w| w.visible).collect()
    };
    let text = "0 g BT /F1 10 Tf 50 400 Td (Text) Tj ET";
    // A background painted before the text does not hide it, one after it does.
    assert_eq!(visible(&format!("1 g 40 390 60 20 re f {text}")), [true]);
    assert_eq!(visible(&format!("{text} 1 g 40 390 60 20 re f")), [false]);
    // Hiding the last letter spoils the word: "Tex" is 16.67 wide.
    assert_eq!(visible(&format!("{text} 1 g 67 390 20 20 re f")), [false]);
    // Underline, line through and border do not hide anything.
    let lines = "50 398 20 1 re f 50 402.6 20 0.8 re f 49 390 0.5 20 re f";
    assert_eq!(visible(&format!("{text} {lines}")), [true]);
    // The clip ends inside the word.
    assert_eq!(visible(&format!("q 0 0 60 500 re W n {text} Q")), [false]);
    assert_eq!(visible(&format!("q 0 0 80 500 re W n {text} Q")), [true]);
}

#[test]
fn translucent_fills_do_not_hide_text() {
    let content = "BT /F1 10 Tf 50 400 Td (Text) Tj ET /Half gs 40 390 60 20 re f";
    let objects = page_objects(fixtures::stream("", content));
    let undefined = Probe::load(&fixtures::file(&objects)).expect_err("test: no /Half");
    assert!(undefined.contains("graphics state /Half"), "{undefined}");
    for (alpha, visible) in [("0.5", true), ("1", false)] {
        let mut objects = objects.clone();
        objects[2] = objects[2].replace(
            "/Resources <<",
            &format!("/Resources << /ExtGState << /Half << /ca {alpha} >> >>"),
        );
        let page = probe(&fixtures::file(&objects)).pages.remove(0);
        assert_eq!(page.words[0].visible, visible, "alpha {alpha}");
    }
}

#[test]
fn fills_and_rules_end_at_the_clip() {
    let content = "q 100 100 50 50 re W n 0 0 120 500 re f 0 0 10 10 re f \
                   0 110 m 400 110 l S 0 10 m 400 10 l S Q";
    let page = probe(&fixtures::page(content)).pages.remove(0);
    let areas: Vec<_> = page.fills.iter().map(|(_, area)| *area).collect();
    assert_eq!(areas, [[100.0, 350.0, 120.0, 400.0]]);
    let rules: Vec<_> = page.rules.iter().map(|r| (r.at, r.from, r.to)).collect();
    assert_eq!(rules, [(390.0, 100.0, 150.0)]);
}

#[test]
fn a_font_without_an_encoding_uses_curly_quotes() {
    let text = String::from_utf8(fixtures::page("BT /F1 10 Tf 10 400 Td (`a') Tj ET"))
        .expect("test: ASCII fixture");
    assert_eq!(texts(&probe(text.as_bytes()).pages[0].words), ["`a'"]);
    // Same length, so that the offsets stay right.
    let bare = text.replace("/Encoding /WinAnsiEncoding", "/Unknown  /WinAnsiEncoding");
    assert_ne!(bare, text);
    let page = probe(bare.as_bytes()).pages.remove(0);
    assert_eq!(texts(&page.words), ["\u{2018}a\u{2019}"]);
}

/// `AreaTree::diff` looks at the first page only and ignores geometry and style
/// (finding stream-v04); this comparison must not.
#[test]
fn differences_cover_every_page_position_and_style() {
    let two_pages = |second: &str| {
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R 4 0 R] /Count 2 /MediaBox [0 0 100 100] \
             /Resources << /Font << /F1 7 0 R /F2 8 0 R >> >> >>"
                .to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 5 0 R >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /Contents 6 0 R >>".to_string(),
            fixtures::stream("", "BT /F1 10 Tf 10 50 Td (one) Tj ET"),
            fixtures::stream("", second),
            fixtures::standard_font("Helvetica"),
            fixtures::standard_font("Times-Bold"),
        ];
        probe(&fixtures::file(&objects))
    };
    let base = "1 0 0 rg 5 5 20 8 re f BT /F1 10 Tf 10 50 Td (two) Tj ET 10 40 m 60 40 l S";
    let good = two_pages(base);
    assert_eq!(differences(&good, &two_pages(base), 0.01), [""; 0]);
    for (from, to, what) in [
        ("10 50 Td", "11 50 Td", "page 2, word"),
        ("10 50 Td", "10 49 Td", "page 2, word"),
        ("(two)", "(too)", "page 2, word"),
        ("/F1 10", "/F2 10", "page 2, word"),
        ("BT", "0 g BT", "page 2, word"),
        ("20 8 re", "20 9 re", "page 2, fill"),
        ("60 40 l", "61 40 l", "page 2, rule"),
        ("l S", "l n", "page 2, rule"),
    ] {
        let found = differences(&good, &two_pages(&base.replacen(from, to, 1)), 0.01);
        assert!(
            found.iter().any(|f| f.starts_with(what)),
            "{from} -> {to}: {found:?}"
        );
    }
    let one_page = probe(&fixtures::page("BT /F1 10 Tf 10 50 Td (one) Tj ET"));
    let found = differences(&good, &one_page, 0.01);
    assert!(found[0].starts_with("2 pages, 1 pages"), "{found:?}");
}

// ---------------------------------------------------------------------------
// Judging
// ---------------------------------------------------------------------------

/// A page that satisfies [`EXPECTATIONS`]; the mutations below spoil it.
const GOOD: &str = "BT /F2 20 Tf 50 450 Td (Title) Tj ET\n\
    BT /F1 10 Tf 50 400 Td (First line) Tj ET\n\
    1 0 0 rg BT /F1 10 Tf 50 380 Td (Second) Tj ET\n\
    0 0 1 rg 50 300 100 20 re f\n\
    50 200 m 350 200 l S\n\
    q 60 0 0 40 50 100 cm /Im0 Do Q\n";

const GOOD_FO: &str = "<fo:block>Title</fo:block><fo:block>First line</fo:block>\
    <fo:block>Second</fo:block>";

const EXPECTATIONS: &str = r##"
summary = "fixture"
[[check]]
kind = "page-count"
expect = 1
derivation = "x"
[[check]]
kind = "page-size"
width = 400
height = 500
derivation = "x"
[[check]]
kind = "words"
expect = "Title First line Second"
derivation = "x"
[[check]]
kind = "same-line"
expect = "First line"
derivation = "x"
[[check]]
kind = "anchor"
word = "First"
left = 50
baseline = 100
derivation = "x"
[[check]]
kind = "offset"
from = "First"
to = "Second"
dx = 0
dy = 20
derivation = "x"
[[check]]
kind = "style"
word = "Title"
font = "Times-Bold"
size = 20
derivation = "x"
[[check]]
kind = "style"
word = "Second"
colour = "#ff0000"
derivation = "x"
[[check]]
kind = "link"
word = "Second"
uri = "http://example.com/"
derivation = "x"
[[check]]
kind = "fill"
colour = "#0000ff"
area = [50, 180, 150, 200]
derivation = "x"
[[check]]
kind = "rule"
orientation = "horizontal"
at = 300
from = 50
to = 350
width = 1
derivation = "x"
[[check]]
kind = "image"
area = [50, 360, 110, 400]
derivation = "x"
[[check]]
kind = "absent"
word = "?"
derivation = "x"
[[check]]
kind = "inside"
left = 50
right = 350
derivation = "x"
"##;

fn good_page(content: &str, link: &str) -> Vec<u8> {
    fixtures::page_with(
        content,
        "/Annots [13 0 R]",
        &[
            "null".into(),
            fixtures::stream("/Type /XObject /Subtype /Image /Width 1 /Height 1", "x"),
            format!("<< /Type /Annot /Subtype /Link /Rect [50 378 90 390] {link} >>"),
        ],
    )
}

const GOOD_LINK: &str = "/A << /S /URI /URI (http://example.com/) >>";

/// Kinds of the checks that fail for the given page.
fn failing(content: &str, link: &str) -> Vec<String> {
    let checks = expect::parse(EXPECTATIONS)
        .expect("test: expectations")
        .checks;
    let converted = Probe::load(&good_page(content, link)).map_err(Failure::Unreadable);
    checks
        .iter()
        .filter(|c| evaluate(&c.kind, GOOD_FO, &converted) != Outcome::Pass)
        .map(|c| c.name.split('#').next().unwrap_or_default().to_string())
        .collect()
}

#[test]
fn the_unspoiled_page_passes_every_check() {
    assert_eq!(failing(GOOD, GOOD_LINK), Vec::<String>::new());
}

#[test]
fn every_mutation_is_detected_by_the_right_checks() {
    let mutations: &[(&str, &str, &str, &[&str])] = &[
        (
            "word shifted right by 1pt",
            "50 400 Td (First",
            "51 400 Td (First",
            &["anchor", "offset"],
        ),
        (
            "line shifted down by 1pt",
            "50 400 Td (First",
            "50 399 Td (First",
            &["anchor", "offset"],
        ),
        (
            "missing word",
            "(First line)",
            "(First)",
            &["recall", "words", "same-line"],
        ),
        (
            "misspelt word",
            "(Title)",
            "(Titel)",
            &["recall", "words", "style"],
        ),
        (
            "lost space",
            "(First line)",
            "(Firstline)",
            &["recall", "words", "same-line", "anchor", "offset"],
        ),
        (
            "extra word at the end of a line",
            "(First line)",
            "(First line more)",
            &["words", "same-line"],
        ),
        (
            "text below a later background",
            "50 300 100 20 re f",
            "50 300 100 20 re f 1 g 45 395 60 15 re f",
            &["recall", "words", "same-line", "anchor", "offset"],
        ),
        (
            "second word on its own line",
            "(First line) Tj",
            "(First) Tj 0 -10 Td (line) Tj",
            &["same-line"],
        ),
        (
            "swapped lines",
            "50 380 Td (Second",
            "50 420 Td (Second",
            &["words", "offset", "link"],
        ),
        ("wrong face", "/F2 20 Tf", "/F1 20 Tf", &["style"]),
        ("wrong size", "/F2 20 Tf", "/F2 19 Tf", &["style"]),
        ("lost colour", "1 0 0 rg BT", "BT", &["style"]),
        (
            "overprinted copy",
            "(Second) Tj",
            "(Second) Tj 0 0 Td (Second) Tj",
            &["overprint", "words", "offset", "style", "link"],
        ),
        (
            "text beyond the right margin",
            "50 450 Td (Title",
            "340 450 Td (Title",
            &["inside"],
        ),
        (
            "text off the page",
            "50 450 Td (Title",
            "50 495 Td (Title",
            &["on-page"],
        ),
        (
            "text hidden by its render mode",
            "50 400 Td (First",
            "3 Tr 50 400 Td (First",
            // Tr stays in force for the rest of the page.
            &[
                "recall",
                "words",
                "same-line",
                "anchor",
                "offset",
                "style",
                "link",
            ],
        ),
        ("lost background", "100 20 re f", "100 20 re n", &["fill"]),
        (
            "background too short",
            "100 20 re f",
            "90 20 re f",
            &["fill"],
        ),
        ("background colour", "0 0 1 rg", "0 0 0.9 rg", &["fill"]),
        ("lost rule", "350 200 l S", "350 200 l n", &["rule"]),
        ("rule too thick", "50 200 m", "2 w 50 200 m", &["rule"]),
        ("lost image", "/Im0 Do", "", &["image"]),
        (
            "replacement character",
            "/Im0 Do Q",
            "/Im0 Do Q BT /F1 10 Tf 50 50 Td (?) Tj ET",
            &["words", "absent"],
        ),
    ];
    for (name, from, to, expected) in mutations {
        assert_eq!(GOOD.matches(from).count(), 1, "test: {name}");
        assert_eq!(
            failing(&GOOD.replace(from, to), GOOD_LINK),
            *expected,
            "{name}"
        );
    }
    let dead = "/Dest (http://example.com/)";
    assert_eq!(failing(GOOD, dead), ["link"]);
}

#[test]
fn a_background_may_be_painted_in_pieces() {
    // `area` is 50..150 by 180..200 from the top, which is y 300..320.
    let halves = GOOD.replace("50 300 100 20 re f", "50 300 40 20 re f 90 300 60 20 re f");
    assert_eq!(failing(&halves, GOOD_LINK), Vec::<String>::new());
    let gap = GOOD.replace("50 300 100 20 re f", "50 300 40 20 re f 100 300 50 20 re f");
    assert_eq!(failing(&gap, GOOD_LINK), ["fill"]);
    let twice = GOOD.replace("50 300 100 20 re f", "50 300 90 20 re f 60 300 90 20 re f");
    assert_eq!(failing(&twice, GOOD_LINK), ["fill"]);
}

#[test]
fn unreadable_output_blocks_every_other_check() {
    let checks = expect::parse(EXPECTATIONS)
        .expect("test: expectations")
        .checks;
    let report = judge(
        "fixture",
        GOOD_FO,
        &checks,
        &Err(Failure::Rejected("bad colour".into())),
        Engine::Shipped,
    );
    assert_eq!(report.problems, 1, "{}", report.text);
    assert!(report
        .text
        .contains("FAIL output: FOP returned an error: bad colour"));
    assert!(report.text.contains("17 blocked"), "{}", report.text);
}

#[test]
fn a_mark_does_not_excuse_an_unreadable_file() {
    let marked = EXPECTATIONS.replacen(
        "[[check]]",
        "[output]\nknown_failure = [\"table-01\"]\n[[check]]",
        1,
    );
    let checks = expect::parse(&marked).expect("test: expectations").checks;
    let problems =
        |failure| judge("fixture", GOOD_FO, &checks, &Err(failure), Engine::Shipped).problems;
    assert_eq!(problems(Failure::Rejected("e".into())), 0);
    assert_eq!(problems(Failure::Unreadable("e".into())), 1);
}

#[test]
fn a_line_may_be_checked_by_its_beginning_only_on_request() {
    let line = |expect: &str, extra: &str| {
        let text = format!(
            "summary = \"s\"\n[[check]]\nkind = \"same-line\"\nexpect = \"{expect}\"\n{extra}\n\
             derivation = \"x\"\n"
        );
        let checks = expect::parse(&text).expect("test: expectations").checks;
        let pdf = fixtures::page("BT /F1 10 Tf 10 400 Td (a b c) Tj ET");
        evaluate(&checks[4].kind, "", &Ok(probe(&pdf))) == Outcome::Pass
    };
    assert!(line("a b c", ""));
    assert!(!line("a b", ""));
    assert!(line("a b", "begins = true"));
    assert!(!line("b c", "begins = true"));
    assert!(!line("a c", "begins = true"));
}

#[test]
fn known_failures_must_keep_failing() {
    let good: Result<Probe, Failure> =
        Probe::load(&good_page(GOOD, GOOD_LINK)).map_err(Failure::Unreadable);
    let judge_with = |old: &str, new: &str| {
        let text = EXPECTATIONS.replace(old, new);
        assert_ne!(text, EXPECTATIONS, "test: {old:?} is in the expectations");
        let checks = expect::parse(&text).expect("test: expectations").checks;
        judge("fixture", GOOD_FO, &checks, &good, Engine::Shipped)
    };
    let mark = "known_failure = [\"table-01\"]";
    // Marked as failing, but it passes.
    let report = judge_with("expect = 1\n", &format!("expect = 1\n{mark}\n"));
    assert_eq!(report.problems, 1);
    assert!(report.text.contains("UNEXPECTED PASS page-count#1"));
    assert!(report.text.contains("table-01"));
    // Marked as failing, and it fails.
    let report = judge_with("expect = 1\n", &format!("expect = 2\n{mark}\n"));
    assert_eq!(report.problems, 0, "{}", report.text);
    assert!(report.text.contains("known page-count#1"));
    // Fails without a mark.
    let report = judge_with("expect = 1\n", "expect = 2\n");
    assert_eq!(report.problems, 1);
    // The implicit checks can be marked as well.
    let report = judge_with(
        "[[check]]\nkind = \"page-count\"",
        &format!("[recall]\n{mark}\n[[check]]\nkind = \"page-count\""),
    );
    assert_eq!(report.problems, 1);
    assert!(report.text.contains("UNEXPECTED PASS recall"));
}

#[test]
fn adjacent_lines_do_not_count_as_overprinted() {
    // Solid setting: 10pt type on 10pt line height.
    let solid = words("BT /F1 10 Tf 10 400 Td (Apple) Tj 0 -10 Td (Apple) Tj ET");
    assert_eq!(overprinted(&solid).len(), 0);
    let tight = words("BT /F1 10 Tf 10 400 Td (Apple) Tj 0 -5 Td (Apple) Tj ET");
    assert_eq!(overprinted(&tight).len(), 1);
    let beside = words("BT /F1 10 Tf 10 400 Td (Apple) Tj 20 0 Td (Apple) Tj ET");
    assert_eq!(
        overprinted(&beside).len(),
        1,
        "25.56pt wide words, 20pt apart"
    );
}

#[test]
fn reading_order_ignores_painting_order() {
    let words = words(
        "BT /F1 10 Tf 90 300 Td (d) Tj ET BT /F1 10 Tf 50 300.2 Td (c) Tj ET \
         BT /F1 10 Tf 90 400 Td (b) Tj ET BT /F1 10 Tf 50 400 Td (a) Tj ET",
    );
    let order: Vec<&str> = reading_order(&words)
        .iter()
        .map(|w| w.text.as_str())
        .collect();
    assert_eq!(order, ["a", "b", "c", "d"]);
}

// ---------------------------------------------------------------------------
// Expectation files and FO sources
// ---------------------------------------------------------------------------

#[test]
fn malformed_expectation_files_are_rejected() {
    let error = |text: &str| expect::parse(text).expect_err("test: must be rejected");
    let head = "summary = \"s\"\n[[check]]\nkind = \"page-count\"\nexpect = 1\n";
    let whole = format!("{head}derivation = \"x\"\n");
    let checks = expect::parse(&whole).expect("test: valid").checks;
    assert_eq!(checks.len(), 5);
    assert!(error("[[check]]\nkind = \"page-count\"").contains("summary"));
    assert!(error("summary = \"s\"").contains("no [[check]]"));
    assert!(error(head).contains("derivation"));
    assert!(error(&whole.replace("page-count", "pages")).contains("unknown kind"));
    assert!(error(&format!("{whole}colour = \"#000000\"\n")).contains("unknown key"));
    assert!(error(&whole.replace("[[check]]", "[[chekc]]")).contains("unknown section"));
    assert!(error(&whole.replace("= 1", "= 1.5")).contains("whole number"));
    assert!(error(&format!("{whole}known_failure = []\n")).contains("at least one"));
    assert!(error(&format!("{whole}known_failure = [\"later\"]\n")).contains("finding id"));
    assert!(error(&format!("{whole}[overprint]\nmaximum = 3\n")).contains("derivation"));
}

#[test]
fn toml_subset_is_parsed_strictly() {
    let sections = toml::parse(
        "a = \"x # \\\"y\\\"\" # comment\nb = [1, -2.5,\n  3, ] \nc = \"\"\"\ntwo\nlines\"\"\"\n\
         [t]\nd = true\n[[r]]\n[[r]]\ne = \"é\"\n",
    )
    .expect("test: valid TOML");
    assert_eq!(sections[0].values["a"], Value::Text("x # \"y\"".into()));
    let numbers = [1.0, -2.5, 3.0].map(Value::Number).to_vec();
    assert_eq!(sections[0].values["b"], Value::Array(numbers));
    assert_eq!(sections[0].values["c"], Value::Text("two\nlines".into()));
    assert_eq!(sections[1].values["d"], Value::Bool(true));
    let names: Vec<(&str, usize)> = sections.iter().map(|s| (s.name.as_str(), s.line)).collect();
    assert_eq!(names, [("", 1), ("t", 7), ("r", 9), ("r", 10)]);
    for bad in [
        "a = 1\na = 2",
        "a = 1 b = 2",
        "a = 1979-05-27",
        "a = 'x'",
        "[t]\n[t]",
        "a = \"x",
        "a.b = 1",
        "a = [1 2]",
    ] {
        toml::parse(bad).expect_err(bad);
    }
}

#[test]
fn source_words_are_read_like_a_formatter_should() {
    let fo = "<?xml version=\"1.0\"?><!-- no > words --><fo:root><fo:layout-master-set>\
        <fo:simple-page-master master-name=\"a>b\"/></fo:layout-master-set>\
        <fo:title>no</fo:title><fo:block>Tom&amp;Jerry &#x41;&#66; un<fo:inline>brok</fo:inline>en\
        </fo:block><fo:block>next<![CDATA[ <raw> ]]><fo:marker><fo:block>no</fo:block></fo:marker>\
        a<fo:character character=\"&#x62;\"/>c x<!-- gap -->y .... <fo:leader/>\
        <fo:instream-foreign-object><svg><text>no</text></svg></fo:instream-foreign-object>end\
        </fo:block></fo:root>";
    assert_eq!(
        painted_words(fo).expect("test: words"),
        [
            "Tom&Jerry",
            "AB",
            "unbroken",
            "next",
            "<raw>",
            "abc",
            "xy",
            "end"
        ]
    );
}
