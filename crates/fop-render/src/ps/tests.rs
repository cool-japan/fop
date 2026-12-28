use super::*;
use crate::image_pixels::tests::png_file;
use crate::paint::{Frame, Shape};
use fop_layout::area::{BorderStyle, FontStyle, TextDecoration, TraitSet};
use fop_layout::{Area, AreaType};
use fop_types::{Color, Length, Rect};

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    Rect::new(
        Length::from_pt(x),
        Length::from_pt(y),
        Length::from_pt(width),
        Length::from_pt(height),
    )
}

/// A page of 300 x 400 points with these areas.
fn page_with(areas: Vec<Area>) -> AreaTree {
    let mut tree = AreaTree::new();
    let page = tree.add_area(Area::new(AreaType::Page, rect(0.0, 0.0, 300.0, 400.0)));
    for area in areas {
        let id = tree.add_area(area);
        tree.append_child(page, id).expect("test: append");
    }
    tree
}

fn helvetica(size: f64) -> TraitSet {
    TraitSet {
        font_family: Some("Helvetica".to_string()),
        font_size: Some(Length::from_pt(size)),
        ..TraitSet::default()
    }
}

fn text(content: &str, y: f64, traits: TraitSet) -> Area {
    Area::text(rect(20.0, y, 200.0, 12.0), content.to_string()).with_traits(traits)
}

