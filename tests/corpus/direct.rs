//! What the renderers make of finished pages is what they make of the area tree of the same
//! pages, apart from the errors of that way.
//!
//! This is all that is left of the area tree in the tests of the workspace. Work unit S4-X2
//! deletes it, together with the area tree, the old layout engine and `flow::compat`.

use crate::formats::{Files, POLICY};
use crate::runner::{documents, tree_of};
use crate::support::probe::{Page, Probe};
use crate::widths::engine_with_fonts;
use crate::written::{ps_pages, svg_letters, Letter};
use fop_context::Context;
use fop_core::FoTree;
use fop_layout::flow::compat::AreaTreeSink;
use fop_render::{Conversion, Engine, PdfRenderer, PsRenderer, SvgRenderer, TextRenderer};

/// The files for the pages of a document, and those for the area tree of the same pages
fn both_ways(conversion: &Conversion, fo: &FoTree) -> fop_types::Result<[Files; 2]> {
    let mut tree = AreaTreeSink::new(fo, conversion.services());
    let direct = Files::and_pages(conversion, fo, &mut tree)?;
    let tree = tree.finish()?;
    let pdf = PdfRenderer::for_conversion(conversion).render_with_fo(&tree, fo)?;
    let through_tree = Files {
        pdf: pdf.to_bytes()?,
        svg: SvgRenderer::for_conversion(conversion).render_to_svg_pages(&tree)?,
        ps: PsRenderer::for_conversion(conversion).render_to_ps(&tree)?,
        text: TextRenderer::new().render_to_text(&tree)?,
    };
    Ok([direct, through_tree])
}

/// Places in an area tree are half a millipoint off at most, and each file rounds both to
/// three decimals.
const NEAR: f64 = 0.002;

fn letters(what: &str, direct: &[Letter], through_tree: &[Letter]) -> Result<(), String> {
    let is_same = |(a, b): (&Letter, &Letter)| {
        a.text == b.text && (a.x - b.x).abs() < NEAR && (a.y - b.y).abs() < NEAR
    };
    if direct.len() != through_tree.len() {
        let counts = (direct.len(), through_tree.len());
        return Err(format!("{what}: {counts:?} letters"));
    }
    match direct.iter().zip(through_tree).find(|pair| !is_same(*pair)) {
        Some(pair) => Err(format!("{what}: {pair:?}")),
        None => Ok(()),
    }
}

/// Without backgrounds and borders, which are at other places: the area tree has the
/// background below the border (4.2.3), and PDF for it has borders half of their width too
/// far out (pdf-22). The tests of the renderers have the right places.
fn without_boxes(page: &Page) -> Page {
    Page {
        fills: Vec::new(),
        rules: Vec::new(),
        ..page.clone()
    }
}

/// Regions without a clip are no areas in the area tree, so that text output does not know
/// where they are. It has these pages in the order of painting: header, footer, sides, body.
/// In the letter it has the places of the containers on the page, and in the rows those of the
/// turned lines. Floats are painted over the blocks beside them, and so after these, but read
/// before them; separators after the footnotes and before-floats, and these before columns. Columns
/// are read line by line.
const OTHER_ORDER: [&str; 16] = [
    "column/breaks-and-tables",
    "column/notes-and-floats",
    "column/sections",
    "container/in-rows",
    "container/side-floats",
    "container/window-letter",
    "docbook/article",
    "docbook/book",
    "invoice/sixty-rows",
    "letter/business-letter",
    "notes/before-floats",
    "notes/footnotes",
    "page/markers",
    "page/page-x-of-y",
    "page/region-geometry",
    "report/statistics",
];

/// Pages with something turned, whose content and links the area tree has upright
const TURNED: [(&str, usize); 4] = [
    ("container/in-rows", 0),
    ("container/in-rows", 1),
    ("container/turned", 0),
    ("report/statistics", 2),
];

fn compare(name: &str, [direct, through_tree]: &[Files; 2]) -> Result<usize, String> {
    let [a, b] = [direct, through_tree].map(|files| {
        let mut probe = Probe::load(&files.pdf).expect("test: readable");
        probe.pages = probe.pages.iter().map(without_boxes).collect();
        for (_, page) in TURNED.iter().filter(|(turned, _)| *turned == name) {
            probe.pages[*page].words.clear();
            probe.pages[*page].links.clear();
        }
        probe
    });
    let found = crate::support::probe::differences(&a, &b, NEAR);
    if !found.is_empty() {
        return Err(format!("PDF: {}", found.join("; ")));
    }
    let pages = a.pages.len();
    let counts = [direct, through_tree].map(|files| files.svg.len());
    assert_eq!(counts, [pages; 2]);
    for (index, (a, b)) in direct.svg.iter().zip(&through_tree.svg).enumerate() {
        let is_turned = a.contains("matrix(");
        assert_eq!(is_turned, TURNED.contains(&(name, index)), "{name}");
        if is_turned {
            continue;
        }
        letters("SVG", &svg_letters(a), &svg_letters(b))?;
    }
    let [a, b] = [direct, through_tree].map(|files| ps_pages(&files.ps));
    assert_eq!((a.len(), b.len()), (pages, pages));
    for (index, (a, b)) in a.iter().zip(&b).enumerate() {
        if TURNED.contains(&(name, index)) {
            continue;
        }
        letters("PostScript", &a.letters, &b.letters)?;
        let [a, b] = [a, b].map(|page| (page.marks, page.fitted));
        assert_eq!(a, b);
    }
    // Areas without a clip have no region, so that each block is read for itself and stands
    // apart from the next one.
    let words = |files: &Files| -> Vec<Vec<String>> {
        let pages = files.text.split('\u{C}');
        pages
            .map(|page| page.split_whitespace().map(str::to_owned).collect())
            .collect()
    };
    let (mut a, mut b) = (words(direct), words(through_tree));
    assert_eq!(a != b, OTHER_ORDER.contains(&name), "{name}");
    a.iter_mut().chain(&mut b).for_each(|page| page.sort());
    if a != b {
        return Err(format!("text: {a:?}, {b:?}"));
    }
    Ok(pages)
}

fn compare_corpus(engine: &Engine) {
    let (mut problems, mut pages, mut count) = (Vec::new(), 0, 0);
    for name in documents() {
        let conversion = engine.conversion(Context::default(), POLICY);
        let Some(fo) = tree_of(&name) else { continue };
        let files = both_ways(&conversion, &fo).expect("test: files");
        count += 1;
        match compare(&name, &files) {
            Ok(found) => pages += found,
            Err(problem) => problems.push(format!("{name}: {problem}")),
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(count > 40 && pages > count, "{count} {pages}");
}

#[test]
fn pages_are_the_same_as_through_an_area_tree() {
    compare_corpus(&Engine::default());
}

#[test]
fn pages_with_embedded_fonts_are_the_same_as_through_an_area_tree() {
    compare_corpus(&engine_with_fonts());
}
