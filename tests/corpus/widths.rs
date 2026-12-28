//! The width that layout counts with is the width that a reader of the PDF finds.

#[allow(dead_code)]
#[path = "../../crates/fop-fonts/tests/support/build_font.rs"]
pub mod build_font;

use crate::runner::{convert_new_with, documents, shipped_with, source_of};
use crate::support::content::Glyph;
use crate::support::pipeline::text_runs;
use build_font::FontBuilder;
use fop_context::Context;
use fop_fonts::{FontKey, FontPolicy, FontSetBuilder, StandardFonts};
use fop_layout::{area_line, Area, AreaTree, AreaType};
use fop_render::{Engine, PdfRenderer};
use fop_types::font_metrics::is_invisible;
use fop_types::{Length, Point, Rect, Size};
use std::collections::HashSet;
use std::sync::Arc;

#[test]
fn lines_are_as_wide_in_the_file_as_in_the_layout() {
    compare(&Engine::default());
}

/// The same with fonts that are embedded.
#[test]
fn lines_in_embedded_fonts_are_as_wide_in_the_file_as_in_the_layout() {
    let engine = engine_with_fonts();
    let embedded = compare(&engine);
    assert!(embedded > 3000, "{embedded}");
}

/// Fonts with the names of the standard ones, so that all text of the corpus is in them,
/// but with widths of their own with 1000 units per em, a ligature and kerning.
pub fn engine_with_fonts() -> Engine {
    let families = ["Helvetica", "Times", "Courier"];
    let files = families.iter().zip(1..).flat_map(|(family, seed)| {
        let font = |weight| {
            let start = FontBuilder::new(family).weight(weight);
            let all = (' '..='~').chain('\u{A0}'..='\u{17F}').zip(0..);
            let all = all.filter(|&(c, _)| c != '\u{AD}');
            let font = all.fold(start, |font, (c, number): (char, u32)| {
                font.char(
                    c,
                    301 + ((number * 137 * seed + u32::from(weight)) % 599) as u16,
                )
            });
            let font = font.ligature("fi", 577).ligature("te", 733);
            font.kern('A', 'V', -83).kern('o', 'n', 41).build()
        };
        [font(400), font(700)]
    });
    let context = Context::default();
    let fonts = files.fold(FontSetBuilder::new(), |all, file| {
        all.add_bytes(file.into())
    });
    let (engine, fonts) = {
        let fonts = fonts.build(&context).expect("test: fonts");
        (Engine::new(Arc::clone(&fonts)), fonts)
    };
    assert_eq!(fonts.faces().len(), 6);
    engine
}

/// Every line of the corpus from both engines, each on a page of its own at 10pt from
/// the left edge. A glyph may be 1 mpt and 0.001 em away from its place in the line.
/// Returns the number of glyphs from embedded fonts.
fn compare(engine: &Engine) -> usize {
    let policy = FontPolicy {
        need_embedding: false,
        standard_fonts: StandardFonts::ByName,
    };
    let conversion = engine.conversion(Context::default(), policy);
    let services = conversion.services();
    let size = Size::new(Length::from_pt(2000.0), Length::from_pt(400.0));
    let origin = Point::new(Length::ZERO, Length::ZERO);
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    let mut pages = AreaTree::new();
    let mut empty = Vec::new();
    for name in documents() {
        let fo = source_of(&name);
        // Documents that an engine cannot lay out yet have a mark in the corpus.
        let trees = [
            shipped_with(&fo, services).ok(),
            convert_new_with(&fo, services).ok(),
        ];
        let before = lines.len();
        for area in trees.iter().flatten().flat_map(|tree| tree.iter()) {
            let area = &area.1.area;
            let Some(line) = area_line(area, services).expect("test: not stopped") else {
                continue;
            };
            if !seen.insert(format!("{line:?} {:?}", area.text_content())) {
                continue;
            }
            let page = pages.add_area(Area::new(
                AreaType::Page,
                Rect::from_point_size(origin, size),
            ));
            let mut area: Area = area.clone();
            area.geometry.x = Length::from_pt(10.0);
            area.geometry.y = Length::from_pt(10.0);
            // The areas of the new engine have it in their lines only.
            let mut runs = line.runs.iter();
            let has_spacing = runs.any(|run| run.letter_spacing != Length::ZERO);
            let area = pages.add_area(area);
            pages.append_child(page, area).expect("test: area tree");
            lines.push((name.clone(), line, has_spacing));
        }
        if lines.len() == before {
            empty.push(name);
        }
    }
    let pdf = PdfRenderer::for_conversion(&conversion).render(&pages);
    let pdf = pdf.and_then(|document| document.to_bytes());
    let mut painted: Vec<Vec<Glyph>> = vec![Vec::new(); lines.len()];
    for run in text_runs(&pdf.expect("test: render")) {
        painted[run.page].extend(run.glyphs);
    }

    let mut problems = Vec::new();
    let (mut count, mut embedded) = (0, 0);
    for ((name, line, has_spacing), painted) in lines.iter().zip(&painted) {
        let places: Vec<_> = line
            .positions()
            .filter(|glyph| {
                glyph.cluster_text.is_empty() || !glyph.cluster_text.chars().all(is_invisible)
            })
            .collect();
        let text: String = places.iter().map(|glyph| glyph.cluster_text).collect();
        if places.len() != painted.len() {
            problems.push(format!("{name}: {text:?}: {} glyphs", painted.len()));
            continue;
        }
        for (place, glyph) in places.iter().zip(painted) {
            let limit = 0.001 + 0.001 * place.size.to_pt();
            let off = glyph.start.0 - 10.0 - place.x.to_pt();
            // The invisible glyph for the text of a mark has a width of its own.
            // `advance` has the kerning in it, which the file states as a distance.
            let advance = match place.font {
                FontKey::Standard(_) => place.advance.to_pt(),
                FontKey::Face(id) => {
                    let face = services.fonts.fonts().set().face(id);
                    let units = face.expect("test: face").advance(place.glyph);
                    f64::from(units) / 1000.0 * place.size.to_pt()
                }
            };
            let end = glyph.end.0 - 10.0 - place.x.to_pt() - advance;
            if off.abs() > limit || (!place.missing && end.abs() > limit) {
                problems.push(format!("{name}: {text:?}: {off} {end}"));
            }
            count += 1;
            embedded += usize::from(matches!(place.font, FontKey::Face(_)));
        }
        // Without spacing, nothing comes after the last glyph, unless it is a space in the
        // middle of a justified line: the new engine has an area for each style, and such a
        // space takes its share of what is left.
        if let Some((place, glyph)) = places.last().zip(painted.last()) {
            let off = line.width().to_pt() - (glyph.end.0 - 10.0);
            let limit = 0.001 + 0.001 * place.size.to_pt();
            let ends_inside = line
                .runs
                .iter()
                .all(|run| run.range.end < line.text.len() as u32);
            let has_room = ends_inside && matches!(place.cluster_text, " " | "\u{A0}");
            if !has_spacing && !has_room && !place.missing && off.abs() > limit {
                problems.push(format!("{name}: {text:?}: the width differs by {off}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(lines.len() > 500 && count > 3000, "{} {count}", lines.len());
    println!(
        "{} lines, {count} glyphs, {embedded} of them embedded; without text of their own: {empty:?}",
        lines.len()
    );
    embedded
}
