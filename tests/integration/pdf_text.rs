//! Text in PDF files: face, colour, spacing, position, embedding and links.
//!
//! Positions and widths are worked out from the FO document and the AFM files,
//! or from the tables of the embedded font, and compared with what the
//! interpreter in `tests/support` reads from the file.

use crate::support::content::{Painted, TextRun};
use crate::support::object::Document;
use crate::support::pipeline::{for_both, painted_pages, run, text_runs};
use crate::support::probe::{Probe, Target};
use crate::support::std14;
use fop_context::Context;
use fop_core::FoTreeBuilder;
use fop_fonts::{FontPolicy, FontSetBuilder, StandardFonts};
use fop_layout::area::{TextDecoration, TraitSet};
use fop_layout::{Area, AreaTree, AreaType, LayoutEngine};
use fop_render::{Engine, PdfRenderer};
use fop_types::font_metrics::{win_ansi_code, StandardFont};
use fop_types::{Color, Length, Point, Rect, Size};
use read_fonts::{FontRef, TableProvider};
use std::io::Cursor;
use std::path::Path;

/// 300pt wide and 200pt high with margins of 20pt.
fn document(flow: &str) -> String {
    format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
             <fo:layout-master-set>
               <fo:simple-page-master master-name="p" page-width="300pt" page-height="200pt"
                                      margin="20pt">
                 <fo:region-body/>
               </fo:simple-page-master>
             </fo:layout-master-set>
             <fo:page-sequence master-reference="p">
               <fo:flow flow-name="xsl-region-body">{flow}</fo:flow>
             </fo:page-sequence>
           </fo:root>"#
    )
}

const DEJAVU_SANS: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";

fn render_with_dejavu(fo: &str) -> Vec<u8> {
    let path = Path::new(DEJAVU_SANS);
    assert!(path.exists(), "install fonts-dejavu-core");
    let context = Context::default();
    let fonts = FontSetBuilder::new().add_file(path).build(&context);
    let engine = Engine::new(fonts.expect("test: fonts"));
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::ByName,
    };
    let conversion = engine.conversion(context, policy);
    let arena = FoTreeBuilder::new()
        .parse(Cursor::new(fo.as_bytes()))
        .expect("test: parse");
    let tree = LayoutEngine::with_services(conversion.services()).layout(&arena);
    PdfRenderer::for_conversion(&conversion)
        .render_with_fo(&tree.expect("test: layout"), &arena)
        .and_then(|doc| doc.to_bytes())
        .expect("test: render")
}

fn end(run: &TextRun) -> f64 {
    run.glyphs.last().expect("test: glyphs").end.0
}

fn assert_near(found: f64, expected: f64, what: &str) {
    assert!(
        (found - expected).abs() < 0.02,
        "{what}: {found}, expected {expected}"
    );
}

/// The widths used for layout and painting agree with an independent source, the
/// AFM files of the metric-compatible URW fonts.
#[test]
fn standard_widths_agree_with_the_urw_fonts() {
    for font in StandardFont::ALL {
        let Some(expected) = std14::widths(font.name()) else {
            assert!(font.is_symbolic(), "{}", font.name());
            continue;
        };
        let widths = font.widths();
        for c in (0..=0xFFFF).filter_map(char::from_u32) {
            if let Some(code) = win_ansi_code(c).map(usize::from) {
                assert_eq!(
                    f64::from(widths[code]),
                    expected[code],
                    "{} {c:?}",
                    font.name()
                );
            }
        }
    }
}

#[test]
fn text_is_painted_in_its_colour_and_face() {
    let fo = document(
        r##"<fo:block font-family="Times" font-weight="700" color="#ff0000">red</fo:block>
            <fo:block font-family="monospace" color="#0000ff">blue</fo:block>
            <fo:block font-family="Helvetica">black</fo:block>
            <fo:block>default</fo:block>
            <fo:list-block><fo:list-item>
              <fo:list-item-label><fo:block font-family="Courier" color="#00ff00">1.</fo:block>
              </fo:list-item-label>
              <fo:list-item-body start-indent="body-start()">
                <fo:block font-weight="700">item</fo:block></fo:list-item-body>
            </fo:list-item></fo:list-block>"##,
    );
    for_both(&fo, |name, pdf| {
        let runs = text_runs(pdf);
        for (text, font, fill) in [
            ("red", "Times-Bold", [1.0, 0.0, 0.0]),
            ("blue", "Courier", [0.0, 0.0, 1.0]),
            ("black", "Helvetica", [0.0; 3]),
            // XSL-FO leaves the initial value of font-family to the processor; FOP
            // has serif, and measures so.
            ("default", "Times-Roman", [0.0; 3]),
            ("1.", "Courier", [0.0, 1.0, 0.0]),
            ("item", "Times-Bold", [0.0; 3]),
        ] {
            let run = run(&runs, text);
            assert_eq!(
                (run.font.as_str(), run.fill),
                (font, fill),
                "{name}: {text}"
            );
        }
    });
}

