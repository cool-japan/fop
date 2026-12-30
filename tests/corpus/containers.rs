//! Containers in each other, in cells and in repeated headers, painted directly in every
//! format: turned, clipped and at places of their own, with links, ids and numbers of later
//! pages in them.
//!
//! What has to be where follows from the page model, whose places the tests of the layout
//! engine compare with a model of the geometry.

use crate::formats::{self, Files, POLICY};
use crate::geometry::{self, intersection, visit, Pages};
use crate::runner::parse;
use crate::support::probe::{Probe, Target};
use fop_context::Context;
use fop_layout::area::{LinkTarget, PageArea, PageNodeKind, PagePoint};
use fop_layout::flow::DocumentLayout;
use fop_render::{Conversion, RasterFormat, RasterRenderer};
use fop_resources::ImageId;
use std::collections::HashMap;
use std::fmt::Write;

/// Two numbers with three decimals make a corner, and sines of `f32` a turned one.
const NEAR: f64 = 0.0025;

const URI: &str = "https://example.org/";

/// A generator of numbers (xorshift)
pub struct Random(pub u64);

impl Random {
    pub fn below(&mut self, limit: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) % limit
    }

    pub fn one_in(&mut self, count: u64) -> bool {
        self.below(count) == 0
    }
}

/// The background of the container `c` and this number, which no other one has
pub fn color_of(number: usize) -> usize {
    0x40_40_40 + (number * 0x35_4b_1d) % 0xb0_b0_b0
}

struct Document {
    random: Random,
    fo: String,
    /// The number of names that are given
    count: usize,
    /// The containers that have begun, whose names are `c` and a number
    ids: Vec<String>,
    /// The names of citations, and what they cite
    cited: Vec<(String, String)>,
}

/// One of those documents
pub fn random_document(seed: u64) -> String {
    Document::new(seed).finish().0
}

impl Document {
    fn new(seed: u64) -> Self {
        Self {
            random: Random(seed * 0x9e37_79b9 + 5),
            fo: String::new(),
            count: 0,
            ids: vec!["end".into()],
            cited: Vec::new(),
        }
    }

    fn write(&mut self, text: std::fmt::Arguments<'_>) {
        self.fo.write_fmt(text).expect("test: written");
    }

    fn number(&mut self) -> usize {
        self.count += 1;
        self.count
    }

    fn some_id(&mut self) -> String {
        let at = self.random.below(self.ids.len() as u64) as usize;
        self.ids[at].clone()
    }

    /// Text, a link or a citation
    fn line(&mut self) {
        let number = self.number();
        match self.random.below(5) {
            0 => {
                let id = self.some_id();
                self.write(format_args!(
                    r#"<fo:block><fo:basic-link internal-destination="{id}">l{number}</fo:basic-link></fo:block>"#
                ));
            }
            1 => self.write(format_args!(
                r#"<fo:block><fo:basic-link external-destination="url({URI})">u{number}</fo:basic-link></fo:block>"#
            )),
            2 => {
                let id = self.some_id();
                self.write(format_args!(
                    r#"<fo:block>q{number}x<fo:page-number-citation ref-id="{id}"/>.</fo:block>"#
                ));
                self.cited.push((format!("q{number}x"), id));
            }
            _ => self.write(format_args!("<fo:block>w{number}</fo:block>")),
        }
    }

    fn content(&mut self, depth: u32) {
        for _ in 0..=self.random.below(3) {
            match self.random.below(8) {
                0..=2 if depth < 4 => self.container(depth, false),
                3 | 4 if depth > 0 && depth < 4 => self.container(depth, true),
                5 if depth < 2 => self.table(depth),
                _ => self.line(),
            }
        }
    }

