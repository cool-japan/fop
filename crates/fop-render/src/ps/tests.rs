use super::page::PsPage;
use super::*;
use crate::image_pixels::tests::png_file;
use crate::paint::{Frame, Shape};
use crate::sheet::{at, give, page, pages, picture, words, Sheet};
use fop_types::{Color, Length};

/// A page of 300 x 400 points with these objects, and the events
fn page_with(objects: &[String]) -> (String, Vec<String>) {
    let sheet = Sheet::of_objects((300.0, 400.0), &objects.concat());
    let renderer = PsRenderer::for_conversion(&sheet.conversion);
    let output = renderer.convert(&sheet.fo).expect("test: ps");
    let events = sheet.reported().into_iter();
    (output, events.map(|(id, _)| id).collect())
}

fn text(content: &str, y: f64, properties: &str) -> String {
    words([20.0, y], properties, content)
}

/// The commands of the only page.
fn commands(objects: &[String]) -> Vec<String> {
    let (output, _) = page_with(objects);
    let start = output.find("%%EndPageSetup\n").expect("test: page") + 15;
    let end = output.find("%%PageTrailer").expect("test: page end");
    output[start..end].lines().map(str::to_string).collect()
}

fn numbers(command: &str) -> Vec<f64> {
    command
        .split_whitespace()
        .filter_map(|token| token.parse().ok())
        .collect()
}

/// The commands that end with this operator.
fn with_operator<'a>(commands: &'a [String], operator: &str) -> Vec<&'a str> {
    commands
        .iter()
        .map(String::as_str)
        .filter(|c| c.split_whitespace().last() == Some(operator))
        .collect()
}

/// PDF and PostScript could have such colours, so the document gets a warning, once.
#[test]
fn colours_in_cmyk_are_reported() {
    let red = r#"color="cmyk(0, 1, 1, 0)""#;
    let sheet = Sheet::of_objects(
        (300.0, 400.0),
        &(text("a", 20.0, red) + &text("b", 40.0, red)),
    );
    let output = PsRenderer::for_conversion(&sheet.conversion).convert(&sheet.fo);
    output.expect("test: ps");
    let check = |sheet: &Sheet| {
        let reported = sheet.reported();
        assert_eq!(reported.len(), 1, "{reported:?}");
        assert_eq!(reported[0].0, "render.cmyk-as-rgb");
        assert!(
            reported[0].1.contains("\"cmyk(0, 1, 1, 0)\""),
            "{reported:?}"
        );
    };
    check(&sheet);
    let sheet = Sheet::of_objects((300.0, 400.0), &text("a", 20.0, red));
    let output = crate::pdf::PdfRenderer::for_conversion(&sheet.conversion).convert(&sheet.fo);
    output.expect("test: pdf");
    check(&sheet);
    let sheet = Sheet::of_objects((300.0, 400.0), &text("a", 20.0, red));
    let output = crate::svg::SvgRenderer::for_conversion(&sheet.conversion).convert(&sheet.fo);
    output.expect("test: svg");
    assert_eq!(sheet.reported(), Vec::new());
}

// ── Positions ────────────────────────────────────────────────────────────────

#[test]
fn text_is_measured_from_the_bottom_of_the_page() {
    let commands = commands(&[text("first", 20.0, ""), text("second", 32.0, "")]);
    let positions = with_operator(&commands, "M");
    // Helvetica 10pt in a line of 12pt has its baseline at 8.555.
    assert_eq!(numbers(positions[0]), [20.0, 371.445]);
    assert_eq!(numbers(positions[1]), [20.0, 359.445]);
}

#[test]
fn boxes_borders_and_clips_are_measured_from_the_bottom() {
    let properties = r##"background-color="#ff0000" overflow="hidden"
        border-top="4pt solid #0000ff" border-bottom="2pt solid #0000ff""##;
    let words = r#"<fo:block font="10pt Helvetica" line-height="60pt">x</fo:block>"#;
    // 100 x 50 with the borders, from (10, 30) on (XSL-FO 1.1, 7.6.2)
    let commands = commands(&[at([10.0, 34.0, 100.0, 44.0], properties, words)]);
    // XSL-FO 1.1, 7.21.2: what does not fit into the content rectangle is cut off.
    assert_eq!(
        with_operator(&commands, "rectclip"),
        ["gsave 10 322 100 44 rectclip"]
    );
    assert_eq!(
        with_operator(&commands, "frect"),
        [
            // The background fills the padding rectangle (XSL-FO 1.1, 4.2.3).
            "10 322 100 44 frect",
            // The thick border is at the top.
            "10 366 100 4 frect",
            "10 320 100 2 frect"
        ]
    );
    let colors = with_operator(&commands, "RGB");
    assert_eq!(colors[0], "1 0 0 RGB");
    assert!(colors[1..].contains(&"0 0 1 RGB"), "{colors:?}");
    let count = |command: &str| commands.iter().filter(|c| c.starts_with(command)).count();
    assert_eq!(count("gsave"), count("grestore"));
}

