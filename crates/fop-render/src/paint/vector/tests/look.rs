//! The colours of an image with everything in it, at points whose colours were worked out by
//! hand, as they are in PNG files and as Poppler and Ghostscript show the other formats

use super::{page, raster_of, PageSink, PdfDocument, PdfRenderer};
use super::{pdf, ps, raster, svg, svg_page};
use crate::sheet::{png, Sheet};
use crate::svg::base64_encode;
use std::process::Command;

type Rgb = [u8; 3];

/// The page
const GRAY: Rgb = [238; 3];
const RED: Rgb = [255, 0, 0];
const LIME: Rgb = [0, 255, 0];
const BLUE: Rgb = [0, 0, 255];
const BLACK: Rgb = [0; 3];
const PURPLE: Rgb = [128, 0, 128];

/// How far a colour can be from the expected one: a gradient changes by up to 25 in a pixel.
const NEAR: u8 = 30;

/// What is there, the place in points, the colour, and that in PostScript where it is
/// another one: colours are mixed with white there and not with the gray below
type Point = (&'static str, (f64, f64), Rgb, Option<Rgb>);

const POINTS: &[Point] = &[
    ("a line of three colours", (15.0, 12.0), LIME, None),
    ("a quarter of it", (10.0, 12.0), [128, 128, 0], None),
    (
        "half of red",
        (40.0, 12.0),
        [247, 119, 119],
        Some([255, 128, 128]),
    ),
    // From the focus (56.4, 8.4) the circles reach 5.09 + 9 beyond the centre (60, 12).
    (
        "half of a round gradient",
        (61.38, 13.38),
        [192, 128, 192],
        None,
    ),
    // The line has the direction (5, 3) and a length of 34 in squares: (6 * 5 + 10 * 3) / 34
    // is 1.765, and 0.235 after it has turned.
    ("a reflected gradient", (76.0, 10.0), [60, 51, 98], None),
    // The circles are 3 apart, and this is 4.5 from the centre.
    ("a repeated gradient", (109.5, 12.0), [128, 192, 192], None),
    // In the pattern this is (121.5, -58.5), so (1.5, 1.5) in a cell
    (
        "a square of a turned pattern",
        (134.47, 10.09),
        [0, 128, 0],
        None,
    ),
    // (124.5, -55.5) and (124.5, -58.5)
    ("a circle of it", (135.57, 14.19), [255, 165, 0], None),
    ("between them", (137.07, 11.59), GRAY, None),
    ("a corner outside of a clip", (126.0, 3.0), GRAY, None),
    (
        "where two circles of a clip meet",
        (164.0, 12.0),
        BLUE,
        None,
    ),
    ("outside of both", (178.0, 12.0), GRAY, None),
    ("between the images of a pattern", (191.3, 5.0), GRAY, None),
    (
        "half of a mask",
        (15.0, 36.0),
        [119, 119, 247],
        Some([128, 128, 255]),
    ),
    ("the middle of a blurred square", (39.0, 36.0), RED, None),
    ("a round end", (53.7, 29.0), BLACK, None),
    ("behind it", (52.4, 29.0), GRAY, None),
    // Along the line are dashes up to 4, from 7 to 13 and so on.
    ("a dash", (96.56, 31.25), BLACK, None),
    ("a gap", (99.29, 33.44), GRAY, None),
    ("the next dash", (102.8, 36.25), BLACK, None),
    ("a stroke with a gradient", (145.0, 31.5), LIME, None),
    // A pointed corner would reach 26.1, and this one ends at 28.4.
    ("above a cut corner", (145.0, 27.4), GRAY, None),
    // Three times as wide as high
    (
        "the side of a stretched stroke",
        (163.0, 36.0),
        PURPLE,
        None,
    ),
    ("the end of it", (169.0, 36.0), GRAY, None),
    ("its upper side", (177.0, 30.5), PURPLE, None),
    ("below that", (177.0, 32.0), GRAY, None),
    (
        "a translucent group",
        (8.0, 52.0),
        [247, 119, 119],
        Some([255, 128, 128]),
    ),
    (
        "where it covers itself",
        (14.0, 57.0),
        [119, 119, 247],
        Some([128, 128, 255]),
    ),
    ("yellow times cyan", (39.0, 57.0), LIME, Some([0, 255, 255])),
    ("a picture", (55.8, 50.8), RED, None),
    ("a picture that is turned", (83.8, 49.0), RED, None),
    ("its other corner", (92.2, 67.0), [255, 255, 0], None),
    ("an arrow", (129.4, 52.4), RED, None),
];

/// Reads the pixels at 144 dpi: rows of 400.
type Pixels = Vec<Rgb>;

fn check(what: &str, pixels: &Pixels, is_ps: bool) {
    assert_eq!(pixels.len(), 400 * 200, "{what}");
    let mut wrong = Vec::new();
    for (name, (x, y), color, on_white) in POINTS {
        let expected = on_white.filter(|_| is_ps).unwrap_or(*color);
        let found = pixels[(y * 2.0) as usize * 400 + (x * 2.0) as usize];
        let is_near = |(a, b): (&u8, &u8)| a.abs_diff(*b) <= NEAR;
        if !found.iter().zip(&expected).all(is_near) {
            wrong.push(format!("{name}: {found:?} instead of {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{what}: {wrong:#?}");
}

fn of_png(file: &[u8]) -> Pixels {
    let decoder = oxiarc_png::Decoder::new(std::io::Cursor::new(file));
    let mut reader = decoder.read_info().expect("test: PNG");
    let channels = reader.info().color_type.samples();
    let mut samples = vec![0; 400 * 200 * channels];
    reader.next_frame(&mut samples).expect("test: pixels");
    let pixels = samples.chunks_exact(channels);
    pixels.map(|p| [p[0], p[1], p[2]]).collect()
}

/// What a program writes that gets a file and prints a PPM file. `None` without it
fn shown(file: &[u8], name: &str, program: &str, arguments: &[&str]) -> Option<Pixels> {
    let number = std::process::id();
    let path = std::env::temp_dir().join(format!("fop-vector-{number}-{name}"));
    std::fs::write(&path, file).expect("test: a temporary file");
    let output = Command::new(program).args(arguments).arg(&path).output();
    std::fs::remove_file(&path).expect("test: removed");
    let Ok(output) = output else {
        eprintln!("SKIPPED: {program} is not installed");
        return None;
    };
    assert!(output.status.success(), "{program}: {output:?}");
    let start = output.stdout.len().checked_sub(400 * 200 * 3);
    let start = start.expect("test: all pixels");
    let pixels = output.stdout[start..].chunks_exact(3);
    Some(pixels.map(|p| [p[0], p[1], p[2]]).collect())
}

const GHOSTSCRIPT: [&str; 7] = [
    "-q",
    "-dNOPAUSE",
    "-dBATCH",
    "-dSAFER",
    "-sDEVICE=ppmraw",
    "-r144",
    "-sOutputFile=-",
];

#[test]
fn everything_looks_the_same_in_all_formats() {
    let picture = [RED, LIME, BLUE, [255, 255, 0]];
    let picture = base64_encode(&png(2, &picture));
    let content = EVERYTHING.replace("PICTURE", &picture);
    let image = svg(
        r#"width="400" height="200" viewBox="0 0 200 100""#,
        &content,
    );
    let sheet = Sheet::new(&[]);
    let nodes = sheet.image(image, [0.0, 0.0, 200.0, 100.0]);
    check("PNG", &of_png(&raster(&sheet, nodes.clone(), 144)), false);

    // The SVG file is read again.
    let again = svg_page(&sheet, nodes.clone()).into_bytes();
    let other = Sheet::new(&[]);
    let again = other.image(again, [0.0, 0.0, 200.0, 100.0]);
    check("SVG", &of_png(&raster(&other, again, 144)), false);
    assert_eq!(other.reported(), []);

    let file = pdf(&sheet, nodes.clone());
    if let Some(pixels) = shown(&file, "poppler.pdf", "pdftoppm", &["-r", "144"]) {
        check("PDF with Poppler", &pixels, false);
    }
    if let Some(pixels) = shown(&file, "gs.pdf", "gs", &GHOSTSCRIPT) {
        check("PDF with Ghostscript", &pixels, false);
    }
    let file = ps(&sheet, nodes);
    if let Some(pixels) = shown(file.as_bytes(), "gs.ps", "gs", &GHOSTSCRIPT) {
        check("PostScript", &pixels, true);
    }
}

/// Text in an image that has to be drawn is not lost, and not drawn with a font that the
/// caller has not allowed: it is an error. Where a format has the standard fonts itself, it
/// is text.
#[test]
fn text_of_an_image_needs_a_font_where_it_is_drawn() {
    let filter = r#"<filter id="f"><feGaussianBlur stdDeviation="1"/></filter>"#;
    let clip = r#"<clipPath id="c"><text x="5" y="20">Shape</text></clipPath>"#;
    let sheet = Sheet::new(&[]);
    for (what, content, is_text_in_pdf) in [
        ("plain", r#"<text x="5" y="20">Word</text>"#.to_string(), true),
        ("gradient", r#"<linearGradient id="g"><stop offset="0" stop-color="red"/><stop offset="1"/></linearGradient><text x="5" y="20" fill="url(#g)">Word</text>"#.to_string(), true),
        ("clip", format!(r##"{clip}<rect width="90" height="40" clip-path="url(#c)"/>"##), true),
        ("filter", format!(r##"{filter}<text x="5" y="20" filter="url(#f)">Word</text>"##), false),
    ] {
        let image = svg(r#"width="100" height="50" font-family="Courier""#, &content);
        let nodes = sheet.image(image, [0.0, 0.0, 100.0, 50.0]);
        let error = raster_of(&sheet.conversion, &sheet, nodes.clone(), 72).err();
        let error = error.map(|error| error.to_string()).unwrap_or_default();
        assert!(error.starts_with("the font Courier has to be drawn"), "{what}: {error}");
        assert!(error.contains("Liberation Mono"), "{what}: {error}");

        let renderer = PdfRenderer::for_conversion(&sheet.conversion);
        let sink = renderer.stream(PdfDocument::new(), &sheet.fo, Vec::new());
        let mut sink = sink.expect("test: a file");
        let painted = sink.page(page(0, nodes));
        assert_eq!(painted.is_ok(), is_text_in_pdf, "{what}: {painted:?}");
    }
}

const EVERYTHING: &str = r##"
<defs>
<linearGradient id="l"><stop offset="0" stop-color="red"/><stop offset="0.5" stop-color="lime"/><stop offset="1" stop-color="blue"/></linearGradient>
<linearGradient id="t"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="red" stop-opacity="0"/></linearGradient>
<linearGradient id="r" gradientUnits="userSpaceOnUse" x1="70" y1="0" x2="75" y2="3" spreadMethod="reflect"><stop offset="0" stop-color="navy"/><stop offset="1" stop-color="gold"/></linearGradient>
<radialGradient id="c" fx="0.3" fy="0.3"><stop offset="0" stop-color="white"/><stop offset="1" stop-color="purple"/></radialGradient>
<radialGradient id="cr" r="0.15" spreadMethod="repeat"><stop offset="0" stop-color="white"/><stop offset="1" stop-color="teal"/></radialGradient>
<pattern id="p" width="6" height="6" patternUnits="userSpaceOnUse" patternTransform="rotate(30)"><rect width="3" height="3" fill="green"/><circle cx="4.5" cy="4.5" r="1.4" fill="orange"/></pattern>
<pattern id="pi" width="8" height="8" patternUnits="userSpaceOnUse"><image width="8" height="8" xlink:href="data:image/png;base64,PICTURE" transform="scale(0.8)"/></pattern>
<clipPath id="k"><circle cx="135" cy="12" r="10"/></clipPath>
<clipPath id="k2"><circle cx="160" cy="12" r="8"/><circle cx="168" cy="12" r="8" clip-rule="evenodd"/><text x="152" y="24" font-size="10">AB</text></clipPath>
<mask id="m"><rect x="0" y="0" width="200" height="100" fill="url(#mg)"/></mask>
<linearGradient id="mg" gradientUnits="userSpaceOnUse" x1="5" x2="25" y1="0" y2="0"><stop offset="0" stop-color="black"/><stop offset="1" stop-color="white"/></linearGradient>
<filter id="b" x="-0.5" y="-0.5" width="2" height="2"><feGaussianBlur stdDeviation="1.5"/></filter>
<marker id="mk" markerWidth="4" markerHeight="4" refX="2" refY="2" orient="auto"><path d="M0 0L4 2L0 4z" fill="red"/></marker>
</defs>
<rect x="0" y="0" width="200" height="100" fill="#eee"/>
<rect x="5" y="2" width="20" height="20" fill="url(#l)"/>
<rect x="30" y="2" width="20" height="20" fill="url(#t)" stroke="black" stroke-width="0.5"/>
<rect x="70" y="2" width="20" height="20" fill="url(#r)"/>
<circle cx="60" cy="12" r="9" fill="url(#c)"/>
<rect x="95" y="2" width="20" height="20" fill="url(#cr)"/>
<g clip-path="url(#k)"><rect x="120" y="0" width="30" height="24" fill="url(#p)"/></g>
<rect x="150" y="0" width="30" height="26" fill="blue" clip-path="url(#k2)"/>
<rect x="182" y="2" width="16" height="16" fill="url(#pi)"/>
<rect x="5" y="28" width="20" height="16" fill="blue" mask="url(#m)"/>
<rect x="32" y="30" width="14" height="12" fill="red" filter="url(#b)"/>
<path d="M55 30L70 42L85 30" fill="none" stroke="black" stroke-width="4" stroke-linejoin="round" stroke-linecap="round"/>
<path d="M95 30L110 42L125 30" fill="none" stroke="black" stroke-width="4" stroke-dasharray="6 3" stroke-dashoffset="2"/>
<path d="M135 42L145 30L155 42" fill="none" stroke="url(#l)" stroke-width="5" stroke-linejoin="bevel" stroke-linecap="square"/>
<g transform="translate(165 30) scale(3 1)"><rect width="8" height="12" fill="none" stroke="purple" stroke-width="2"/></g>
<g opacity="0.5"><rect x="5" y="50" width="12" height="12" fill="red"/><rect x="11" y="54" width="12" height="12" fill="blue"/></g>
<g><rect x="30" y="50" width="12" height="12" fill="yellow"/><rect x="36" y="54" width="12" height="12" fill="cyan" style="mix-blend-mode:multiply"/></g>
<image x="55" y="50" width="16" height="16" xlink:href="data:image/png;base64,PICTURE"/>
<image x="80" y="50" width="16" height="16" transform="rotate(20 88 58)" xlink:href="data:image/png;base64,PICTURE"/>
<path d="M100 52L115 62L130 52" fill="none" stroke="black" marker-end="url(#mk)" marker-mid="url(#mk)"/>
<text x="5" y="80" font-size="10" font-family="Helvetica">Plain Text</text>
<text x="60" y="85" font-size="10" font-family="Times" transform="rotate(-15 60 85)" fill="maroon" text-decoration="underline">Turned</text>
<text x="100" y="85" font-size="14" font-family="Helvetica" font-weight="bold" fill="none" stroke="black" stroke-width="0.4">Line</text>
<text x="140" y="85" font-size="14" font-family="Helvetica" font-weight="bold" fill="url(#l)">Colour</text>
<text x="5" y="95" font-size="8" font-family="Courier" fill="green" fill-opacity="0.5">x<tspan fill="red" font-size="5">2</tspan> spaced</text>
<path id="arc" d="M140 70 Q165 50 190 70" fill="none"/>
<text font-size="6"><textPath xlink:href="#arc">on a curved path</textPath></text>
"##;
