//! Documents with everything that takes content out of its place, painted directly in every
//! format: columns and blocks over all of them, footnotes, before-floats, side floats,
//! containers turned to every side and SVG images, in each other as far as they can be.

use crate::containers::{self, color_of, figure, figure_color, from_top, height, rect, Random};
use crate::formats::{self, Files, POLICY};
use crate::geometry::{self, intersection, is_among, visit, Pages};
use crate::runner::parse;
use crate::support::content::{interpret_page, Painted};
use crate::support::object;
use crate::support::pipeline::text_runs;
use crate::written::{ps_pages, svg_filled, Filled};
use fop_context::Context;
use fop_layout::area::{PageArea, PageNodeKind, PagePoint};
use fop_render::Conversion;
use std::collections::HashMap;
use std::fmt::Write;

/// Where on a page something is
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Place {
    /// At the start of the page
    Before,
    /// In the columns, with the floats beside the text
    Flow,
    /// At the end of the page
    Note,
    /// At a place of its own, or around the body
    Own,
}

/// A document. Every word is in it once and ends with a semicolon. Its first letter tells
/// where it belongs: `w` and `s` to the flow, `n` to a footnote, `f` to a before-float.
struct Writer {
    random: Random,
    fo: String,
    count: usize,
    words: Vec<String>,
    /// The places of the containers, by their colours
    places: HashMap<usize, Place>,
    ids: Vec<String>,
    cited: Vec<(String, String)>,
    /// What is written now
    place: Place,
    /// Whether this is in a container, where a footnote cannot always leave the text
    is_inside: bool,
}

/// One of those documents
pub fn random_document(seed: u64) -> String {
    Writer::new(seed).finish().0
}

impl Writer {
    fn new(seed: u64) -> Self {
        Self {
            random: Random(seed * 0x9e37_79b9 + 11),
            fo: String::new(),
            count: 0,
            words: Vec::new(),
            places: HashMap::new(),
            ids: vec!["end".into()],
            cited: Vec::new(),
            place: Place::Flow,
            is_inside: false,
        }
    }

    fn write(&mut self, text: std::fmt::Arguments<'_>) {
        self.fo.write_fmt(text).expect("test: written");
    }

    fn number(&mut self) -> usize {
        self.count += 1;
        self.count
    }

    fn word(&mut self) {
        let letter = match self.place {
            Place::Before => 'f',
            Place::Flow | Place::Own => 'w',
            Place::Note => 'n',
        };
        let word = format!("{letter}{};", self.number());
        self.fo.push_str(&word);
        self.words.push(word);
    }

    /// Writes something at another place.
    fn at(&mut self, place: Place, write: impl FnOnce(&mut Self)) {
        let before = std::mem::replace(&mut self.place, place);
        write(self);
        self.place = before;
    }

    /// One to three lines, and at times a container or a figure
    fn insert(&mut self) {
        for _ in 0..=self.random.below(3) {
            self.fo.push_str("<fo:block>");
            self.word();
            self.fo.push_str("</fo:block>");
        }
        match self.random.below(6) {
            0 => self.container(3, false, 40),
            1 => self.figure(),
            _ => {}
        }
    }

    fn figure(&mut self) {
        let number = self.number();
        self.write(format_args!("<fo:block>{}</fo:block>", figure(number)));
    }

