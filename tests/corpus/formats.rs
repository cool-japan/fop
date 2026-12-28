//! The same text is at the same place in every format.

use crate::runner::{convert_new_with, documents, shipped_with, source_of};
use crate::support::object::Document;
use crate::support::pipeline::text_runs;
use crate::widths::build_font::FontBuilder;
use crate::widths::engine_with_fonts;
use crate::written::{ps_pages, svg_letters, Letter};
use fop_context::Context;
use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
use fop_layout::AreaTree;
use fop_render::{Conversion, Engine, PdfRenderer, PsRenderer, SvgRenderer, TextRenderer};

const POLICY: FontPolicy = FontPolicy {
    need_embedding: true,
    standard_fonts: StandardFonts::ByName,
};

/// A glyph of the PDF file. Marks are the glyphs that no font has.
struct Placed {
    letter: Letter,
    is_mark: bool,
    limit: f64,
}

fn pdf_pages(conversion: &Conversion, tree: &AreaTree) -> Vec<Vec<Placed>> {
    let pdf = PdfRenderer::for_conversion(conversion).render(tree);
    let pdf = pdf.and_then(|document| document.to_bytes());
    let pdf = pdf.expect("test: pdf");
    let document = Document::load(&pdf).expect("test: read");
    let count = document.pages().expect("test: pages").len();
    let mut pages: Vec<Vec<Placed>> = (0..count).map(|_| Vec::new()).collect();
    for run in text_runs(&pdf) {
        for glyph in run.glyphs {
            pages[run.page].push(Placed {
                letter: Letter {
                    text: glyph.text,
                    x: glyph.start.0,
                    y: glyph.start.1,
                },
                is_mark: !run.visible,
                // Of the formats: three decimals, and 0.001 em in PDF
                limit: 0.003 + 0.001 * run.size,
            });
        }
    }
    pages
}

/// The letters that are not in the place of the PDF file
fn differences(format: &str, pdf: &[&Placed], other: &[Letter]) -> Vec<String> {
    let text = |letters: &mut dyn Iterator<Item = &Letter>| -> String {
        letters.map(|letter| letter.text.as_str()).collect()
    };
    if pdf.len() != other.len() {
        return vec![format!(
            "{format}: {} glyphs in place of {}: {:?} {:?}",
            other.len(),
            pdf.len(),
            text(&mut other.iter()),
            text(&mut pdf.iter().map(|placed| &placed.letter))
        )];
    }
    pdf.iter()
        .zip(other)
        .filter(|(placed, letter)| {
            let (dx, dy) = (letter.x - placed.letter.x, letter.y - placed.letter.y);
            // Symbols have no text in PostScript. PDF states that of a row of marks as one.
            let is_known = !letter.text.is_empty() && !placed.is_mark;
            let has_other_text = is_known && letter.text != placed.letter.text;
            dx.abs() > placed.limit || dy.abs() > placed.limit || has_other_text
        })
        .map(|(placed, letter)| format!("{format}: {letter:?} in place of {:?}", placed.letter))
        .collect()
}

/// Returns the number of glyphs and of marks.
fn compare(conversion: &Conversion, tree: &AreaTree) -> Result<(usize, usize), String> {
    let pdf = pdf_pages(conversion, tree);
    let svg = SvgRenderer::for_conversion(conversion).render_to_svg_pages(tree);
    let svg = svg.expect("test: svg");
    let ps = PsRenderer::for_conversion(conversion).render_to_ps(tree);
    let ps = ps_pages(&ps.expect("test: ps"));
    assert_eq!((svg.len(), ps.len()), (pdf.len(), pdf.len()), "pages");
    let mut problems = Vec::new();
    let (mut count, mut marks) = (0, 0);
    for ((pdf, svg), ps) in pdf.iter().zip(&svg).zip(&ps) {
        let all: Vec<&Placed> = pdf.iter().collect();
        problems.extend(differences("SVG", &all, &svg_letters(svg)));
        let missing = pdf.iter().filter(|placed| placed.is_mark).count();
        if ps.fitted == 0 {
            let visible = pdf.iter().filter(|placed| !placed.is_mark);
            let visible: Vec<&Placed> = visible.collect();
            problems.extend(differences("PostScript", &visible, &ps.letters));
        }
        // Either a box or a letter that layout did not know
        if missing != ps.marks + ps.fitted {
            problems.push(format!(
                "PostScript: {} boxes and {} letters in place of {missing} boxes",
                ps.marks, ps.fitted
            ));
        }
        count += pdf.len();
        marks += missing;
    }
    if problems.is_empty() {
        Ok((count, marks))
    } else {
        problems.truncate(5);
        Err(problems.join("\n"))
    }
}

