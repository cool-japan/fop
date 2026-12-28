//! Glyphs of fonts that are made here, in images, PostScript and SVG.
//!
//! Every glyph of these fonts is a box: 0.05 em of white space, ink from the baseline to
//! 0.7 em above it, and 0.05 em of white space.

#[allow(dead_code)]
#[path = "../../fop-fonts/tests/support/build_font.rs"]
mod build_font;

use build_font::FontBuilder;
use fop_context::{CollectSink, Context};
use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
use fop_layout::area::{TextDecoration, TraitSet};
use fop_layout::{Area, AreaTree, AreaType};
use fop_render::{Conversion, Engine, PsRenderer, SvgRenderer};
use fop_types::{Length, Rect};
use std::sync::Arc;

fn rect(x: f64, y: f64, width: f64, height: f64) -> Rect {
    let [x, y, width, height] = [x, y, width, height].map(Length::from_pt);
    Rect::new(x, y, width, height)
}

/// A conversion with these fonts and nothing else, and what it reports
fn conversion(fonts: Vec<Vec<u8>>) -> (Conversion, Arc<CollectSink>) {
    let fonts = fonts.into_iter().fold(FontSetBuilder::new(), |all, font| {
        all.add_bytes(font.into())
    });
    let fonts = fonts.build(&Context::default()).expect("test: fonts");
    let sink = Arc::new(CollectSink::default());
    let context = Context::builder().sink(Arc::<CollectSink>::clone(&sink));
    let policy = FontPolicy {
        need_embedding: false,
        standard_fonts: StandardFonts::ByName,
    };
    let context = context.build().expect("test: context");
    (Engine::new(fonts).conversion(context, policy), sink)
}

fn events(sink: &CollectSink) -> Vec<String> {
    let events = sink.take().into_iter();
    events.map(|event| event.id.as_str().to_string()).collect()
}

/// A page of 300 x 40 points with a text of 20pt. The fonts are 1000 units high above
/// and 200 below the baseline or like those of `hhea`; the area is as high as the text,
/// so its baseline is the ascent below y = 10.
fn page(family: &str, text: &str) -> AreaTree {
    let mut tree = AreaTree::new();
    let page = tree.add_area(Area::new(AreaType::Page, rect(0.0, 0.0, 300.0, 40.0)));
    let area = Area::text(rect(10.0, 5.0, 280.0, 30.0), text.to_string());
    let area = tree.add_area(area.with_traits(TraitSet {
        font_family: Some(family.to_string()),
        font_size: Some(Length::from_pt(20.0)),
        ..TraitSet::default()
    }));
    tree.append_child(page, area).expect("test: append");
    tree
}

fn ideographs() -> FontBuilder {
    let text = "\u{65E5}\u{672C}\u{8A9E}\u{306E}\u{6587}";
    FontBuilder::new("Nihon").chars(text, 1000).chars("ab", 500)
}

/// Dark pixels of a picture by row
struct Ink {
    width: usize,
    rows: Vec<Vec<bool>>,
}

impl Ink {
    fn of(width: usize, gray: impl Iterator<Item = u8>) -> Self {
        let dark: Vec<bool> = gray.map(|light| light < 128).collect();
        let rows = dark.chunks(width).map(<[bool]>::to_vec).collect();
        Self { width, rows }
    }

    /// First and last column with ink between two others
    fn columns(&self, from: usize, to: usize) -> Option<(usize, usize)> {
        let has_ink = |x: &usize| self.rows.iter().any(|row| row[*x]);
        let to = to.min(self.width);
        Some(((from..to).find(has_ink)?, (from..to).rev().find(has_ink)?))
    }

    fn height(&self) -> usize {
        self.rows.iter().filter(|row| row.contains(&true)).count()
    }
}