/// The baseline is `(line-height + (ascender + descender) x size) / 2` below the
/// upper edge of the line (XSL-FO 1.1, 4.5 and 7.16.4).
#[test]
fn the_leading_is_split_above_and_below_the_text() {
    let fo = document(
        r#"<fo:block font-family="Helvetica" font-size="10pt" line-height="30pt">Hel</fo:block>
           <fo:block font-family="Times" font-size="20pt" line-height="20pt">Tim</fo:block>"#,
    );
    for_both(&fo, |name, pdf| {
        // The streaming engine ignores the page master and uses A4 with 1in.
        let top = if name == "standard" { 180.0 } else { 769.89 };
        let runs = text_runs(pdf);
        // Helvetica.afm: 718, -207. Times-Roman.afm: 683, -217
        let below = |y: f64, height: f64, extent: f64| y - (height + extent) / 2.0;
        assert_near(run(&runs, "Hel").y, below(top, 30.0, 5.11), name);
        assert_near(run(&runs, "Tim").y, below(top - 30.0, 20.0, 9.32), name);
    });
}

/// ISO 32000-1, 9.3.1: spacing persists until it is changed.
#[test]
fn spacing_ends_with_its_text() {
    let fo = document(
        r#"<fo:block font-family="Helvetica" font-size="10pt" letter-spacing="3pt"
                     word-spacing="5pt">a b</fo:block>
           <fo:block font-family="Helvetica" font-size="10pt">c d</fo:block>"#,
    );
    for_both(&fo, |name, pdf| {
        let runs = text_runs(pdf);
        let start = |c: &str| {
            let glyphs = runs.iter().flat_map(|run| &run.glyphs);
            let hit = glyphs.clone().find(|glyph| glyph.text == c);
            hit.unwrap_or_else(|| panic!("{name}: no {c}")).start.0
        };
        // Helvetica.afm: a 556, c 500, space 278. Letters have half of their
        // letter-spacing on either side (XSL-FO 1.1, 7.17.2), and a space has its
        // word-spacing instead (7.17.8). Layout measures the same.
        assert_near(start("b") - start("a"), 5.56 + 2.78 + 3.0 + 5.0, name);
        assert_near(start("d") - start("c"), 5.0 + 2.78, name);
    });
}

/// XSL-FO 1.1, 7.16.9: all lines but the last are as wide as the region.
#[test]
fn justified_lines_end_at_the_right_edge() {
    let words = "justified text has to reach both of the edges ".repeat(8);
    for family in ["Times", "Helvetica"] {
        let fo = document(&format!(
            r#"<fo:block font-family="{family}" font-size="11pt" text-align="justify">{words}</fo:block>"#
        ));
        for_both(&fo, |name, pdf| {
            // A4 with margins of 1in in the streaming engine
            let edge = if name == "standard" { 280.0 } else { 523.276 };
            let mut lines: Vec<(f64, f64)> = Vec::new();
            for run in text_runs(pdf) {
                match lines.last_mut() {
                    Some((y, right)) if *y == run.y => *right = right.max(end(&run)),
                    _ => lines.push((run.y, end(&run))),
                }
            }
            assert!(lines.len() >= 3, "{name}: {lines:?}");
            let (last, full) = lines.split_last().expect("test: lines");
            for (_, right) in full {
                assert_near(*right, edge, name);
            }
            assert!(
                last.1 < edge - 5.0,
                "{name}: the last line is not stretched"
            );
        });
    }
}

/// XSL-FO 1.1, 7.22.5: the dots repeat all over the leader, here the region.
#[test]
fn dot_leaders_fill_their_area() {
    let fo = document(
        r#"<fo:block font-family="Helvetica" font-size="10pt">
             <fo:leader leader-pattern="dots" leader-pattern-width="6.5pt"/></fo:block>"#,
    );
    let pdf = crate::support::pipeline::standard_pdf(&fo);
    let dots: Vec<f64> = text_runs(&pdf)
        .iter()
        .flat_map(|run| run.glyphs.iter())
        .filter(|glyph| glyph.text == ".")
        .map(|glyph| glyph.start.0)
        .collect();
    assert_eq!(dots.len(), 40);
    for (i, x) in dots.iter().enumerate() {
        assert_near(*x, 20.0 + 6.5 * i as f64, "dot");
    }
}