fn compare_corpus(engine: &Engine) {
    let conversion = engine.conversion(Context::default(), POLICY);
    let services = conversion.services();
    let mut problems = Vec::new();
    let (mut count, mut marks) = (0, 0);
    for name in documents() {
        let fo = source_of(&name);
        // Documents that an engine cannot lay out yet have a mark in the corpus.
        for (engine, tree) in [
            ("shipped", shipped_with(&fo, services)),
            ("new", convert_new_with(&fo, services)),
        ] {
            let Ok(tree) = tree else { continue };
            match compare(&conversion, &tree) {
                Ok((glyphs, missing)) => {
                    count += glyphs;
                    marks += missing;
                }
                Err(problem) => problems.push(format!("{name} ({engine}): {problem}")),
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(count > 4000, "{count}");
    assert!(marks > 0);
}

#[test]
fn text_has_the_same_place_in_pdf_svg_and_postscript() {
    compare_corpus(&Engine::default());
}

#[test]
fn text_in_embedded_fonts_has_the_same_place_in_pdf_svg_and_postscript() {
    compare_corpus(&engine_with_fonts());
}

/// A page with one block of this text
fn block(attributes: &str, text: &str) -> String {
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>
        <fo:simple-page-master master-name="p" page-width="400pt" page-height="200pt">
        <fo:region-body margin="20pt"/></fo:simple-page-master></fo:layout-master-set>
        <fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">
        <fo:block font-size="20pt" {attributes}>{text}</fo:block></fo:flow></fo:page-sequence>
        </fo:root>"#
    )
}

fn engine_of(fonts: &[FontBuilder]) -> Engine {
    let fonts = fonts.iter().fold(FontSetBuilder::new(), |all, font| {
        all.add_bytes(font.build().into())
    });
    Engine::new(fonts.build(&Context::default()).expect("test: fonts"))
}

/// The letters of the SVG are in the order of
/// reading, and at the places that the numbers below say.
#[test]
fn hebrew_is_selected_in_the_order_of_reading() {
    let hebrew = FontBuilder::new("Hebrew").chars("\u{5D0}\u{5D1}\u{5D2}()", 500);
    let hebrew = hebrew.char(' ', 250).chars("ab", 400);
    let engine = engine_of(&[hebrew]);
    let conversion = engine.conversion(Context::default(), POLICY);
    let fo = block(r#"font-family="Hebrew""#, "ab \u{5D0}\u{5D1} (\u{5D2})");
    let tree = shipped_with(&fo, conversion.services()).expect("test: layout");
    let svg = SvgRenderer::for_conversion(&conversion);
    let svg = svg.render_to_svg_pages(&tree).expect("test: svg");
    let letters = svg_letters(&svg[0]);
    let text: String = letters.iter().map(|letter| letter.text.as_str()).collect();
    assert_eq!(text, "ab \u{5D0}\u{5D1} (\u{5D2})");
    // From the left: a 8, b 8, space 5, then ( 10, gimel 10, ) 10, space 5, bet 10, alef 10
    let places: Vec<i64> = letters
        .iter()
        .map(|letter| letter.x.round() as i64)
        .collect();
    assert_eq!(places, [20, 28, 36, 86, 76, 71, 61, 51, 41]);
    assert!(svg[0].contains(r#"direction="rtl" unicode-bidi="bidi-override" text-anchor="end""#));

    // The same in the file for printers, which has the order of painting
    let ps = PsRenderer::for_conversion(&conversion);
    let ps = ps_pages(&ps.render_to_ps(&tree).expect("test: ps"));
    let mut painted: Vec<i64> = places.clone();
    painted.sort_unstable();
    let places: Vec<i64> = ps[0].letters.iter().map(|l| l.x.round() as i64).collect();
    assert_eq!(places, painted);
}

/// Plain text has the order of the document, not that of painting.
#[test]
fn plain_text_keeps_its_order() {
    let engine = Engine::default();
    let conversion = engine.conversion(Context::default(), POLICY);
    let text = "ab \u{5D0}\u{5D1} (\u{5D2}) office";
    let tree = shipped_with(&block("", text), conversion.services()).expect("test: layout");
    let plain = TextRenderer::new().render_to_text(&tree);
    let plain = plain.expect("test: text");
    assert!(plain.contains(text), "{plain:?}");
}
