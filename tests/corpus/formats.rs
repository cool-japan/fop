//! The same text is at the same place in every format.

use crate::runner::{convert_new_with, documents, parse, shipped_with, source_of};
use crate::support::object::Document;
use crate::support::pipeline::{page_streams, text_runs};
use crate::widths::build_font::FontBuilder;
use crate::widths::engine_with_fonts;
use crate::written::{ps_pages, svg_letters, Letter};
use fop_context::{CollectSink, Context};
use fop_core::FoTree;
use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
use fop_layout::area::page::{PageArea, PageNode, PageSink};
use fop_layout::flow::compat::AreaTreeSink;
use fop_layout::flow::DocumentLayout;
use fop_layout::AreaTree;
use fop_render::{Conversion, Engine, PdfRenderer, PsRenderer, SvgRenderer, TextRenderer};
use std::sync::Arc;

pub const POLICY: FontPolicy = FontPolicy {
    need_embedding: true,
    standard_fonts: StandardFonts::ByName,
};

/// A glyph of the PDF file. Marks are the glyphs that no font has.
struct Placed {
    letter: Letter,
    is_mark: bool,
    limit: f64,
}

/// A document in all formats with vectors or text
pub struct Files {
    pub pdf: Vec<u8>,
    pub svg: Vec<String>,
    pub ps: String,
    pub text: String,
}

impl Files {
    /// Those for an area tree
    pub fn of_tree(conversion: &Conversion, tree: &AreaTree, fo: &FoTree) -> Self {
        let pdf = PdfRenderer::for_conversion(conversion).render_with_fo(tree, fo);
        let pdf = pdf.and_then(|document| document.to_bytes());
        let svg = SvgRenderer::for_conversion(conversion).render_to_svg_pages(tree);
        let ps = PsRenderer::for_conversion(conversion).render_to_ps(tree);
        let text = TextRenderer::new().render_to_text(tree);
        Self {
            pdf: pdf.expect("test: pdf"),
            svg: svg.expect("test: svg"),
            ps: ps.expect("test: ps"),
            text: text.expect("test: text"),
        }
    }

    /// Those that the renderers make of the pages of the new engine without an area tree,
    /// and the ones for the area tree of the same pages
    pub fn of_pages(conversion: &Conversion, fo: &FoTree) -> fop_types::Result<[Self; 2]> {
        Self::and_pages(conversion, fo, &mut Forgets)
    }

    /// The same, with the pages for another sink
    pub fn and_pages(
        conversion: &Conversion,
        fo: &FoTree,
        other: &mut dyn PageSink,
    ) -> fop_types::Result<[Self; 2]> {
        let pdf = PdfRenderer::for_conversion(conversion);
        let mut pdf = pdf.stream(pdf.document(fo), fo, Vec::new())?;
        let mut svg = Vec::new();
        let mut each = SvgRenderer::for_conversion(conversion).stream(fo, |index, page| {
            assert_eq!(index, svg.len());
            svg.push(page.to_document());
            Ok(())
        });
        let mut ps = PsRenderer::for_conversion(conversion).stream(fo, Vec::new())?;
        let mut text = TextRenderer::new().stream(fo, conversion, Vec::new());
        let mut tree = AreaTreeSink::new(fo, conversion.services());
        let sinks = vec![
            &mut pdf as &mut dyn PageSink,
            &mut each,
            &mut ps,
            &mut text,
            other,
        ];
        let mut all = All(sinks, &mut tree);
        DocumentLayout::new(fo, conversion.services()).run(&mut all)?;
        each.finish()?;
        let utf8 = |bytes| String::from_utf8(bytes).expect("test: UTF-8");
        let direct = Self {
            pdf: pdf.finish()?,
            svg,
            ps: utf8(ps.finish()?),
            text: utf8(text.finish()?),
        };
        let through_tree = Self::of_tree(conversion, &tree.finish()?, fo);
        Ok([direct, through_tree])
    }
}

struct Forgets;