/// The page as Ghostscript shows it with a pixel for each point; `None` if it is not
/// installed
fn ghostscript(name: &str, program: &str) -> Option<Ink> {
    let file = std::env::temp_dir().join(format!("fop-glyphs-{name}-{}.ps", std::process::id()));
    std::fs::write(&file, program).expect("test: write");
    let result = std::process::Command::new("gs")
        .args(["-q", "-dSAFER", "-dBATCH", "-dNOPAUSE", "-r72"])
        .args(["-sDEVICE=pgmraw", "-sstdout=%stderr", "-sOutputFile=-"])
        .arg(&file)
        .output();
    std::fs::remove_file(&file).expect("test: remove");
    let Ok(output) = result else {
        println!("SKIPPED: Ghostscript is not installed");
        return None;
    };
    let messages = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(
        output.status.success() && !messages.contains("Error"),
        "{messages}"
    );
    // "P5", a comment, width and height, 255
    let samples = output.stdout.splitn(5, |byte| *byte == b'\n').nth(4);
    Some(Ink::of(
        300,
        samples.expect("test: samples").iter().copied(),
    ))
}

#[cfg(feature = "raster")]
fn raster(conversion: &Conversion, tree: &AreaTree) -> Ink {
    use fop_render::{RasterFormat, RasterRenderer};
    let renderer = RasterRenderer::new(72).with_conversion(conversion);
    let pages = renderer.render_to_raster(tree, RasterFormat::Png);
    let file = pages.expect("test: raster").remove(0);
    let decoder = oxiarc_png::Decoder::new(std::io::Cursor::new(file));
    let mut reader = decoder.read_info().expect("test: png");
    let mut samples = vec![0; reader.output_buffer_size().expect("test: size")];
    let info = reader.next_frame(&mut samples).expect("test: frame");
    let step = info.color_type.samples();
    let width = usize::try_from(info.width).expect("test: width");
    Ink::of(width, samples.chunks(step).map(|pixel| pixel[1]))
}

/// The ink that the numbers of the font say: 1pt of white space on either side of a
/// letter
fn assert_boxes(ink: &Ink, places: &[(usize, usize)]) {
    for &(left, width) in places {
        let found = ink.columns(left, left + width);
        assert_eq!(found, Some((left + 1, left + width - 2)), "{left}");
    }
    let last = places.last().map_or(0, |(left, width)| left + width);
    assert_eq!(ink.columns(last, 300), None);
    // 0.7 em; the baseline can be between two rows of pixels.
    assert!((14..=15).contains(&ink.height()), "{}", ink.height());
}

const TEXT: &str = "\u{65E5}\u{672C}\u{8A9E}\u{306E}ab";
/// Left edge and advance: 1 em for an ideograph and half of it for a letter
const PLACES: [(usize, usize); 6] = [(10, 20), (30, 20), (50, 20), (70, 20), (90, 10), (100, 10)];

#[cfg(feature = "raster")]
#[test]
fn an_image_shows_every_japanese_character_in_its_cell() {
    let (conversion, sink) = conversion(vec![ideographs().build()]);
    assert_boxes(&raster(&conversion, &page("Nihon", TEXT)), &PLACES);
    assert_eq!(events(&sink), [""; 0]);
}

#[test]
fn postscript_contains_what_the_standard_fonts_lack() {
    let (conversion, sink) = conversion(vec![ideographs().build()]);
    let program = PsRenderer::for_conversion(&conversion).render_to_ps(&page("Nihon", TEXT));
    let program = program.expect("test: ps");
    assert!(!program.contains(" eofill\n"), "a box");
    assert!(program.is_ascii());
    assert!(program.contains("%%+ font Nihon-Fop1\n"), "supplied");
    assert!(!program.contains("%%IncludeResource: font"), "needed");
    // The outline of the box in font units
    assert!(program.contains("/uni65E5 { 1000 50 0 950 700 CD\n"));
    assert_eq!(events(&sink), [""; 0]);
    if let Some(ink) = ghostscript("japanese", &program) {
        assert_boxes(&ink, &PLACES);
    }
}