    fn container(&mut self, depth: u32, is_placed: bool) {
        let number = self.number();
        let turn = 90 * self.random.below(4);
        let color = color_of(number);
        let overflow = if self.random.one_in(3) {
            "hidden"
        } else {
            "visible"
        };
        let align = ["before", "center", "after"][self.random.below(3) as usize];
        let [width, height, across, down] = [70, 60, 40, 30].map(|most| self.random.below(most));
        let (width, height) = (50 + width, 40 + height);
        let place = if is_placed {
            let position = if self.random.one_in(4) {
                "fixed"
            } else {
                "absolute"
            };
            let [x, y] = if self.random.one_in(2) {
                ["left", "top"]
            } else {
                ["right", "bottom"]
            };
            format!(r#"absolute-position="{position}" {x}="{across}pt" {y}="{down}pt""#)
        } else {
            String::new()
        };
        let id = format!("c{number}");
        self.write(format_args!(
            r##"<fo:block-container id="{id}" width="{width}pt" height="{height}pt" background-color="#{color:06x}" reference-orientation="{turn}" overflow="{overflow}" display-align="{align}" {place}>"##
        ));
        self.ids.push(id);
        self.content(depth + 1);
        self.fo.push_str("</fo:block-container>");
    }

    fn table(&mut self, depth: u32) {
        self.fo.push_str(r#"<fo:table table-layout="fixed" width="100%"><fo:table-column column-width="50%" number-columns-repeated="2"/><fo:table-header><fo:table-row><fo:table-cell>"#);
        self.container(3, false);
        self.fo.push_str("</fo:table-cell><fo:table-cell>");
        self.line();
        self.fo
            .push_str("</fo:table-cell></fo:table-row></fo:table-header><fo:table-body>");
        for _ in 0..2 + self.random.below(3) {
            self.fo.push_str("<fo:table-row>");
            for _ in 0..2 {
                self.fo.push_str("<fo:table-cell>");
                self.content(depth + 2);
                self.fo.push_str("</fo:table-cell>");
            }
            self.fo.push_str("</fo:table-row>");
        }
        self.fo.push_str("</fo:table-body></fo:table>");
    }

    /// Several pages, which can be turned as a whole, with such a container above the body
    fn finish(mut self) -> (String, Vec<(String, String)>) {
        let [page, body] = [4, 4].map(|most| 90 * self.random.below(most));
        self.container(3, false);
        let head = std::mem::take(&mut self.fo);
        for _ in 0..6 {
            self.content(0);
        }
        let flow = self.fo;
        let fo = format!(
            r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font="10pt Courier" line-height="12pt">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="p" page-width="320pt" page-height="360pt" reference-orientation="{page}">
      <fo:region-body margin="110pt 10pt 10pt" reference-orientation="{body}"/>
      <fo:region-before extent="110pt"/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="p">
    <fo:static-content flow-name="xsl-region-before">{head}</fo:static-content>
    <fo:flow flow-name="xsl-region-body">{flow}<fo:block id="end">end</fo:block></fo:flow>
  </fo:page-sequence>
</fo:root>"#
        );
        (fo, self.cited)
    }
}

/// A rectangle from the lower left corner of a page 360pt high, from the upper one
pub fn from_top([left, bottom, right, top]: [f64; 4], height: f64) -> [f64; 4] {
    [left, height - top, right, height - bottom]
}

pub fn height(page: &PageArea) -> f64 {
    f64::from(page.size.1) / 1000.0
}

pub fn rect(node: [i32; 4]) -> [f64; 4] {
    node.map(|side| f64::from(side) / 1000.0)
}

/// Links are where their areas are, as far as these can be seen, and lead to the page of the
/// id. Returns how many there are.
pub fn compare_links(
    files: &Files,
    pages: &[PageArea],
    points: &HashMap<&str, &PagePoint>,
) -> usize {
    let probe = Probe::load(&files.pdf).expect("test: readable");
    let mut count = 0;
    for (index, page) in pages.iter().enumerate() {
        let mut expected = Vec::new();
        let mut in_svg = 0;
        visit(page, |node, on_page, clip| {
            let PageNodeKind::Link(target) = &node.kind else {
                return;
            };
            let target = match target {
                LinkTarget::Uri(uri) => Target::Uri(uri.to_string()),
                LinkTarget::Id(id) => {
                    let point = points[&**id];
                    let top = f64::from(point.at.1) / 1000.0;
                    Target::Page(point.page as usize, Some(top))
                }
            };
            in_svg += usize::from(!matches!(target, Target::Page(page, _) if page != index));
            let seen = clip.and_then(|clip| intersection(clip, on_page(rect(node.rect))));
            expected.extend(seen.map(|seen| (from_top(seen, height(page)), target)));
        });
        let found = &probe.pages[index].links;
        assert_eq!(found.len(), expected.len(), "page {index}: {found:?}");
        for (link, (area, target)) in found.iter().zip(&expected) {
            let is_near = link
                .area
                .iter()
                .zip(area)
                .all(|(a, b)| (a - b).abs() < NEAR);
            let is_target = match (&link.target, target) {
                (Target::Page(a, Some(x)), Target::Page(b, Some(y))) => {
                    a == b && (x - y).abs() < NEAR
                }
                (a, b) => a == b,
            };
            assert!(is_near && is_target, "{link:?}: {area:?} {target:?}");
        }
        // A page as SVG has no links to other pages.
        assert_eq!(files.svg[index].matches("<a ").count(), in_svg);
        count += expected.len();
    }
    count
}

/// The id of a container leads to the upper left corner of its box as it is seen on the page,
/// also where the lines around it are turned: a reader shows the page from there on to the
/// right and downwards. Returns how many boxes there are.
pub fn compare_ids(pages: &[PageArea], points: &HashMap<&str, &PagePoint>) -> usize {
    let mut boxes = HashMap::new();
    for page in pages {
        visit(page, |node, on_page, _| {
            if let PageNodeKind::Block(decoration) = &node.kind {
                let color = decoration.style.background.color;
                let [r, g, b] = [color.r, color.g, color.b].map(usize::from);
                let corner = from_top(on_page(rect(node.rect)), height(page));
                // Those of a header are repeated, and the first one counts.
                let color = (r << 16) + (g << 8) + b;
                boxes.entry(color).or_insert((page.index, corner));
            }
        });
    }
    let mut count = 0;
    for (id, point) in points {
        let Some(number) = id.strip_prefix('c') else {
            continue;
        };
        let (page, [left, top, ..]) = boxes[&color_of(number.parse().expect("test: a number"))];
        let [x, y] = [point.at.0, point.at.1].map(|side| f64::from(side) / 1000.0);
        let is_there = (x - left).abs() < NEAR && (y - top).abs() < NEAR;
        assert!(
            page == point.page && is_there,
            "{id}: {point:?}, {page} {left} {top}"
        );
        count += 1;
    }
    count
}

/// Plain text has the words whose middle can be seen.
pub fn compare_text(files: &Files, pages: &[PageArea]) {
    let mut plain = files.text.split('\u{C}');
    for page in pages {
        let plain = plain.next().expect("test: a page");
        visit(page, |node, on_page, clip| {
            let PageNodeKind::Text(run) = &node.kind else {
                return;
            };
            let glyphs = run.line.positions().filter(|glyph| glyph.first_of_cluster);
            let text: String = glyphs.map(|glyph| glyph.cluster_text).collect();
            let [x, _, width, _] = rect(node.rect);
            let middle = [
                x + width / 2.0,
                f64::from(run.baseline) / 1000.0 - 3.0,
                0.0,
                0.0,
            ];
            let [x, y, ..] = on_page(middle);
            let is_in = |[left, bottom, right, top]: [f64; 4]| {
                (left..right).contains(&x) && (bottom..top).contains(&y)
            };
            if clip.is_some_and(is_in) {
                assert!(plain.contains(text.trim()), "{text:?} is not in {plain:?}");
            }
        });
    }
}

/// An SVG image that is one rectangle of this colour. Every colour makes another image.
pub fn figure(number: usize) -> String {
    let color = color_of(number);
    format!(
        r##"<fo:instream-foreign-object><svg xmlns="http://www.w3.org/2000/svg" width="24" height="12"><rect width="24" height="12" fill="#{color:06x}"/></svg></fo:instream-foreign-object>"##
    )
}

/// The colour of a [`figure`]
pub fn figure_color(conversion: &Conversion, image: ImageId) -> Option<[u8; 3]> {
    let source = conversion.services().images.source(image)?;
    let source = std::str::from_utf8(&source).ok()?;
    let (_, digits) = source.split_once("fill=\"#")?;
    let color = u32::from_str_radix(digits.get(..6)?, 16).ok()?;
    let [_, red, green, blue] = color.to_be_bytes();
    Some([red, green, blue])
}

/// The colours of the page model at some points of a page: the last background that is there.
/// Points near an edge or a line of text are left out.
fn sample(conversion: &Conversion, page: &PageArea) -> Vec<([usize; 2], [u8; 3])> {
    let mut fills: Vec<([f64; 4], [u8; 3])> = Vec::new();
    let mut lines = Vec::new();
    visit(page, |node, on_page, clip| {
        let area = clip.and_then(|clip| intersection(clip, on_page(rect(node.rect))));
        let Some(area) = area.map(|area| from_top(area, height(page))) else {
            return;
        };
        match &node.kind {
            PageNodeKind::Block(decoration) => {
                let color = decoration.style.background.color;
                if color.a == 255 {
                    fills.push((area, [color.r, color.g, color.b]));
                }
            }
            PageNodeKind::Image(image) => {
                let color = figure_color(conversion, *image).expect("test: a figure");
                fills.push((area, color));
            }
            PageNodeKind::Text(_) | PageNodeKind::Line { .. } | PageNodeKind::Late(_) => {
                lines.push(area);
            }
            _ => {}
        }
    });
    let mut out = Vec::new();
    let [width, height] = [page.size.0, page.size.1].map(|side| side as usize / 1000);
    for (x, y) in (3..height)
        .step_by(7)
        .flat_map(|y| (3..width).step_by(7).map(move |x| (x, y)))
    {
        let (px, py) = (x as f64 + 0.5, y as f64 + 0.5);
        let is_in = |[left, top, right, bottom]: [f64; 4], more: f64| {
            (left - more..right + more).contains(&px) && (top - more..bottom + more).contains(&py)
        };
        let is_near_edge = |area: [f64; 4]| is_in(area, 1.0) && !is_in(area, -1.0);
        let is_text = lines.iter().any(|&line| is_in(line, 3.0));
        if is_text || fills.iter().any(|&(area, _)| is_near_edge(area)) {
            continue;
        }
        let last = fills.iter().rfind(|(area, _)| is_in(*area, 0.0));
        out.push(([x, y], last.map_or([255; 3], |(_, color)| *color)));
    }
    out
}

/// The standard fonts, and one to draw them with in pictures. Fonts of the system are not
/// used unless somebody asks for them (a decision of the owner for 0.2.0).
pub fn font_for_pictures() -> std::sync::Arc<fop_fonts::FontSet> {
    let letters: String = (' '..='~').collect();
    let font = crate::widths::build_font::FontBuilder::new("Boxes").chars(&letters, 500);
    let fonts = fop_fonts::FontSetBuilder::new().add_bytes(font.build().into());
    fonts.build(&Context::default()).expect("test: fonts")
}

/// Returns how many points of a colour have been compared.
pub fn compare_pixels(conversion: &Conversion, fo: &str, pages: &[PageArea]) -> usize {
    let tree = parse(fo).expect("test: parsed");
    let mut images = Vec::new();
    let renderer = RasterRenderer::new(72).with_conversion(conversion);
    let mut sink = renderer.stream(&tree, RasterFormat::Png, |_, file| {
        images.push(file);
        Ok(())
    });
    DocumentLayout::new(&tree, conversion.services())
        .run(&mut sink)
        .expect("test: painted");
    sink.finish().expect("test: complete");
    assert_eq!(images.len(), pages.len());
    let mut count = 0;
    for (page, image) in pages.iter().zip(images) {
        let decoder = oxiarc_png::Decoder::new(std::io::Cursor::new(image));
        let mut reader = decoder.read_info().expect("test: PNG");
        let (width, channels) = (reader.info().width as usize, reader.info().color_type);
        let channels = channels.samples();
        let size = reader.output_buffer_size().expect("test: a small page");
        let mut samples = vec![0; size];
        reader.next_frame(&mut samples).expect("test: pixels");
        for ([x, y], expected) in sample(conversion, page) {
            let at = (y * width + x) * channels;
            assert_eq!(samples[at..at + 3], expected, "{x} {y} on {}", page.index);
            count += usize::from(expected != [255; 3]);
        }
    }
    count
}

/// Documents with everything in each other
#[test]
fn nested_containers_are_painted_alike_in_every_format() {
    let engine = fop_render::Engine::new(font_for_pictures());
    let (mut boxes, mut turned, mut links) = (0, 0, 0);
    let (mut places, mut pixels, mut numbers) = (0, 0, 0);
    for seed in 1..=25 {
        let (fo, cited) = Document::new(seed).finish();
        let conversion = engine.conversion(Context::default(), POLICY);
        let tree = parse(&fo).expect("test: parsed");
        let mut pages = Pages::default();
        let files = Files::and_pages(&conversion, &tree, &mut pages).expect("test: files");
        let pages = pages.0;
        println!("seed {seed}: {} pages\n{fo}", pages.len());

        formats::compare(&files).expect("test: letters at the same places");
        let [filled, _, turns] = geometry::compare(&conversion, &files, &pages);
        let ids = pages
            .iter()
            .flat_map(|page| page.ids.iter().map(|(id, point)| (&**id, point)));
        let ids: HashMap<&str, &PagePoint> = ids.collect();
        links += compare_links(&files, &pages, &ids);
        places += compare_ids(&pages, &ids);
        compare_text(&files, &pages);
        pixels += compare_pixels(&conversion, &fo, &pages);

        // A word can be broken, but its parts follow each other.
        let runs = crate::support::pipeline::text_runs(&files.pdf);
        let letters = runs
            .iter()
            .flat_map(|run| run.glyphs.iter().map(|glyph| &*glyph.text));
        let letters: String = letters.collect();
        for (name, id) in &cited {
            let page = ids[&**id].page + 1;
            let citation = format!("{name}{page}.");
            assert!(letters.contains(&citation), "{citation} in {letters}");
            numbers += 1;
        }
        boxes += filled;
        turned += turns;
    }
    let counts = [boxes, turned, links, places, pixels, numbers];
    println!("{counts:?}");
    assert!(boxes > 1_000 && turned > 1_000 && links > 700, "{counts:?}");
    assert!(
        places > 500 && pixels > 30_000 && numbers > 300,
        "{counts:?}"
    );
}

/// The same file comes from the harness for corpus documents.
#[test]
fn the_harness_writes_such_documents() {
    let (fo, _) = Document::new(1).finish();
    let pdf = crate::runner::convert(&fo).expect("test: converted");
    assert!(!Probe::load(&pdf).expect("test: readable").pages.is_empty());
}