/// The commands of the only page.
fn commands(areas: Vec<Area>) -> Vec<String> {
    let document = PsRenderer::new()
        .render(&page_with(areas))
        .expect("test: ps");
    let output = document.to_string();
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

// ── Positions ────────────────────────────────────────────────────────────────

#[test]
fn text_is_measured_from_the_bottom_of_the_page() {
    let commands = commands(vec![
        text("first", 20.0, helvetica(10.0)),
        text("second", 32.0, helvetica(10.0)),
    ]);
    let positions = with_operator(&commands, "M");
    // Helvetica 10pt in a line of 12pt has its baseline at 8.555.
    assert_eq!(numbers(positions[0]), [20.0, 371.445]);
    assert_eq!(numbers(positions[1]), [20.0, 359.445]);
}

#[test]
fn boxes_borders_and_clips_are_measured_from_the_bottom() {
    let mut area = Area::new(AreaType::Block, rect(10.0, 30.0, 100.0, 50.0));
    area.traits = TraitSet {
        background_color: Some(Color::RED),
        overflow: Some(fop_layout::layout::OverflowBehavior::Hidden),
        border_width: Some([4.0, 0.0, 2.0, 0.0].map(Length::from_pt)),
        border_color: Some([Color::BLUE; 4]),
        border_style: Some([BorderStyle::Solid; 4]),
        ..TraitSet::default()
    };
    let commands = commands(vec![area]);
    assert_eq!(
        with_operator(&commands, "rectclip"),
        ["gsave 10 320 100 50 rectclip"]
    );
    assert_eq!(
        with_operator(&commands, "frect"),
        [
            "10 320 100 50 frect",
            // The thick border is at the top.
            "10 366 100 4 frect",
            "10 320 100 2 frect"
        ]
    );
    assert_eq!(
        with_operator(&commands, "RGB"),
        ["1 0 0 RGB", "0 0 1 RGB", "0 0 1 RGB"]
    );
    let count = |command: &str| commands.iter().filter(|c| c.starts_with(command)).count();
    assert_eq!(count("gsave"), 2);
    assert_eq!(count("grestore"), 2);
}

#[test]
fn a_rule_is_drawn_in_the_middle_of_its_area() {
    let mut area = Area::new(AreaType::Inline, rect(0.0, 100.0, 200.0, 12.0));
    area.traits = TraitSet {
        is_leader: Some("rule".to_string()),
        rule_thickness: Some(Length::from_pt(2.0)),
        ..TraitSet::default()
    };
    // From 105 to 107 below the top
    assert_eq!(
        with_operator(&commands(vec![area.clone()]), "frect"),
        ["0 293 200 2 frect"]
    );
    area.traits.rule_style = Some("dotted".to_string());
    let commands = commands(vec![area]);
    let line = with_operator(&commands, "stroke")[0];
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
    let styled = |family: &str, weight, style| TraitSet {
        font_family: Some(family.to_string()),
        font_weight: Some(weight),
        font_style: Some(style),
        ..helvetica(10.0)
    };
    let commands = commands(vec![
        text(
            "caf\u{e9} (1) \u{2014} \u{20ac}",
            0.0,
            styled("Times", 700, FontStyle::Normal),
        ),
        text("x", 12.0, styled("monospace", 400, FontStyle::Italic)),
        text("\u{141}", 24.0, styled("Arial", 700, FontStyle::Oblique)),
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
    let traits = TraitSet {
        font_family: Some("Courier".to_string()),
        letter_spacing: Some(Length::from_pt(1.0)),
        word_spacing: Some(Length::from_pt(3.0)),
        text_decoration: Some(TextDecoration {
            underline: true,
            overline: false,
            line_through: false,
        }),
        color: Some(Color::RED),
        ..helvetica(10.0)
    };
    let commands = commands(vec![text("a b", 0.0, traits)]);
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
    let traits = TraitSet {
        is_leader: Some("dots".to_string()),
        ..helvetica(10.0)
    };
    let commands = commands(vec![text("....", 0.0, traits)]);
    // The dots share the 200pt of the area equally (XSL-FO 1.1, 7.22.5). The line
    // ends with the last one, which is 278/1000 wide.
    assert_eq!(
        with_operator(&commands, "xshow"),
        ["(....) [50 50 50 2.78] xshow"]
    );
}

#[test]
fn characters_without_a_glyph_are_reported() {
    let tree = page_with(vec![text("日本 a 日", 0.0, helvetica(10.0))]);
    let document = PsRenderer::new().render(&tree).expect("test: ps");
    assert_eq!(document.missing_characters(), "日本");
    let page = document.to_string();
    assert!(page.contains("( a ) SH"));
    // The box is a frame: two rectangles that are filled by the rule "even-odd".
    assert_eq!(page.matches(" eofill\n").count(), 3);
}

#[test]
fn opacity_is_mixed_with_white() {
    let mut area = Area::new(AreaType::Block, rect(0.0, 0.0, 10.0, 10.0));
    area.traits.background_color = Some(Color::BLACK);
    area.traits.opacity = Some(0.25);
    let after = text("x", 20.0, helvetica(10.0));
    let tree = page_with(vec![area, after]);
    let document = PsRenderer::new().render(&tree).expect("test: ps");
    assert!(document.has_transparency());
    let output = document.to_string();
    assert!(output.contains("0.75 0.75 0.75 RGB\n0 390 10 10 frect"));
    assert!(output.contains("0 0 0 RGB\n20 "), "not after the area");
}

#[test]
fn invisible_areas_do_not_cover_others() {
    let block = |opacity, color| {
        let mut area = Area::new(AreaType::Block, rect(0.0, 0.0, 10.0, 10.0));
        area.traits.background_color = Some(color);
        area.traits.opacity = opacity;
        area
    };
    let transparent = TraitSet {
        color: Some(Color::rgba(0, 0, 0, 0)),
        ..helvetica(10.0)
    };
    let mut image = Area::viewport_with_image(rect(0.0, 0.0, 9.0, 9.0), four_pixels());
    image.traits.opacity = Some(0.0);
    let tree = page_with(vec![
        block(None, Color::RED),
        block(Some(0.0), Color::BLACK),
        text("x", 0.0, transparent),
        image,
    ]);
    let document = PsRenderer::new().render(&tree).expect("test: ps");
    assert!(!document.has_transparency());
    let page = document.to_string();
    // Only the red area is painted. White would hide it.
    assert_eq!(page.matches(" RGB\n").count(), 1);
    assert!(page.contains("1 0 0 RGB\n0 390 10 10 frect"));
    assert!(!page.contains(" SH\n") && !page.contains("/ImageData"));
}

/// PostScript stops with "undefinedresult" when text of no size is shown.
#[test]
fn text_and_images_without_size_are_left_out() {
    let flat = Area::viewport_with_image(rect(0.0, 0.0, 9.0, 0.0), four_pixels());
    let commands = commands(vec![
        text("nothing", 0.0, helvetica(0.0)),
        flat,
        text("something", 20.0, helvetica(10.0)),
    ]);
    assert_eq!(with_operator(&commands, "SH"), ["(something) SH"]);
    assert_eq!(with_operator(&commands, "FN").len(), 1);
    assert!(with_operator(&commands, "scale").is_empty());
}

/// `setpagedevice` stops with "configurationerror" for such a size.
#[test]
fn a_page_without_size_is_an_error() {
    let mut tree = page_with(Vec::new());
    tree.add_area(Area::new(AreaType::Page, rect(0.0, 0.0, 300.0, 0.0)));
    let error = PsRenderer::new()
        .render_to_ps(&tree)
        .expect_err("test: must fail")
        .to_string();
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
    let output = PsDocument::new().to_string();
    assert!(output.starts_with("%!PS-Adobe-3.0\n%%Creator: FOP (Rust)"));
    assert_eq!(comments(&output, "Pages:"), ["0"]);
    assert_eq!(comments(&output, "LanguageLevel:"), ["2"]);
    assert!(output.ends_with("%%Trailer\n%%EOF\n"));
    assert_eq!(output, PsDocument::default().to_string());
}

#[test]
fn structuring_comments_describe_the_pages() {
    let mut document = PsDocument::new();
    let a4 = (Length::from_mm(210.0), Length::from_mm(297.0));
    document.add_page(PsPage::new(a4.0, a4.1));
    document.add_page(PsPage::new(a4.1, a4.0));
    let output = document.to_string();
    // DSC 3.0: no page may be cut off, so whole numbers are rounded up.
    assert_eq!(comments(&output, "BoundingBox:"), ["0 0 842 842"]);
    assert_eq!(
        comments(&output, "HiResBoundingBox:"),
        ["0 0 841.89 841.89"]
    );
    assert_eq!(
        comments(&output, "PageBoundingBox:"),
        ["0 0 596 842", "0 0 842 596"]
    );
    // Label and ordinal number
    assert_eq!(comments(&output, "Page:"), ["1 1", "2 2"]);
    assert_eq!(comments(&output, "Pages:"), ["2"]);
    assert_eq!(
        comments(&output, "PageOrientation:"),
        ["Portrait", "Landscape"]
    );
    assert_eq!(
        comments(&output, "DocumentMedia:"),
        ["595.276x841.89 595.276 841.89 0 () ()"]
    );
    assert_eq!(comments(&output, "DocumentData:"), ["Clean7Bit"]);
    assert!(output.contains("<< /PageSize [595.276 841.89] >> setpagedevice"));
    assert!(output.contains("<< /PageSize [841.89 595.276] >> setpagedevice"));
    assert_eq!(output.matches("\nshowpage\n").count(), 2);
}

#[test]
fn only_fonts_that_are_used_are_requested() {
    let times = TraitSet {
        font_family: Some("Times".to_string()),
        ..helvetica(10.0)
    };
    let tree = page_with(vec![
        text("x", 0.0, helvetica(10.0)),
        text("y", 12.0, times),
    ]);
    let output = PsRenderer::new().render_to_ps(&tree).expect("test: ps");
    assert!(output.is_ascii());
    assert!(output.lines().all(|line| line.len() <= 255));
    assert!(output.contains(
        "%%DocumentNeededResources: font Helvetica\n%%+ font Times-Roman\n\
         %%DocumentSuppliedResources: procset FopProcs 1.0 0\n%%+ encoding FopWinAnsi\n"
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
    let image = Area::viewport_with_image(rect(10.0, 20.0, 72.0, 36.0), four_pixels());
    let output = PsRenderer::new()
        .render_to_ps(&page_with(vec![image]))
        .expect("test: ps");
    // 400 - 20 - 36 = 344
    assert!(output.contains("gsave 10 344 translate 72 36 scale\n/DeviceRGB setcolorspace"));
    assert!(output.contains("/ImageMatrix [2 0 0 -2 0 2]"));
    assert_eq!(comments(&output, "LanguageLevel:"), ["3"]);
}

#[test]
fn a_translucent_image_is_mixed_with_white() {
    let mut image = Area::viewport_with_image(rect(0.0, 0.0, 9.0, 9.0), four_pixels());
    image.traits.opacity = Some(0.25);
    let document = PsRenderer::new()
        .render(&page_with(vec![image]))
        .expect("test: ps");
    assert!(document.has_transparency());
    // The smallest sample, black, becomes 1 - 0.25.
    assert!(document
        .to_string()
        .contains("/Decode [0.75 1 0.75 1 0.75 1]"));
}

#[test]
fn a_broken_image_does_not_stop_the_document() {
    let broken = Area::viewport_with_image(rect(0.0, 0.0, 9.0, 9.0), b"GIF89a".to_vec());
    let commands = commands(vec![broken, text("after", 20.0, helvetica(10.0))]);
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
fn a_page_paints_shapes_without_an_area_tree() {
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
    let mut block = Area::new(AreaType::Block, rect(100.0, 50.0, 60.0, 30.0));
    block.traits.background_color = Some(Color::rgb(255, 255, 0));
    let bold = TraitSet {
        font_family: Some("Times".to_string()),
        font_weight: Some(700),
        color: Some(Color::rgb(0, 0, 255)),
        ..helvetica(20.0)
    };
    // Letters from both encoding vectors
    let words = Area::text(rect(20.0, 200.0, 200.0, 24.0), "ÉŁÓŹ".to_string()).with_traits(bold);
    let jpeg_like = Area::viewport_with_image(rect(20.0, 300.0, 40.0, 60.0), four_pixels());
    let mut dotted = Area::new(AreaType::Block, rect(100.0, 300.0, 90.0, 60.0));
    dotted.traits.border_width = Some([Length::from_pt(6.0); 4]);
    dotted.traits.border_color = Some([Color::BLACK; 4]);
    dotted.traits.border_style = Some([
        BorderStyle::Dotted,
        BorderStyle::Dashed,
        BorderStyle::Double,
        BorderStyle::Solid,
    ]);
    // The commands after the image prove that its data was skipped.
    let program = PsRenderer::new()
        .render_to_ps(&page_with(vec![block, words, jpeg_like, dotted]))
        .expect("test: ps");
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
        for (y, opacity) in [(10.0, None), (110.0, Some(0.5))] {
            let (column, row) = ((index % 3) as f64, (index / 3) as f64);
            let frame = rect(10.0 + 90.0 * column, y + 200.0 * row, 80.0, 80.0);
            let mut area = Area::viewport_with_image(frame, file.clone());
            area.traits.opacity = opacity;
            areas.push(area);
        }
    }
    let program = PsRenderer::new()
        .render_to_ps(&page_with(areas))
        .expect("test: ps");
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