    /// A line with a link, a citation, a figure, a footnote or a float
    fn line(&mut self, depth: u32) {
        self.fo.push_str("<fo:block>");
        let is_text = matches!(self.place, Place::Flow | Place::Own);
        match self.random.below(9) {
            0 => {
                let at = self.random.below(self.ids.len() as u64) as usize;
                let id = self.ids[at].clone();
                self.write(format_args!(
                    r#"<fo:basic-link internal-destination="{id}">"#
                ));
                self.word();
                self.fo.push_str("</fo:basic-link>");
            }
            1 => {
                let at = self.random.below(self.ids.len() as u64) as usize;
                let id = self.ids[at].clone();
                let name = format!("q{}x", self.number());
                self.write(format_args!(
                    r#"{name}<fo:page-number-citation ref-id="{id}"/>."#
                ));
                self.cited.push((name, id));
            }
            2 => {
                let number = self.number();
                self.fo.push_str(&figure(number));
                self.word();
            }
            3 | 4 if is_text => {
                self.word();
                self.fo
                    .push_str("<fo:footnote><fo:inline>*</fo:inline><fo:footnote-body>");
                self.at(Place::Note, Self::insert);
                self.fo.push_str("</fo:footnote-body></fo:footnote>");
            }
            5 if is_text => {
                self.fo.push_str(r#"<fo:float float="before">"#);
                self.at(Place::Before, Self::insert);
                self.fo.push_str("</fo:float>");
                self.word();
            }
            6 if depth == 0 => {
                let side = ["start", "end"][self.random.below(2) as usize];
                self.write(format_args!(r#"<fo:float float="{side}">"#));
                self.container(3, false, 40);
                self.fo.push_str("</fo:float>");
                self.word();
            }
            _ => self.word(),
        }
        self.fo.push_str("</fo:block>");
    }

    fn content(&mut self, depth: u32) {
        for _ in 0..=self.random.below(3) {
            match self.random.below(8) {
                0 | 1 if depth < 4 => self.container(depth, false, 90),
                2 if depth > 0 && depth < 4 => self.container(depth, true, 90),
                3 if depth < 2 => self.table(depth),
                _ => self.line(depth),
            }
        }
    }

    /// A container that is at most `most` wide
    fn container(&mut self, depth: u32, has_place: bool, most: u64) {
        let number = self.number();
        let turn = 90 * self.random.below(4);
        let color = color_of(number);
        let place = if has_place { Place::Own } else { self.place };
        // What is in another container is moved with it.
        let place = if self.is_inside { Place::Own } else { place };
        self.places.insert(color, place);
        let overflow = ["hidden", "visible"][self.random.below(2) as usize];
        let width = most - self.random.below(most / 3);
        let height = 30 + self.random.below(50);
        let position = if has_place {
            let [across, down] = [40, 30].map(|most| self.random.below(most));
            format!(r#"absolute-position="absolute" left="{across}pt" top="{down}pt""#)
        } else {
            String::new()
        };
        let id = format!("c{number}");
        self.write(format_args!(
            r##"<fo:block-container id="{id}" width="{width}pt" height="{height}pt" background-color="#{color:06x}" reference-orientation="{turn}" overflow="{overflow}" {position}>"##
        ));
        self.ids.push(id);
        let was_inside = std::mem::replace(&mut self.is_inside, true);
        if self.place == Place::Flow {
            self.content(depth + 1);
        } else {
            self.line(depth + 1);
        }
        self.is_inside = was_inside;
        self.fo.push_str("</fo:block-container>");
    }

    fn table(&mut self, depth: u32) {
        self.fo.push_str(r#"<fo:table table-layout="fixed" width="100%"><fo:table-column column-width="50%" number-columns-repeated="2"/><fo:table-header><fo:table-row><fo:table-cell><fo:block>head</fo:block></fo:table-cell></fo:table-row></fo:table-header><fo:table-body>"#);
        for _ in 0..2 + self.random.below(3) {
            self.fo.push_str("<fo:table-row>");
            for _ in 0..2 {
                self.fo.push_str("<fo:table-cell>");
                if self.random.one_in(3) {
                    self.container(depth + 2, false, 45);
                } else {
                    self.line(depth + 2);
                    self.line(depth + 2);
                }
                self.fo.push_str("</fo:table-cell>");
            }
            self.fo.push_str("</fo:table-row>");
        }
        self.fo.push_str("</fo:table-body></fo:table>");
    }

    /// Several pages in two columns, which can be turned as a whole
    fn finish(mut self) -> (String, Self) {
        let [page, body] = [4, 4].map(|most| 90 * self.random.below(most));
        for part in 0..8 {
            let spans = part % 3 == 2;
            if spans {
                self.fo.push_str(r#"<fo:block span="all">"#);
            }
            self.content(u32::from(spans));
            self.line(1);
            if spans {
                self.fo.push_str("</fo:block>");
            }
        }
        let flow = std::mem::take(&mut self.fo);
        let separators = ["footnote", "before-float"].map(|name| {
            format!(r#"<fo:static-content flow-name="xsl-{name}-separator"><fo:block line-height="5pt" font-size="4pt">-</fo:block></fo:static-content>"#)
        });
        let separators = separators.concat();
        let fo = format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font="10pt Courier" line-height="12pt">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="p" page-width="400pt" page-height="400pt" reference-orientation="{page}">
      <fo:region-body margin="10pt" column-count="2" column-gap="20pt" reference-orientation="{body}"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="p">{separators}
    <fo:flow flow-name="xsl-region-body">{flow}<fo:block id="end">end</fo:block></fo:flow>
  </fo:page-sequence>
</fo:root>"#
        );
        (fo, self)
    }
}

/// The areas of a page that are in no container, with their places, in the coordinates of the
/// region: footnotes are below the text and before-floats above it, over all columns, and no
/// two of them cover each other. Returns how many there are of each.
fn compare_places(page: &PageArea, places: &HashMap<usize, Place>) -> [usize; 3] {
    let mut areas: Vec<(Place, [f64; 4], String)> = Vec::new();
    let mut end = 0;
    for (number, node) in page.nodes.iter().enumerate() {
        if number < end {
            continue;
        }
        let place = match &node.kind {
            PageNodeKind::Block(decoration) => {
                let color = decoration.style.background.color;
                if color.a == 0 {
                    continue;
                }
                end = node.end as usize;
                let [r, g, b] = [color.r, color.g, color.b].map(usize::from);
                let color = (r << 16) + (g << 8) + b;
                Some((places[&color], format!("{color:06x}")))
            }
            PageNodeKind::Text(run) => {
                let glyphs = run.line.positions().filter(|glyph| glyph.first_of_cluster);
                let text: String = glyphs.map(|glyph| glyph.cluster_text).collect();
                let place = match text.chars().next() {
                    Some('f') => Place::Before,
                    Some('n') => Place::Note,
                    Some('w' | 'q') => Place::Flow,
                    _ => continue,
                };
                Some((place, text))
            }
            _ => None,
        };
        if let Some((place, name)) = place {
            let [x, y, width, height] = rect(node.rect);
            areas.push((place, [x, y, x + width, y + height], name));
        }
    }
    areas.retain(|area| area.0 != Place::Own);
    for (number, a) in areas.iter().enumerate() {
        for b in &areas[number + 1..] {
            // Rounded lengths
            let shared = intersection(a.1, b.1);
            let is_apart = shared.is_none_or(|[l, t, r, b]: [f64; 4]| r - l < 0.01 || b - t < 0.01);
            assert!(is_apart, "page {}: {a:?} {b:?}", page.index);
            let is_in_order = match (a.0, b.0) {
                (Place::Before, Place::Flow | Place::Note) | (Place::Flow, Place::Note) => {
                    a.1[3] < b.1[1] + 0.01
                }
                (Place::Flow | Place::Note, Place::Before) | (Place::Note, Place::Flow) => {
                    b.1[3] < a.1[1] + 0.01
                }
                _ => true,
            };
            assert!(is_in_order, "page {}: {a:?} {b:?}", page.index);
        }
    }
    [Place::Before, Place::Flow, Place::Note]
        .map(|place| areas.iter().filter(|area| area.0 == place).count())
}

/// The rectangle of each figure is where its area is, in the colour of the figure. Returns how
/// many there are.
fn compare_figures(conversion: &Conversion, files: &Files, pages: &[PageArea]) -> usize {
    let document = object::Document::load(&files.pdf).expect("test: read");
    let objects = document.pages().expect("test: pages");
    let ps = ps_pages(&files.ps);
    let mut count = 0;
    for (index, page) in pages.iter().enumerate() {
        let painted = interpret_page(&document, index, &objects[index]).expect("test: content");
        let pdf = painted.into_iter().filter_map(|item| match item {
            Painted::Rect { fill, rect, .. } | Painted::Shape { fill, rect, .. } => {
                let [x, y, width, height] = rect;
                // The reader does not end what is painted at the edges of the page.
                let page = [
                    0.0,
                    0.0,
                    f64::from(page.size.0) / 1000.0,
                    self::height(page),
                ];
                let bounds = intersection([x, y, x + width, y + height], page)?;
                Some(Filled {
                    color: fill,
                    bounds,
                })
            }
            _ => None,
        });
        let pdf: Vec<Filled> = pdf.collect();
        let svg = svg_filled(&files.svg[index]);
        visit(page, |node, on_page, clip| {
            let PageNodeKind::Image(image) = node.kind else {
                return;
            };
            let color = figure_color(conversion, image).expect("test: a figure");
            let color = color.map(|part| f64::from(part) / 255.0);
            let area = on_page(rect(node.rect));
            let [left, bottom, right, top] = area;
            let mut sides = [right - left, top - bottom];
            sides.sort_by(f64::total_cmp);
            // 24 x 12 pixels
            assert!((sides[0] - 9.0).abs() < 0.003 && (sides[1] - 18.0).abs() < 0.003);
            assert!(is_among(&svg, color, area), "SVG {area:?}: {svg:#?}");
            let ps = &ps[index].filled;
            assert!(is_among(ps, color, area), "PostScript {area:?}: {ps:#?}");
            // The reader of PDF has what a clip leaves.
            let seen = clip.and_then(|clip| intersection(clip, area));
            let is_in_pdf = seen.is_none_or(|seen| is_among(&pdf, color, seen));
            let place = from_top(area, height(page));
            assert!(is_in_pdf, "PDF {area:?} {place:?} {seen:?}: {pdf:#?}");
            count += 1;
        });
    }
    count
}

#[test]
fn everything_together_is_painted_alike_in_every_format() {
    let engine = fop_render::Engine::new(containers::font_for_pictures());
    let mut counts = [0; 9];
    for seed in 1..=30 {
        let (fo, writer) = Writer::new(seed).finish();
        println!("seed {seed}\n{fo}");
        let conversion = engine.conversion(Context::default(), POLICY);
        let tree = parse(&fo).expect("test: parsed");
        let mut pages = Pages::default();
        let files = Files::and_pages(&conversion, &tree, &mut pages).expect("test: files");
        let pages = pages.0;

        formats::compare(&files).expect("test: letters at the same places");
        let [boxes, ..] = geometry::compare(&conversion, &files, &pages);
        let ids = pages
            .iter()
            .flat_map(|page| page.ids.iter().map(|(id, point)| (&**id, point)));
        let ids: HashMap<&str, &PagePoint> = ids.collect();
        let links = containers::compare_links(&files, &pages, &ids);
        containers::compare_ids(&pages, &ids);
        containers::compare_text(&files, &pages);
        let pixels = containers::compare_pixels(&conversion, &fo, &pages);
        let figures = compare_figures(&conversion, &files, &pages);

        // A word can be broken, but its parts follow each other.
        let runs = text_runs(&files.pdf);
        let letters = runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|glyph| &*glyph.text));
        let letters: String = letters.collect();
        for word in &writer.words {
            assert_eq!(letters.matches(&**word).count(), 1, "{word} in {letters}");
        }
        for (name, id) in &writer.cited {
            let citation = format!("{name}{}.", ids[&**id].page + 1);
            assert!(letters.contains(&citation), "{citation} in {letters}");
        }
        let mut places = [0; 3];
        for page in &pages {
            let found = compare_places(page, &writer.places);
            places = std::array::from_fn(|place| places[place] + found[place]);
        }
        let [before, flow, notes] = places;
        let found = [
            pages.len(),
            boxes,
            links,
            pixels,
            figures,
            before,
            flow,
            notes,
            writer.cited.len(),
        ];
        counts = std::array::from_fn(|number| counts[number] + found[number]);
    }
    println!("{counts:?}");
    let least = [100, 700, 200, 8_000, 300, 400, 1_000, 900, 250];
    let is_enough = counts
        .iter()
        .zip(least)
        .all(|(count, least)| *count >= least);
    assert!(is_enough, "{counts:?}");
}