#[test]
fn a_rule_is_drawn_in_the_middle_of_its_area() {
    let sheet = Sheet::new(&[
        ("s", r#"rule-thickness="2pt" color="black""#),
        (
            "d",
            r#"rule-thickness="2pt" rule-style="dotted" color="black""#,
        ),
    ]);
    let commands = |id| {
        let renderer = PsRenderer::for_conversion(&sheet.conversion);
        let mut sink = renderer.stream(&sheet.fo, Vec::new()).expect("test: ps");
        let mut page = page(0, sheet.rule(id, [0.0, 105.0, 200.0, 2.0]));
        page.size = (300_000, 400_000);
        give(&mut sink, vec![page]).expect("test: ps");
        let output = sink.finish().expect("test: ps");
        let output = String::from_utf8(output).expect("test: ps");
        output.lines().map(str::to_string).collect::<Vec<String>>()
    };
    // From 105 to 107 below the top
    let solid = commands("s");
    assert_eq!(with_operator(&solid, "frect"), ["0 293 200 2 frect"]);
    let dotted = commands("d");
    let line = with_operator(&dotted, "stroke");
    let line = line.last().expect("test: a line");
    assert!(
        line.starts_with("2 setlinewidth 1 setlinecap [0 "),
        "{line}"
    );
    // The last of 51 dots with a distance of 3.96 is at 199. The line goes on for a quarter of
    // that, because a dot at its very end can get lost when a program rounds.
    assert!(line.contains(" [0 3.96] 0 setdash "), "{line}");
    assert!(line.ends_with("1 294 M 199.99 294 L stroke"), "{line}");
}

// ── Text ─────────────────────────────────────────────────────────────────────

#[test]
fn text_is_encoded_and_shown_in_the_font_of_the_document() {
    let commands = commands(&[
        text(
            "caf\u{e9} (1) \u{2014} \u{20ac}",
            0.0,
            r#"font-family="Times" font-weight="700""#,
        ),
        text("x", 12.0, r#"font-family="monospace" font-style="italic""#),
        text(
            "\u{141}",
            24.0,
            r#"font-family="Arial" font-weight="700" font-style="oblique""#,
        ),
    ]);
    assert_eq!(
        with_operator(&commands, "FN"),
        [
            "/Times-Bold-FopWinAnsi 10 FN",
            "/Courier-Oblique-FopWinAnsi 10 FN",
            "/Helvetica-BoldOblique-FopExtended 10 FN"
        ]
    );
    // CP1252 codes in octal: é 351, em dash 227, euro 200
    assert_eq!(
        with_operator(&commands, "SH")[0],
        r"(caf\351 \(1\) \227 \200) SH"
    );
}

#[test]
fn spacing_and_decoration_are_applied() {
    let properties = r##"font-family="Courier" letter-spacing="1pt" word-spacing="3pt"
        text-decoration="underline" color="#ff0000""##;
    let commands = commands(&[text("a b", 0.0, properties)]);
    // XSL-FO 1.1, 7.17.2: half of the space is on either side of a letter, and none at
    // the ends of the line. The space has the word spacing in place of it (7.17.8):
    // 6 + 0.5 + 1.5, 6 + 1.5 + 0.5, 6
    assert!(commands.contains(&"(a b) [8 8 6] xshow".to_string()));
    let line = numbers(with_operator(&commands, "frect")[0]);
    assert_eq!((line[0], line[2], line[3]), (20.0, 22.0, 0.5));
    let baseline = numbers(with_operator(&commands, "M")[0])[1];
    assert!(line[1] < baseline && line[1] > baseline - 2.0);
}

#[test]
fn dots_of_a_leader_are_shown() {
    // A block of 40pt that ends with the dots. Their distance is 2.78, the width of a dot, and
    // they are on a grid that begins at the block (XSL-FO 1.1, 7.22.1 and 7.22.6).
    let dots = r#"<fo:leader leader-pattern="dots" leader-length="100%"/>"#;
    let block = format!(r#"<fo:block font="10pt Helvetica" line-height="12pt">{dots}</fo:block>"#);
    let commands = commands(&[at([0.0, 0.0, 12.0, 12.0], "", &block)]);
    assert_eq!(with_operator(&commands, "SH"), ["(....) SH"]);
    let start = numbers(with_operator(&commands, "M")[0])[0];
    assert!((0.0..2.78).contains(&start), "{start}");
}

#[test]
fn characters_without_a_glyph_are_reported() {
    let (page, events) = page_with(&[text("日本 a 日", 0.0, "")]);
    let expected = ["fonts.glyph-missing", "fonts.glyph-missing"];
    assert_eq!(events, expected);
    assert!(page.contains("( a ) SH"));
    // The box is a frame: two rectangles that are filled by the rule "even-odd".
    assert_eq!(page.matches(" eofill\n").count(), 3);
}

#[test]
fn opacity_is_mixed_with_white() {
    let (output, events) = page_with(&[
        at(
            [0.0, 0.0, 10.0, 10.0],
            r#"background-color="black" opacity="0.25""#,
            "<fo:block/>",
        ),
        text("x", 20.0, ""),
    ]);
    assert_eq!(events, ["render.transparency-flattened"]);
    assert!(output.contains("0.75 0.75 0.75 RGB\n0 390 10 10 frect"));
    assert!(output.contains("0 0 0 RGB\n20 "), "not after the area");
}

#[test]
fn invisible_areas_do_not_cover_others() {
    let block = |properties| at([0.0, 0.0, 10.0, 10.0], properties, "<fo:block/>");
    let (page, events) = page_with(&[
        block(r##"background-color="#ff0000""##),
        block(r#"background-color="black" opacity="0""#),
        text("x", 0.0, r#"color="transparent""#),
        picture([0.0, 0.0, 9.0, 9.0], r#"opacity="0""#, &four_pixels()),
    ]);
    assert!(events.is_empty(), "{events:?}");
    // Only the red area is painted. White would hide it.
    assert_eq!(page.matches(" RGB\n").count(), 1);
    assert!(page.contains("1 0 0 RGB\n0 390 10 10 frect"));
    assert!(!page.contains(" SH\n") && !page.contains("/ImageData"));
}

/// PostScript stops with "undefinedresult" when text of no size is shown.
#[test]
fn text_and_images_without_size_are_left_out() {
    let commands = commands(&[
        text("nothing", 0.0, r#"font-size="0pt""#),
        picture([0.0, 0.0, 9.0, 0.0], "", &four_pixels()),
        text("something", 20.0, ""),
    ]);
    assert_eq!(with_operator(&commands, "SH"), ["(something) SH"]);
    assert_eq!(with_operator(&commands, "FN").len(), 1);
    assert!(with_operator(&commands, "scale").is_empty());
}

/// `setpagedevice` stops with "configurationerror" for such a size.
#[test]
fn a_page_without_size_is_an_error() {
    let sheet = Sheet::new(&[]);
    let renderer = PsRenderer::for_conversion(&sheet.conversion);
    let mut sink = renderer.stream(&sheet.fo, Vec::new()).expect("test: ps");
    let mut flat = page(1, Vec::new());
    flat.size = (300_000, 0);
    let pages = vec![page(0, Vec::new()), flat];
    let error = give(&mut sink, pages).expect_err("test: must fail");
    let error = error.to_string();
    assert!(
        error.contains("Page 2: a page of 300 x 0 points"),
        "{error}"
    );
}

// ── Structure ────────────────────────────────────────────────────────────────

/// The value of every structuring comment with this keyword.
fn comments<'a>(output: &'a str, keyword: &str) -> Vec<&'a str> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("%%")?.strip_prefix(keyword))
        .map(str::trim)
        .collect()
}

#[test]
fn an_empty_document_has_a_complete_frame() {
    let output = PsRenderer::new().convert(&pages(&[])).expect("test: ps");
    assert!(output.starts_with("%!PS-Adobe-3.0\n%%Creator: FOP (Rust)"));
    assert_eq!(comments(&output, "Pages:"), ["(atend)", "0"]);
    // It has to be said before anybody knows whether there are images, which need Level 3.
    assert_eq!(comments(&output, "LanguageLevel:"), ["3"]);
    assert!(output.ends_with("%%EOF\n"));
}

#[test]
fn structuring_comments_describe_the_pages() {
    let (long, short) = (841.89, 595.276);
    let document = pages(&[((short, long), ""), ((long, short), "")]);
    let output = PsRenderer::new().convert(&document).expect("test: ps");
    let (header, rest) = output.split_once("%%EndComments").expect("test: ps");
    let (pages, trailer) = rest.split_once("%%Trailer").expect("test: ps");
    // What is known only at the end is said there (DSC 3.0, "(atend)").
    for keyword in ["BoundingBox:", "HiResBoundingBox:", "Pages:"] {
        assert_eq!(comments(header, keyword), ["(atend)"]);
    }
    // DSC 3.0: no page may be cut off, so whole numbers are rounded up.
    assert_eq!(comments(trailer, "BoundingBox:"), ["0 0 842 842"]);
    assert_eq!(
        comments(trailer, "HiResBoundingBox:"),
        ["0 0 841.89 841.89"]
    );
    assert_eq!(
        comments(pages, "PageBoundingBox:"),
        ["0 0 596 842", "0 0 842 596"]
    );
    // DSC 3.0, 5.2: every kind of paper once, with a name that the pages use
    let media = ["w595.276h841.89", "w841.89h595.276"];
    assert_eq!(comments(header, "DocumentMedia:"), ["(atend)"]);
    assert_eq!(
        comments(trailer, "DocumentMedia:"),
        ["w595.276h841.89 595.276 841.89 0 () ()"]
    );
    assert_eq!(
        comments(trailer, "+ w841"),
        [".89h595.276 841.89 595.276 0 () ()"]
    );
    assert_eq!(comments(pages, "PageMedia:"), media);
    // Label and ordinal number
    assert_eq!(comments(pages, "Page:"), ["1 1", "2 2"]);
    assert_eq!(comments(trailer, "Pages:"), ["2"]);
    assert_eq!(
        comments(pages, "PageOrientation:"),
        ["Portrait", "Landscape"]
    );
    assert_eq!(comments(header, "DocumentData:"), ["Clean7Bit"]);
    assert!(output.contains("<< /PageSize [595.276 841.89] >> setpagedevice"));
    assert!(output.contains("<< /PageSize [841.89 595.276] >> setpagedevice"));
    assert_eq!(output.matches("\nshowpage\n").count(), 2);
}

#[test]
fn only_fonts_that_are_used_are_requested() {
    let times = r#"font-family="Times""#;
    let (output, _) = page_with(&[text("x", 0.0, ""), text("y", 12.0, times)]);
    assert!(output.is_ascii());
    assert!(output.lines().all(|line| line.len() <= 255));
    let (_, trailer) = output.split_once("%%Trailer").expect("test: ps");
    assert!(trailer.contains("%%DocumentNeededResources: font Helvetica\n%%+ font Times-Roman\n"));
    assert!(trailer.contains(
        "%%DocumentSuppliedResources: procset FopProcs 1.0 0\n%%+ encoding FopWinAnsi\n"
    ));
    assert_eq!(
        comments(&output, "IncludeResource:"),
        ["font Helvetica", "font Times-Roman"]
    );
    assert!(output.contains("/Times-Roman-FopWinAnsi /Times-Roman FopWinAnsi RE"));
    assert_eq!(
        comments(&output, "BeginResource:").len(),
        comments(&output, "EndResource").len()
    );
}

// ── Images ───────────────────────────────────────────────────────────────────

/// A PNG file with a red and a green pixel above a blue and a white one.
fn four_pixels() -> Vec<u8> {
    let rows = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
    png_file(
        (2, 2),
        oxiarc_png::ColorType::Rgb,
        oxiarc_png::BitDepth::Eight,
        None,
        &rows,
    )
}

#[test]
fn an_image_fills_its_area() {
    let (output, _) = page_with(&[picture([10.0, 20.0, 72.0, 36.0], "", &four_pixels())]);
    // 400 - 20 - 36 = 344
    assert!(output.contains("gsave 10 344 translate 72 36 scale\n/DeviceRGB setcolorspace"));
    assert!(output.contains("/ImageMatrix [2 0 0 -2 0 2]"));
    assert_eq!(comments(&output, "LanguageLevel:").last(), Some(&"3"));
}

#[test]
fn a_translucent_image_is_mixed_with_white() {
    let image = picture([0.0, 0.0, 9.0, 9.0], r#"opacity="0.25""#, &four_pixels());
    let (output, events) = page_with(&[image]);
    assert_eq!(events, ["render.transparency-flattened"]);
    // The smallest sample, black, becomes 1 - 0.25.
    assert!(output.contains("/Decode [0.75 1 0.75 1 0.75 1]"));
}

#[test]
fn a_broken_image_does_not_stop_the_document() {
    let broken = picture([0.0, 0.0, 9.0, 9.0], "", b"GIF89a");
    let commands = commands(&[broken, text("after", 20.0, "")]);
    assert_eq!(with_operator(&commands, "SH"), ["(after) SH"]);
    assert!(with_operator(&commands, "scale").is_empty());
}

// ── PsPage ───────────────────────────────────────────────────────────────────

#[test]
fn a_page_saves_and_restores_the_graphics_state() {
    let page = PsPage::new(Length::from_pt(10.0), Length::from_pt(10.0));
    assert_eq!(page.to_string(), "gsave\ngrestore\n");
}

#[test]
fn a_page_paints_shapes() {
    let mut page = PsPage::new(Length::from_pt(100.0), Length::from_pt(100.0));
    let frame = Frame::new(10.0, 20.0, 30.0, 40.0);
    page.add_shape(&Shape::Rectangle {
        frame,
        color: Color::GREEN,
    });
    assert_eq!(page.commands, ["0 1 0 RGB", "10 40 30 40 frect"]);
}

// ── Ghostscript ──────────────────────────────────────────────────────────────

/// The first page as Ghostscript shows it at 72 dpi: width, height and RGB
/// samples. `None` if Ghostscript is not installed.
pub(super) fn ghostscript(name: &str, program: &str) -> Option<(usize, usize, Vec<u8>)> {
    let directory = std::env::temp_dir();
    let input = directory.join(format!("fop-{name}-{}.ps", std::process::id()));
    std::fs::write(&input, program).expect("test: write");
    let result = std::process::Command::new("gs")
        .args(["-q", "-dSAFER", "-dBATCH", "-dNOPAUSE", "-r72"])
        .args(["-sDEVICE=ppmraw", "-sstdout=%stderr", "-sOutputFile=-"])
        .arg(&input)
        .output();
    std::fs::remove_file(&input).expect("test: remove");
    let Ok(output) = result else {
        println!("SKIPPED: Ghostscript is not installed");
        return None;
    };
    let messages = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "Ghostscript: {messages}");
    assert!(!messages.contains("Error"), "Ghostscript: {messages}");
    // "P6", a comment, width and height, 255
    let mut lines = output.stdout.splitn(5, |byte| *byte == b'\n');
    let size = String::from_utf8_lossy(lines.nth(2).expect("test: size")).into_owned();
    let size: Vec<usize> = size
        .split(' ')
        .map(|n| n.parse().expect("test: n"))
        .collect();
    let samples = lines.nth(1).expect("test: samples").to_vec();
    Some((size[0], size[1], samples))
}

#[test]
fn ghostscript_shows_everything_in_its_place() {
    let block = at(
        [100.0, 50.0, 60.0, 30.0],
        r##"background-color="#ffff00""##,
        "<fo:block/>",
    );
    // Letters from both encoding vectors, in a line of 24pt
    let words = text(
        "ÉŁÓŹ",
        200.0,
        r##"font="bold 20pt Times" line-height="24pt" color="#0000ff""##,
    );
    let image = picture([20.0, 300.0, 40.0, 60.0], "", &four_pixels());
    // 90 x 60 with its borders, from (100, 300) on
    let dotted = at(
        [106.0, 306.0, 78.0, 48.0],
        r#"border="6pt black" border-top-style="dotted" border-right-style="dashed"
            border-bottom-style="double" border-left-style="solid""#,
        "<fo:block/>",
    );
    // The commands after the image prove that its data was skipped.
    let (program, _) = page_with(&[block, words, image, dotted]);
    let Some((width, height, samples)) = ghostscript("positions", &program) else {
        return;
    };
    assert_eq!((width, height), (300, 400));
    let pixel = |x: usize, y: usize| {
        let i = (y * width + x) * 3;
        [samples[i], samples[i + 1], samples[i + 2]]
    };
    assert_eq!(pixel(130, 65), [255, 255, 0]);
    assert_eq!(pixel(130, 48), [255; 3]);
    assert_eq!(pixel(130, 82), [255; 3]);
    // The first row of the image is at the top.
    assert_eq!(pixel(30, 315), [255, 0, 0]);
    assert_eq!(pixel(50, 315), [0, 255, 0]);
    assert_eq!(pixel(30, 345), [0, 0, 255]);
    // The dots at the top have gaps, the left side is solid.
    let dark = |x, y| pixel(x, y)[0] < 128;
    let top = (110..180).filter(|x| dark(*x, 303)).count();
    assert!((25..60).contains(&top), "{top}");
    assert!((310..350).all(|y| dark(103, y)));
    // Double: two lines with a gap
    let bottom: Vec<bool> = [354, 357, 359].map(|y| dark(150, y)).to_vec();
    assert_eq!(bottom, [true, false, true]);

    // Blue ink of the word: capitals of 13.5pt on the baseline at
    // 200 + (24 + 0.466 x 20) / 2 = 216.7, accents above them
    let blue = |x: usize, y: usize| pixel(x, y)[2] > pixel(x, y)[0].saturating_add(60);
    let rows: Vec<usize> = (0..height)
        .filter(|y| (0..width).any(|x| blue(x, *y) && !(290..370).contains(y)))
        .collect();
    let (first, last) = (rows[0], rows[rows.len() - 1]);
    assert!((196..204).contains(&first), "top of the accents: {first}");
    assert!((215..219).contains(&last), "baseline: {last}");
    // Widths of Times-Bold: E 667, O 778. Layout has no widths for L and Z with accents
    // and gives them 500 each, which they are fitted to: 2445, at 20pt 48.9. The Z has
    // 0.5pt of white space at its right side.
    let right = (0..width)
        .rev()
        .find(|x| (196..219).any(|y| blue(*x, y)))
        .expect("test: ink");
    assert!((66..70).contains(&right), "right end: {right}");
}

#[cfg(feature = "raster")]
#[test]
fn ghostscript_shows_inks_and_turned_pictures() {
    use crate::image_pixels::tests::jpeg::{cmyk_file, jpeg_file, two_blocks};
    use crate::image_pixels::tests::jpeg::{with_orientation, ycck_file};
    use oxiarc_jpeg::InputColor;

    let (cyan, black) = ([255, 0, 0, 0], [0, 0, 0, 255]);
    let gray = jpeg_file(&two_blocks(&[0], &[255]), InputColor::Luma, |_| {});
    let files = [
        cmyk_file(cyan, black, true),
        cmyk_file(cyan, black, false),
        with_orientation(&gray, 8),
        ycck_file(cyan, black),
    ];
    // Two rows: opaque, and with an opacity of a half
    let mut areas = Vec::new();
    for (index, file) in files.into_iter().enumerate() {
        for (y, opacity) in [(10.0, ""), (110.0, r#"opacity="0.5""#)] {
            let (column, row) = ((index % 3) as f64, (index / 3) as f64);
            let place = [10.0 + 90.0 * column, y + 200.0 * row, 80.0, 80.0];
            areas.push(picture(place, opacity, &file));
        }
    }
    let (program, _) = page_with(&areas);
    // Nothing is decoded and stored again.
    assert_eq!(program.matches("/DCTDecode filter").count(), 8);
    let Some((width, _, samples)) = ghostscript("inks", &program) else {
        return;
    };
    let pixel = |x: usize, y: usize| {
        let i = (y * width + x) * 3;
        [samples[i], samples[i + 1], samples[i + 2]]
    };
    for (left, top) in [(10, 0), (100, 0), (10, 200)] {
        let ([r, g, b], dark) = (pixel(left + 20, top + 50), pixel(left + 60, top + 50));
        assert!(r < 60 && g > 130 && b > 180, "{left}: {:?}", [r, g, b]);
        assert!(dark.iter().all(|&light| light < 60), "{left}: {dark:?}");
        let ([r, g, b], dark) = (pixel(left + 20, top + 150), pixel(left + 60, top + 150));
        assert!((90..190).contains(&r) && g > 180 && b > 210, "{left}");
        assert!(
            dark.iter().all(|light| (100..180).contains(light)),
            "{left}"
        );
    }
    // Orientation 8: the first pixel of a row is at the bottom.
    assert_eq!((pixel(230, 30), pixel(230, 70)), ([255; 3], [0; 3]));
    assert_eq!((pixel(195, 70), pixel(265, 70)), ([0; 3], [0; 3]));
}
