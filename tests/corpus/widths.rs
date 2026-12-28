//! The width that layout counts with is the width that a reader of the PDF finds.

use crate::runner::{convert_new_with, documents, shipped_with, source_of};
use crate::support::content::Glyph;
use crate::support::pipeline::text_runs;
use fop_context::Context;
use fop_fonts::{FontPolicy, StandardFonts};
use fop_layout::{area_line, Area, AreaTree, AreaType};
use fop_render::{Engine, PdfRenderer};
use fop_types::font_metrics::is_invisible;
use fop_types::{Length, Point, Rect, Size};
use std::collections::HashSet;

/// Every line of the corpus from both engines, each on a page of its own at 10pt from
/// the left edge. A glyph may be 1 mpt and 0.001 em away from its place in the line.
#[test]
fn lines_are_as_wide_in_the_file_as_in_the_layout() {
    let engine = Engine::default();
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
            let has_spacing = area
                .traits
                .letter_spacing
                .is_some_and(|s| s != Length::ZERO);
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
    let mut count = 0;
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
            let end = glyph.end.0 - 10.0 - (place.x + place.advance).to_pt();
            if off.abs() > limit || (!place.missing && end.abs() > limit) {
                problems.push(format!("{name}: {text:?}: {off} {end}"));
            }
            count += 1;
        }
        // Without spacing, nothing comes after the last glyph.
        if let Some((place, glyph)) = places.last().zip(painted.last()) {
            let off = line.width().to_pt() - (glyph.end.0 - 10.0);
            let limit = 0.001 + 0.001 * place.size.to_pt();
            if !has_spacing && !place.missing && off.abs() > limit {
                problems.push(format!("{name}: {text:?}: the width differs by {off}"));
            }
        }
    }
    assert!(problems.is_empty(), "{}", problems.join("\n"));
    assert!(lines.len() > 500 && count > 3000, "{} {count}", lines.len());
    println!(
        "{} lines, {count} glyphs; without text of their own: {empty:?}",
        lines.len()
    );
}