impl PageSink for Forgets {
    fn page(&mut self, _: PageArea) -> fop_types::Result<()> {
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> fop_types::Result<()> {
        Ok(())
    }
}

/// Gives every page to several sinks.
struct All<'s>(Vec<&'s mut dyn PageSink>, &'s mut dyn PageSink);

impl PageSink for All<'_> {
    fn page(&mut self, page: PageArea) -> fop_types::Result<()> {
        let mut others = self.0.iter_mut();
        others.try_for_each(|sink| sink.page(page.clone()))?;
        self.1.page(page)
    }

    fn late(&mut self, page: u32, place: u32, nodes: Vec<PageNode>) -> fop_types::Result<()> {
        let mut others = self.0.iter_mut();
        others.try_for_each(|sink| sink.late(page, place, nodes.clone()))?;
        self.1.late(page, place, nodes)
    }
}

fn pdf_pages(pdf: &[u8]) -> Vec<Vec<Placed>> {
    let document = Document::load(pdf).expect("test: read");
    let count = document.pages().expect("test: pages").len();
    let mut pages: Vec<Vec<Placed>> = (0..count).map(|_| Vec::new()).collect();
    for run in text_runs(pdf) {
        for glyph in run.glyphs {
            pages[run.page].push(Placed {
                letter: Letter {
                    text: glyph.text,
                    x: glyph.start.0,
                    y: glyph.start.1,
                },
                // Text outside a clip is in every file.
                is_mark: run.unpainted,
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

/// Compares the places of all letters. Returns the number of glyphs and of marks.
pub fn compare(files: &Files) -> Result<(usize, usize), String> {
    let (pdf, svg, ps) = (pdf_pages(&files.pdf), &files.svg, ps_pages(&files.ps));
    assert_eq!((svg.len(), ps.len()), (pdf.len(), pdf.len()), "pages");
    let mut problems = Vec::new();
    let (mut count, mut marks) = (0, 0);
    for ((pdf, svg), ps) in pdf.iter().zip(svg).zip(&ps) {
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
    let mut problems = Vec::new();
    let (mut count, mut marks) = (0, 0);
    for name in documents() {
        let conversion = engine.conversion(Context::default(), POLICY);
        let source = source_of(&name);
        // Those that are no valid documents have a mark in the corpus.
        let Ok(fo) = parse(&source) else { continue };
        let shipped = shipped_with(&source, conversion.services());
        let shipped = shipped.map(|tree| Files::of_tree(&conversion, &tree, &fo));
        let mut all: Vec<(&str, Files)> = shipped
            .map(|files| ("shipped", files))
            .into_iter()
            .collect();
        // Documents that an engine cannot lay out yet have a mark in the corpus.
        if let Ok([direct, through_tree]) = Files::of_pages(&conversion, &fo) {
            all.extend([("new", direct), ("new through areas", through_tree)]);
        }
        for (engine, files) in &all {
            match compare(files) {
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

/// The files of both engines, those of the new one also through an area tree
fn both(source: &str, conversion: &Conversion) -> [Files; 3] {
    let fo = parse(source).expect("test: parsed");
    let shipped = shipped_with(source, conversion.services()).expect("test: layout");
    let shipped = Files::of_tree(conversion, &shipped, &fo);
    let [direct, through_tree] = Files::of_pages(conversion, &fo).expect("test: files");
    [shipped, direct, through_tree]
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
    for files in both(&fo, &conversion) {
        hebrew_is_right(&files);
    }
}

fn hebrew_is_right(files: &Files) {
    let svg = &files.svg;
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
    let ps = ps_pages(&files.ps);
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
    for Files { text: plain, .. } in both(&block("", text), &conversion) {
        assert!(plain.contains(text), "{plain:?}");
    }
}

/// Lines of the new engine in finished files: 360pt wide, in type of 20pt
///
/// Ideographs have 1 em, X, S and L half of it in the Japanese font. The first line takes
/// 10 + 6 ideographs with the word, and the rest of 10pt goes into its gaps; the second one
/// takes 18 and is full; the last one has 6 and is not justified.
#[test]
fn japanese_lines_of_the_new_engine_are_justified_in_the_file() {
    let japanese = FontBuilder::new("Japanese").chars("日本語", 1000);
    let japanese = japanese.chars("XSL", 500).hhea_line([880, -120, 0]);
    let engine = engine_of(&[japanese]);
    let text = |count| "日本語".chars().cycle().take(count).collect::<String>();
    let text = format!("{}XSL{}", text(10), text(30));
    for (family, first) in [
        // (30 + (0.88 - 0.12) 20) / 2 below the top
        ("Japanese", 22.6),
        // Helvetica: 0.718 and 0.207. The font of the ideographs does not count.
        ("Helvetica, Japanese", 20.11),
    ] {
        let conversion = engine.conversion(Context::default(), POLICY);
        let attributes = format!(
            r#"font-family="{family}" line-height="30pt" text-align="justify" xml:lang="ja""#
        );
        let fo = block(&attributes, &text);
        let fo = parse(&fo).expect("test: parsed");
        let [files, _] = Files::of_pages(&conversion, &fo).expect("test: files");
        compare(&files).expect("test: alike in all formats");
        let pages = pdf_pages(&files.pdf);
        let letters: Vec<&Letter> = pages[0].iter().map(|placed| &placed.letter).collect();
        let found: String = letters.iter().map(|letter| letter.text.as_str()).collect();
        assert_eq!(found, text);
        let lines: Vec<_> = letters.chunk_by(|a, b| a.y == b.y).collect();
        let counts: Vec<usize> = lines.iter().map(|line| line.len()).collect();
        assert_eq!(counts, [19, 18, 6], "{family}");
        for (number, line) in (0..).zip(&lines) {
            let baseline = 200.0 - 20.0 - first - 30.0 * f64::from(number);
            assert!((line[0].y - baseline).abs() < 0.002, "{family}: {line:?}");
            // The last ideograph begins 20pt before the margin at 380pt.
            let last = [360.0, 360.0, 120.0][number as usize];
            let ends = [line[0].x, line[line.len() - 1].x];
            let near = (ends[0] - 20.0).abs() < 0.03 && (ends[1] - last).abs() < 0.03;
            assert!(near, "{family}: {ends:?}");
        }
    }
}

/// A character without a font is reported once by layout and all renderers together, and
/// so is one that is typed although it stands for images.
#[test]
fn the_new_engine_loses_no_character_and_repeats_no_event() {
    let events = Arc::new(CollectSink::default());
    let context = Context::builder().sink(events.clone()).build();
    let engine = Engine::default();
    let conversion = engine.conversion(context.expect("test: context"), POLICY);
    let text = "a\u{FFFC}b 語 \u{FFFC}";
    let fo = block("", text);
    let tree = convert_new_with(&fo, conversion.services()).expect("test: layout");
    let pdf = PdfRenderer::for_conversion(&conversion).render(&tree);
    let pdf = pdf.and_then(|document| document.to_bytes());
    let content = page_streams(&pdf.expect("test: pdf")).concat();
    let content = String::from_utf8_lossy(&content);
    for (code, count) in [("FFFC", 2), ("8A9E", 1)] {
        let mark = format!("/ActualText <FEFF{code}>");
        assert_eq!(content.matches(&mark).count(), count, "{code} in {content}");
    }
    SvgRenderer::for_conversion(&conversion)
        .render_to_svg_pages(&tree)
        .expect("test: svg");
    PsRenderer::for_conversion(&conversion)
        .render_to_ps(&tree)
        .expect("test: ps");
    let events = events.take();
    let found: Vec<_> = events
        .iter()
        .map(|event| (event.id.as_str(), event.params[0].1.as_str()))
        .collect();
    let id = "fonts.glyph-missing";
    assert_eq!(
        found,
        [(id, "U+8A9E in serif"), (id, "U+FFFC")],
        "{events:?}"
    );
}