/// More glyphs than a font of type 3 can have
#[test]
fn postscript_divides_large_fonts() {
    let characters: Vec<char> = ('\u{4E00}'..).take(300).collect();
    let text: String = characters.iter().collect();
    let font = FontBuilder::new("Nihon").chars(&text, 1000);
    let (conversion, _) = conversion(vec![font.build()]);
    let shown = format!("{}{}", characters[299], characters[0]);
    let mut tree = page("Nihon", &shown);
    let hidden = Area::text(rect(0.0, 100.0, 10.0, 10.0), text).with_traits(TraitSet {
        font_family: Some("Nihon".to_string()),
        font_size: Some(Length::from_pt(20.0)),
        ..TraitSet::default()
    });
    let page = tree.iter().next().map(|(id, _)| id).expect("test: page");
    let hidden = tree.add_area(hidden);
    tree.append_child(page, hidden).expect("test: append");
    let program = PsRenderer::for_conversion(&conversion).render_to_ps(&tree);
    let program = program.expect("test: ps");
    assert_eq!(
        program.matches("%%BeginResource: font Nihon-Fop").count(),
        2
    );
    if let Some(ink) = ghostscript("large", &program) {
        assert_boxes(&ink, &[(10, 20), (30, 20)]);
    }
}

/// The font with a broken outline of its first glyph after `.notdef`
fn with_damage(font: &FontBuilder) -> Vec<u8> {
    let mut file = font.build();
    let entry = file.windows(4).position(|tag| tag == b"glyf");
    let entry = entry.expect("test: glyf") + 8;
    let offset = <[u8; 4]>::try_from(&file[entry..entry + 4]).expect("test: offset");
    let start = usize::try_from(u32::from_be_bytes(offset)).expect("test: offset");
    // 36 bytes for each glyph. The number of the last point follows the header.
    file[start + 36 + 10..start + 36 + 12].copy_from_slice(&[0x7F, 0xFF]);
    file
}

#[test]
fn damaged_glyphs_become_boxes_and_are_reported_once() {
    let font = FontBuilder::new("Broken").chars("ab", 1000);
    let tree = page("Broken", "abab");
    let new = || conversion(vec![with_damage(&font)]);
    let (conversion, sink) = new();
    let program = PsRenderer::for_conversion(&conversion).render_to_ps(&tree);
    let program = program.expect("test: ps");
    assert_eq!(program.matches(" eofill\n").count(), 2);
    assert_eq!(events(&sink), ["fonts.glyph-damaged"]);
    #[cfg(feature = "raster")]
    {
        let (conversion, sink) = new();
        let ink = raster(&conversion, &tree);
        assert_eq!(events(&sink), ["fonts.glyph-damaged"]);
        // The frame for "a" is 0.7 em high, and white inside; "b" is black.
        let row = &ink.rows[ink.rows.len() / 2];
        assert!(!row[20] && row[40] && !row[60] && row[80]);
        assert!(ink.columns(10, 30).is_some());
    }
}

/// OpenType, OS/2, fsType 2: "must not be embedded"
#[test]
fn postscript_has_boxes_for_a_font_that_may_not_be_embedded() {
    let font = FontBuilder::new("Closed").chars("ab", 1000).fs_type(2);
    let (conversion, sink) = conversion(vec![font.build()]);
    let tree = page("Closed", "ab");
    let program = PsRenderer::for_conversion(&conversion).render_to_ps(&tree);
    let program = program.expect("test: ps");
    assert!(!program.contains("%%BeginResource: font"));
    assert_eq!(program.matches(" eofill\n").count(), 2);
    assert_eq!(events(&sink), ["fonts.embedding-forbidden"]);
    // A picture is no copy of the font.
    #[cfg(feature = "raster")]
    {
        assert_boxes(&raster(&conversion, &tree), &[(10, 20), (30, 20)]);
        assert_eq!(events(&sink), [""; 0]);
    }
}

fn svg(conversion: &Conversion, tree: &AreaTree) -> String {
    let pages = SvgRenderer::for_conversion(conversion).render_to_svg_pages(tree);
    let page = pages.expect("test: svg").remove(0);
    let line = page.lines().find(|line| line.contains("<text"));
    line.expect("test: text").trim().to_string()
}