/// Dots that are wider than the pattern do not run past the end of the leader.
#[test]
fn dot_leaders_stay_inside_their_area() {
    let fo = document(
        r#"<fo:block font-family="Helvetica" font-size="40pt">
             <fo:leader leader-pattern="dots" leader-pattern-width="1pt"/></fo:block>"#,
    );
    let runs = text_runs(&crate::support::pipeline::standard_pdf(&fo));
    let dots: Vec<_> = runs.iter().flat_map(|run| &run.glyphs).collect();
    // Helvetica.afm: the period is 278 wide, 11.12pt here; 23 of them fit in 260pt.
    assert_eq!(dots.len(), 23);
    let right = dots.last().expect("test: dots").start.0 + 11.12;
    assert!(right <= 280.0, "the last dot ends at {right}");
}

#[test]
fn characters_of_the_symbolic_fonts_can_be_extracted() {
    let fo = document(r#"<fo:block font-family="Times" font-size="10pt">x ≤ α ✓</fo:block>"#);
    for_both(&fo, |name, pdf| {
        let runs = text_runs(pdf);
        for (text, font) in [("≤", "Symbol"), ("α", "Symbol"), ("✓", "ZapfDingbats")] {
            assert_eq!(run(&runs, text).font, font, "{name}");
        }
        let text: String = runs.iter().map(|run| run.text.as_str()).collect();
        assert_eq!(text, "x ≤ α ✓", "{name}");
    });
}

/// An embedded font: text, widths and word spacing, which has to be made of
/// single adjustments (ISO 32000-1, 9.3.3).
#[test]
fn embedded_fonts_are_shown_with_their_own_glyphs_and_widths() {
    let pdf = render_with_dejavu(&document(
        r#"<fo:block font-family="DejaVuSans" font-size="10pt" word-spacing="7pt"
             >iW Ж</fo:block>
           <fo:block font-family="Times" font-size="10pt">Aж</fo:block>"#,
    ));
    let data = std::fs::read(DEJAVU_SANS).expect("test: font");
    let font = FontRef::new(&data).expect("test: font");
    let units_per_em = font.head().expect("test: font").units_per_em();
    let (cmap, hmtx) = (font.cmap().expect("test"), font.hmtx().expect("test"));
    let advance = |c: char| {
        let glyph = cmap.map_codepoint(c).expect("test: glyph");
        let units = hmtx.advance(glyph).expect("test: advance");
        f64::from(units) / f64::from(units_per_em) * 10.0
    };
    let runs = text_runs(&pdf);
    let glyphs: Vec<_> = runs.iter().flat_map(|run| run.glyphs.clone()).collect();
    let text: String = glyphs.iter().map(|glyph| glyph.text.as_str()).collect();
    assert_eq!(text, "iW ЖAж");
    let mut x = 20.0;
    for (glyph, c) in glyphs.iter().zip("iW Ж".chars()) {
        // Half of the word-spacing is on either side of the space (XSL-FO 1.1, 7.17.8).
        let half = if c == ' ' { 3.5 } else { 0.0 };
        assert_near(glyph.start.0, x + half, &format!("{c:?}"));
        x += advance(c) + 2.0 * half;
    }
    // The font that is configured helps out where Times has no glyph.
    assert_eq!(runs.last().expect("test: runs").font, "DejaVuSans");
    // Two texts share one small font program.
    assert!(pdf.len() < 15_000, "{} bytes", pdf.len());
}

/// A page with one text area of 100pt by 20pt at (10, 10).
fn render_text(text: &str, traits: TraitSet) -> Vec<Painted> {
    let rect = |x, y, w, h| {
        let (x, y) = (Length::from_pt(x), Length::from_pt(y));
        let size = Size::new(Length::from_pt(w), Length::from_pt(h));
        Rect::from_point_size(Point::new(x, y), size)
    };
    let mut tree = AreaTree::new();
    let page = tree.add_area(Area::new(AreaType::Page, rect(0.0, 0.0, 200.0, 100.0)));
    let area = Area::text(rect(10.0, 10.0, 100.0, 20.0), text.to_string()).with_traits(traits);
    let area = tree.add_area(area);
    tree.append_child(page, area).expect("test: area tree");
    let pdf = PdfRenderer::new()
        .render(&tree)
        .and_then(|doc| doc.to_bytes())
        .expect("test: render");
    painted_pages(&pdf).concat()
}

fn helvetica(size: f64) -> TraitSet {
    TraitSet {
        font_family: Some("Helvetica".to_string()),
        font_size: Some(Length::from_pt(size)),
        ..TraitSet::default()
    }
}

/// XSL-FO 1.1, 7.17.4: lines in the colour of the text and as long as it.
#[test]
fn text_decoration_is_painted() {
    let painted = render_text(
        "aa",
        TraitSet {
            color: Some(Color::RED),
            text_decoration: Some(TextDecoration {
                underline: true,
                overline: true,
                line_through: true,
            }),
            ..helvetica(10.0)
        },
    );
    let lines: Vec<([f64; 3], [f64; 4])> = painted
        .iter()
        .filter_map(|op| match op {
            Painted::Rect { fill, rect, .. } => Some((*fill, *rect)),
            _ => None,
        })
        .collect();
    let baseline = 90.0 - (20.0 + 5.11) / 2.0;
    // Helvetica.afm: UnderlinePosition -100, UnderlineThickness 50, Ascender 718,
    // XHeight 523; the letters are 556 wide.
    let centres = [-1.0, 7.18 + 0.5, 2.61];
    assert_eq!(lines.len(), centres.len());
    for ((fill, [x, y, w, h]), centre) in lines.into_iter().zip(centres) {
        assert_eq!(fill, [1.0, 0.0, 0.0]);
        assert_near(x, 10.0, "left end");
        assert_near(w, 11.12, "length");
        assert_near(h, 0.5, "thickness");
        assert_near(y + h / 2.0, baseline + centre, "centre");
    }
}

#[test]
fn baseline_shift_moves_the_text() {
    let y = |shift| {
        let traits = TraitSet {
            baseline_shift: shift,
            ..helvetica(10.0)
        };
        render_text("x", traits)
            .into_iter()
            .find_map(|op| match op {
                Painted::Text(run) => Some(run.y),
                _ => None,
            })
            .expect("test: text")
    };
    assert_near(y(Some(0.5)) - y(None), 5.0, "superscript");
    assert_near(y(Some(-0.3)) - y(None), -3.0, "subscript");
}

#[test]
fn transparent_text_is_invisible_but_there() {
    let traits = TraitSet {
        color: Some(Color::TRANSPARENT),
        ..helvetica(10.0)
    };
    let runs: Vec<TextRun> = render_text("ghost", traits)
        .into_iter()
        .filter_map(|op| match op {
            Painted::Text(run) => Some(run),
            _ => None,
        })
        .collect();
    assert!(!run(&runs, "ghost").visible);
}

/// The destination is the URI without the syntax of `url()`, and the rectangle
/// covers the text only.
#[test]
fn external_links_lead_to_their_uri() {
    for (value, uri) in [
        ("url(https://example.org/a)", "https://example.org/a"),
        (
            "url('ftp://example.org/ä b')",
            "ftp://example.org/%C3%A4%20b",
        ),
        ("tel:+4912345", "tel:+4912345"),
        ("url(page.html)", "page.html"),
    ] {
        let fo = document(&format!(
            r#"<fo:block><fo:basic-link font-family="Courier" font-size="10pt"
                 external-destination="{value}">link</fo:basic-link></fo:block>"#
        ));
        // The layout of the streaming engine has no links.
        let pdf = crate::support::pipeline::standard_pdf(&fo);
        let probe = Probe::load(&pdf).expect("test: readable PDF");
        let [link] = probe.pages[0].links.as_slice() else {
            panic!("{value}: {:?}", probe.pages[0].links);
        };
        assert_eq!(link.target, Target::Uri(uri.to_string()));
        // Four letters of 6pt
        assert_near(link.area[2] - link.area[0], 24.0, value);
        let left = run(&text_runs(&pdf), "link").glyphs[0].start.0;
        assert_near(link.area[0], left, value);
    }
}

/// ISO 32000-1, 7.9.2.2: titles are text strings, not UTF-8. An external bookmark
/// has a URI action.
#[test]
fn bookmarks_have_readable_titles_and_external_destinations() {
    let fo = document("<fo:block>text</fo:block>").replace(
        "<fo:page-sequence",
        r#"<fo:bookmark-tree>
             <fo:bookmark external-destination="url('https://example.org/x')">
               <fo:bookmark-title>Übersicht (目次)</fo:bookmark-title>
             </fo:bookmark>
           </fo:bookmark-tree>
           <fo:page-sequence"#,
    );
    let pdf = crate::support::pipeline::standard_pdf(&fo);
    assert!(Document::load(&pdf).is_ok());
    let outline = Probe::load(&pdf).expect("test: readable PDF").outline;
    assert_eq!(outline.len(), 1);
    assert_eq!(outline[0].title, "Übersicht (目次)");
    let uri = Target::Uri("https://example.org/x".to_string());
    assert_eq!(outline[0].target, Some(uri));
}

/// XSL-FO 1.1, 7.23.6 and 6.11.1: links and bookmarks lead to the first area of
/// the element, on its page.
#[test]
fn internal_links_and_bookmarks_lead_to_their_element() {
    let fo = document(
        r#"<fo:block><fo:basic-link internal-destination="there">go</fo:basic-link></fo:block>
           <fo:block break-before="page" line-height="30pt">before</fo:block>
           <fo:block id="there">there</fo:block>"#,
    )
    .replace(
        "<fo:page-sequence",
        r#"<fo:bookmark-tree><fo:bookmark internal-destination="there">
             <fo:bookmark-title>There</fo:bookmark-title>
           </fo:bookmark></fo:bookmark-tree>
           <fo:page-sequence"#,
    );
    let pdf = crate::support::pipeline::standard_pdf(&fo);
    let probe = Probe::load(&pdf).expect("test: readable PDF");
    // On the second page, below 20pt of margin and 30pt of the block before it
    let there = Target::Page(1, Some(50.0));
    assert_eq!(probe.pages[0].links[0].target, there);
    assert_eq!(probe.outline[0].target, Some(there));
}

/// The element can be of any kind, and may be inside others.
#[test]
fn links_lead_to_every_kind_of_element() {
    let targets = [
        "block", "nested", "cell", "table", "list", "item", "body", "label",
    ];
    let links: String = targets
        .iter()
        .map(|id| format!(r#"<fo:block font-size="5pt"><fo:basic-link internal-destination="{id}">to-{id}</fo:basic-link></fo:block>"#))
        .collect();
    let bookmarks: String = targets
        .iter()
        .map(|id| format!(r#"<fo:bookmark internal-destination="{id}"><fo:bookmark-title>{id}</fo:bookmark-title></fo:bookmark>"#))
        .collect();
    let fo = document(&format!(
        r#"{links}
           <fo:block break-before="page" id="block" line-height="20pt">a</fo:block>
           <fo:wrapper color="red"><fo:block line-height="20pt">
             <fo:block id="nested" line-height="20pt">b</fo:block></fo:block></fo:wrapper>
           <fo:table id="table" table-layout="fixed" width="100%"><fo:table-body><fo:table-row>
             <fo:table-cell><fo:block id="cell">c</fo:block></fo:table-cell>
           </fo:table-row></fo:table-body></fo:table>
           <fo:list-block id="list" break-before="page"><fo:list-item id="item">
             <fo:list-item-label id="label" end-indent="label-end()"><fo:block>1</fo:block></fo:list-item-label>
             <fo:list-item-body id="body" start-indent="body-start()"><fo:block>d</fo:block></fo:list-item-body>
           </fo:list-item></fo:list-block>"#
    ))
    .replace(
        "<fo:page-sequence",
        &format!("<fo:bookmark-tree>{bookmarks}</fo:bookmark-tree><fo:page-sequence"),
    );
    let probe = Probe::load(&crate::support::pipeline::standard_pdf(&fo)).expect("test: PDF");
    // Below the margin of 20pt and the lines of 20pt before the element
    let expected = [
        (1, 20.0),
        (1, 40.0),
        (1, 60.0),
        (1, 60.0),
        (2, 20.0),
        (2, 20.0),
        (2, 20.0),
        (2, 20.0),
    ];
    assert_eq!(probe.pages[0].links.len(), targets.len());
    for (i, (page, top)) in expected.into_iter().enumerate() {
        let target = Target::Page(page, Some(top));
        assert_eq!(probe.pages[0].links[i].target, target, "{}", targets[i]);
        assert_eq!(probe.outline[i].target, Some(target), "{}", targets[i]);
    }
}

/// XSL-FO 1.1, 7.22.4: the pattern is at least as wide as a dot. A width of zero
/// used to end the program.
#[test]
fn dot_leaders_with_a_pattern_width_of_zero() {
    let fo = document(
        r#"<fo:block font-family="Helvetica" font-size="10pt">
             <fo:leader leader-pattern="dots" leader-pattern-width="0pt"/></fo:block>"#,
    );
    let runs = text_runs(&crate::support::pipeline::standard_pdf(&fo));
    let dots = runs.iter().flat_map(|run| &run.glyphs).count();
    // Helvetica.afm: the period is 278 wide, 2.78pt here; 93 of them fit in 260pt.
    assert_eq!(dots, 93);
}