#[test]
fn svg_keeps_groups_of_characters_together() {
    // A ligature, a character of two UTF-16 units, an accent without a glyph for both
    let font = FontBuilder::new("Groups").chars("fiab\u{20BB7}", 500);
    let font = font.char('\u{301}', 0).ligature("fi", 750);
    let (conversion, _) = conversion(vec![font.build()]);
    let text = svg(&conversion, &page("Groups", "afib\u{20BB7}a\u{301}b"));
    let spans: Vec<(&str, &str)> = text
        .split("<tspan x=\"")
        .skip(1)
        .map(|span| {
            let (x, rest) = span.split_once('"').expect("test: x");
            let content = rest.split_once('>').expect("test: tag").1;
            (x, content.split('<').next().unwrap_or_default())
        })
        .collect();
    assert_eq!(
        spans,
        [
            ("10", "a"),
            ("20", "fi"),
            ("35", "b"),
            ("45", "\u{20BB7}"),
            ("55", "a\u{301}"),
            ("65", "b"),
        ]
    );
}

/// Browsers do not join letters with places of their own.
#[test]
fn svg_gives_arabic_words_one_place() {
    let word = "\u{628}\u{627}\u{628}";
    let font = FontBuilder::new("Arabic").chars("\u{627}\u{628}", 500);
    let (conversion, _) = conversion(vec![font.char(' ', 250).build()]);
    let text = svg(&conversion, &page("Arabic", &format!("{word} {word}")));
    // The first word is at the right: 10 + 30 + 5
    let first = text.find(r#"<tspan x="45""#).expect("test: first word");
    let second = text.find(r#"<tspan x="10""#).expect("test: second word");
    assert!(first < second, "{text}");
    assert_eq!(text.matches(&format!(">{word}</tspan>")).count(), 2);
    assert!(text.contains(r#"text-anchor="end""#));
}

/// The names of the fonts and their weights are those of the faces in use.
#[test]
fn svg_names_the_font_of_the_glyphs() {
    let font = FontBuilder::new("Other Font").chars("ab", 500).weight(700);
    let (conversion, _) = conversion(vec![font.build()]);
    let text = svg(&conversion, &page("'Other Font', Arial", "ab"));
    assert!(text.contains(r#"font-family="&apos;Other Font&apos;, Arial, sans-serif""#));
    assert!(text.contains(r#"font-weight="700""#), "{text}");
    assert!(text.contains(r#"x="10 20""#), "{text}");
}

/// U+FFFC stands for a picture in the text; it can be selected, but not seen.
#[test]
fn the_character_for_objects_is_invisible() {
    let (conversion, sink) = conversion(vec![ideographs().build()]);
    let tree = page("Nihon", "a\u{FFFC}b");
    let text = svg(&conversion, &tree);
    let object = text.split("<tspan").find(|span| span.contains('\u{FFFC}'));
    assert!(object.expect("test: object").contains(r#"fill="none""#));
    let program = PsRenderer::for_conversion(&conversion).render_to_ps(&tree);
    assert!(!program.expect("test: ps").contains(" eofill\n"));
    assert_eq!(events(&sink), ["fonts.glyph-missing"]);
}

#[test]
fn lines_of_text_are_as_long_as_the_text() {
    let (conversion, _) = conversion(vec![ideographs().build()]);
    let mut tree = page("Nihon", "abab");
    let ids: Vec<_> = tree.iter().map(|(id, _)| id).collect();
    let area = tree.get_mut(ids[1]).expect("test: area");
    area.area.traits.text_decoration = Some(TextDecoration {
        underline: true,
        ..TextDecoration::NONE
    });
    let pages = SvgRenderer::for_conversion(&conversion).render_to_svg_pages(&tree);
    let page = pages.expect("test: svg").remove(0);
    let line = page.lines().find(|line| line.contains("<rect"));
    let line = line.expect("test: line");
    assert!(
        line.contains(r#"x="10""#) && line.contains(r#"width="40""#),
        "{line}"
    );
}

/// OpenType, OS/2, fsType 0x0100: "the font may not be subsetted prior to embedding". The
/// font has 300 characters and `.notdef`, so it needs two fonts of type 3, though the page
/// shows a glyph of the first one only.
#[test]
fn postscript_contains_the_whole_font_if_a_part_is_not_allowed() {
    let characters: String = ('\u{4E00}'..).take(300).collect();
    let font = FontBuilder::new("Whole").chars(&characters, 1000);
    let program = |bits| {
        let (conversion, sink) = conversion(vec![font.clone().fs_type(bits).build()]);
        let tree = page("Whole", "\u{4E00}");
        let program = PsRenderer::for_conversion(&conversion).render_to_ps(&tree);
        assert_eq!(events(&sink), [""; 0]);
        program.expect("test: ps")
    };
    let count = |program: &str| program.matches(" 1000 50 0 950 700 CD\n").count();
    let whole = program(0x0100);
    assert_eq!(count(&whole), 300);
    assert_eq!(whole.matches("%%BeginResource: font Whole-").count(), 2);
    assert_eq!(count(&program(0)), 1);
    if let Some(ink) = ghostscript("whole", &whole) {
        assert_boxes(&ink, &[(10, 20)]);
    }
}

/// In a whole font, a damaged glyph that no text uses is no problem of the document.
#[test]
fn damaged_glyphs_that_are_not_used_are_not_reported() {
    let font = FontBuilder::new("Broken").chars("ab", 1000).fs_type(0x0100);
    let (conversion, sink) = conversion(vec![with_damage(&font)]);
    let program = PsRenderer::for_conversion(&conversion).render_to_ps(&page("Broken", "b"));
    assert!(!program.expect("test: ps").contains(" eofill\n"));
    assert_eq!(events(&sink), [""; 0]);
}

/// Neither a font that must stay whole nor one that may not be embedded hides it.
#[test]
fn damaged_glyphs_are_found_whatever_the_licence_says() {
    let font = FontBuilder::new("Broken").chars("ab", 1000);
    let whole = with_damage(&font.clone().fs_type(0x0100));
    let (whole, sink) = conversion(vec![whole]);
    let program = PsRenderer::for_conversion(&whole).render_to_ps(&page("Broken", "ab"));
    let program = program.expect("test: ps");
    assert_eq!(program.matches(" eofill\n").count(), 1);
    assert_eq!(events(&sink), ["fonts.glyph-damaged"]);
    #[cfg(feature = "raster")]
    {
        let (closed, sink) = conversion(vec![with_damage(&font.fs_type(2))]);
        let ink = raster(&closed, &page("Broken", "ab"));
        assert!(ink.columns(10, 30).is_some(), "a box");
        assert_eq!(events(&sink), ["fonts.glyph-damaged"]);
    }
}

/// U+200C keeps the letters of a word apart (The Unicode Standard, 23.2, "Cursive
/// Connection"). Without it, the viewer joins them, and the word is another one.
#[test]
fn svg_keeps_the_characters_that_control_joining() {
    let font = FontBuilder::new("Persian").chars("\u{645}\u{6CC}\u{62E}", 500);
    let font = font
        .chars("ab", 500)
        .char('\u{200C}', 0)
        .char('\u{200D}', 0);
    // With a space, as in all fonts for reading, these are glyphs of their own.
    let font = font.char(' ', 250);
    let (conversion, _) = conversion(vec![font.build()]);
    for word in [
        "\u{645}\u{6CC}\u{200C}\u{62E}\u{645}",
        "\u{645}\u{200D}",
        "\u{200D}\u{645}",
    ] {
        let text = svg(&conversion, &page("Persian", word));
        assert!(text.contains(&format!(">{word}<")), "{word:?}: {text}");
    }
    // They do not take the places from other letters.
    let text = svg(&conversion, &page("Persian", "a\u{200C}b\u{200C}a"));
    for (x, letter) in [(10, "a\u{200C}"), (20, "b\u{200C}"), (30, "a")] {
        assert!(text.contains(&format!(r#"<tspan x="{x}""#)), "{text}");
        assert!(text.contains(&format!(">{letter}</tspan>")), "{text}");
    }
    // Others have done their work in the layout.
    let text = svg(&conversion, &page("Persian", "a\u{200B}b\u{2060}a\u{AD}b"));
    assert!(text.contains(">abab<"), "{text}");
}
