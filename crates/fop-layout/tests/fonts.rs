//! Text is measured in the font that it is painted with
//!
//! The fonts are made here, so that the widths are known: the expected values are
//! sums over the tables given to the font builder, worked out by hand.

#[allow(dead_code)]
#[path = "../../fop-fonts/tests/support/build_font.rs"]
mod build_font;

use build_font::FontBuilder;
use fop_context::{CancelToken, CollectSink, Context};
use fop_core::{FoTree, FoTreeBuilder};
use fop_fonts::{FontKey, FontPolicy, FontSession, FontSet, FontSetBuilder, StandardFonts};
use fop_layout::layout::{StreamingConfig, StreamingLayoutEngine};
use fop_layout::{Area, AreaTree, AreaType, KnuthPlassBreaker, LayoutEngine, Services};
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use fop_types::{FopError, Length, StopReason};
use std::sync::Arc;

/// What a job has, with the fonts that a test adds
struct Job {
    ctx: Context,
    sink: Arc<CollectSink>,
    fonts: FontSession,
    images: ImageStore,
}

impl Job {
    fn new(fonts: &[Vec<u8>], cancel: &CancelToken) -> Self {
        let sink = Arc::new(CollectSink::default());
        let ctx = Context::builder()
            .sink(sink.clone())
            .cancel_token(cancel.clone())
            .build()
            .expect("test: no deadline is set");
        let mut set = FontSetBuilder::new();
        for font in fonts {
            set = set.add_bytes(font.as_slice().into());
        }
        let set = set.build(&Context::default()).expect("test: fonts");
        let policy = FontPolicy {
            need_embedding: true,
            standard_fonts: StandardFonts::ByName,
        };
        Self {
            ctx,
            sink,
            fonts: FontSession::new(set, policy),
            images: ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
        }
    }

    fn with(font: &FontBuilder) -> Self {
        Self::new(&[font.build()], &CancelToken::default())
    }

    fn services(&self) -> Services<'_> {
        Services {
            ctx: &self.ctx,
            fonts: &self.fonts,
            images: &self.images,
            base: None,
        }
    }

    fn layout(&self, tree: &FoTree) -> AreaTree {
        let engine = LayoutEngine::with_services(self.services());
        engine.layout(tree).expect("test: layout")
    }
}

/// a 500, b 610 and space 250 units wide; 37 less for `ab`, 100 less between `b` and
/// a space
fn font() -> FontBuilder {
    FontBuilder::new("Boxes")
        .char('a', 500)
        .char('b', 610)
        .char(' ', 250)
        .kern('a', 'b', -37)
        .kern('b', ' ', -100)
}

/// A page 200pt wide with this flow in the font `Boxes` at 10pt
fn document(flow: &str) -> FoTree {
    document_in("Boxes", flow)
}

fn document_in(family: &str, flow: &str) -> FoTree {
    let document = format!(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-family="{family}" font-size="10pt">
          <fo:layout-master-set>
            <fo:simple-page-master master-name="p" page-width="200pt" page-height="500pt"><fo:region-body/></fo:simple-page-master>
          </fo:layout-master-set>
          <fo:page-sequence master-reference="p"><fo:flow flow-name="xsl-region-body">{flow}</fo:flow></fo:page-sequence>
        </fo:root>"#
    );
    let builder = FoTreeBuilder::new();
    builder.parse_str(&document).expect("test: document")
}

fn texts(tree: &AreaTree) -> Vec<&Area> {
    let areas = tree.iter().map(|(_, node)| &node.area);
    areas
        .filter(|area| area.area_type == AreaType::Text)
        .collect()
}

fn mpt(value: i32) -> Length {
    Length::from_millipoints(value)
}

/// Text, left edge and width in millipoints
fn places(tree: &AreaTree) -> Vec<(&str, i32, i32)> {
    texts(tree)
        .into_iter()
        .map(|area| {
            let rect = area.geometry;
            let (x, width) = (rect.x.millipoints(), rect.width.millipoints());
            (area_text(area), x, width)
        })
        .collect()
}

fn area_text(area: &Area) -> &str {
    area.text_content().expect("test: text")
}

/// The left edges of the glyphs in millipoints
fn glyphs(area: &Area) -> Vec<i32> {
    let line = area.shaped_line().expect("test: glyphs");
    line.positions()
        .map(|glyph| glyph.x.millipoints())
        .collect()
}

#[test]
fn the_width_of_a_line_is_the_sum_from_the_table_of_its_font() {
    let job = Job::with(&font());
    // ab + kerning = 1073; b before a space 510; space 250; a 500; ba 1110
    // "ab a ba": 1073 - 100 + 250 + 500 + 250 + 1110 = 3083 units
    let tree = job.layout(&document(
        r#"<fo:block>ab a ba</fo:block><fo:block text-align="end">ab a ba</fo:block><fo:block text-align="center">ab</fo:block>"#,
    ));
    assert_eq!(
        places(&tree),
        [
            ("ab a ba", 0, 30_830),
            ("ab a ba", 200_000 - 30_830, 30_830),
            ("ab", (200_000 - 10_730) / 2, 10_730),
        ]
    );
    let line = texts(&tree)[0].shaped_line().expect("test: glyphs");
    assert_eq!(line.width(), mpt(30_830));
    let faces = line.runs.iter().map(|run| run.font);
    assert!(faces.clone().count() > 0);
    assert!(faces.clone().all(|font| matches!(font, FontKey::Face(_))));
    assert_eq!(
        glyphs(texts(&tree)[0]),
        [0, 4630, 9730, 12_230, 17_230, 19_730, 25_830]
    );
    assert!(job.sink.take().is_empty());
}

/// 200 paragraphs of random words, in fonts with random widths and kerning: no text
/// is lost, and each line and each of its glyphs is where the table puts it.
#[test]
fn lines_agree_with_sums_over_random_tables() {
    const LETTERS: [char; 5] = ['a', 'b', 'c', 'd', ' '];
    let mut state: u32 = 1;
    let mut random = |below: u32| {
        // The generator of Numerical Recipes; its upper bits are the better ones.
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 8) % below
    };
    let mut lines_seen = 0;
    for _ in 0..10 {
        let advances = LETTERS.map(|_| 200 + random(600) as i32);
        let kerns = LETTERS.map(|_| LETTERS.map(|_| random(300) as i32 - 150));
        let mut font = FontBuilder::new("Boxes");
        for (left, advance) in advances.into_iter().enumerate() {
            font = font.char(LETTERS[left], advance as u16);
            for (right, kern) in kerns[left].into_iter().enumerate() {
                font = font.kern(LETTERS[left], LETTERS[right], kern as i16);
            }
        }
        let index = |c: char| LETTERS.iter().position(|l| *l == c).expect("test: letter");
        // At 10pt a unit is 10 millipoints. The last sum is the width.
        let sums = |text: &str| -> Vec<i32> {
            let letters: Vec<usize> = text.chars().map(index).collect();
            let mut sums = vec![0];
            for (at, letter) in letters.iter().enumerate() {
                let kern = letters.get(at + 1).map_or(0, |next| kerns[*letter][*next]);
                sums.push(sums[at] + 10 * (advances[*letter] + kern));
            }
            sums
        };
        let mut texts_given = Vec::new();
        for _ in 0..20 {
            let words = (0..1 + random(40)).map(|_| {
                let letters = (0..1 + random(6)).map(|_| LETTERS[random(4) as usize]);
                letters.collect::<String>()
            });
            texts_given.push(words.collect::<Vec<_>>().join(" "));
        }
        let blocks = texts_given.iter();
        let blocks = blocks.map(|text| format!("<fo:block>{text}</fo:block>"));
        let tree = Job::with(&font).layout(&document(&blocks.collect::<String>()));
        for area in texts(&tree) {
            let sums = sums(area_text(area));
            let (width, starts) = sums.split_last().expect("test: a sum");
            assert_eq!(area.width(), mpt(*width), "{}", area_text(area));
            assert_eq!(glyphs(area), starts, "{}", area_text(area));
            lines_seen += 1;
        }
        let laid_out: Vec<_> = texts(&tree).into_iter().map(area_text).collect();
        assert_eq!(laid_out.join(" "), texts_given.join(" "));
    }
    assert!(lines_seen > 400, "{lines_seen}");
}

/// The same document measured in Helvetica, whose a, b and space are 556, 556 and
/// 278 units wide, is broken elsewhere.
#[test]
fn lines_are_broken_by_the_widths_of_the_added_font() {
    let text = "ab ".repeat(40);
    let block = document(&format!("<fo:block>{text}</fo:block>"));
    let job = Job::with(&font());
    let tree = job.layout(&block);
    // n words: n * 1073 + (n - 1) * 150 units; 16 words are 194.18pt wide, and 17
    // would be 206.41pt
    let width = |words: i32| 10 * (words * 1073 + (words - 1) * 150);
    let words = |tree: &AreaTree| -> Vec<i32> {
        let lines = texts(tree);
        let count = |area: &&Area| area_text(area).split(' ').count() as i32;
        lines.iter().map(count).collect()
    };
    let lines = words(&tree);
    assert_eq!(lines.iter().sum::<i32>(), 40);
    assert_eq!(lines.len(), 3);
    for (area, words) in texts(&tree).iter().zip(&lines) {
        assert_eq!(area.width(), mpt(width(*words)));
        assert!(area.width() <= Length::from_pt(200.0));
    }
    // 40 words of 1112 and 39 spaces of 278 units are 553pt: 3 lines, but with at
    // most 14 words in 194.6pt
    let helvetica = LayoutEngine::new().layout(&block).expect("test: layout");
    let lines = words(&helvetica);
    assert_eq!(lines.iter().sum::<i32>(), 40);
    assert!(lines.iter().all(|words| *words <= 14), "{lines:?}");
}

/// Kerning with a space counts only if the space is on the line. Each "ab" that is
/// followed by a space on the line takes 973 + 250 units with it, the last one 1073:
/// 5 of them have 5965 units and 4 have 4742, although each has a space after it in
/// the paragraph.
#[test]
fn a_line_with_kerning_at_its_end_fits_into_the_block() {
    let widths = |width: &str| -> Vec<i32> {
        let job = Job::with(&font());
        let text = "ab ".repeat(8);
        let tree = job.layout(&document(&format!(
            r#"<fo:block end-indent="200pt - {width}">{text}</fo:block>"#
        )));
        let lines = places(&tree).into_iter();
        lines.map(|(_, _, width)| width).collect()
    };
    assert_eq!(widths("59.65pt"), [59_650, 2 * 12_230 + 10_730]);
    assert_eq!(widths("59.64pt"), [47_420, 47_420]);
}

/// U+FFFC stands for an image in the new layout; here it is a character of the user.
#[test]
fn no_character_of_the_text_is_lost() {
    let text = "a\u{fffc}b \u{fffc} so\u{ad}ft e\u{301} \u{5d0}\u{5d1} (x)";
    let tree = LayoutEngine::new().layout(&document(&format!(
        "<fo:block>{text}</fo:block><fo:block><fo:inline>{text}</fo:inline></fo:block>"
    )));
    let tree = tree.expect("test: layout");
    let texts: Vec<_> = texts(&tree).into_iter().map(area_text).collect();
    assert_eq!(texts, [text, text]);
}

/// XSL-FO 1.1 sections 7.17.2 and 7.17.8: between two letters there is
/// letter-spacing. A space has word-spacing instead, half of it on either side.
#[test]
fn spacing_is_part_of_the_width() {
    let block = |align: &str| {
        let block = format!(
            r#"<fo:block text-align="{align}" letter-spacing="2pt" word-spacing="3pt">ab cd</fo:block>"#
        );
        document_in("Courier", &block)
    };
    // 5 characters of 6pt; 2 between a and b, 1 + 1.5 on both sides of the space, 2
    // between c and d
    let tree = LayoutEngine::new().layout(&block("end"));
    let tree = tree.expect("test: layout");
    assert_eq!(places(&tree), [("ab cd", 161_000, 39_000)]);
    assert_eq!(glyphs(texts(&tree)[0]), [0, 8000, 16_500, 25_000, 33_000]);
}

#[test]
fn a_justified_line_has_its_spaces_widened() {
    // 4 words of 7 characters are 186pt wide, 5 would be 234pt
    let text = "aaaaaaa ".repeat(5);
    let block = format!(r#"<fo:block text-align="justify">{text}</fo:block>"#);
    let tree = LayoutEngine::new().layout(&document_in("Courier", &block));
    let tree = tree.expect("test: layout");
    let lines = texts(&tree);
    assert_eq!(lines.len(), 2);
    let line = lines[0].shaped_line().expect("test: glyphs");
    assert_eq!(lines[0].width(), Length::from_pt(200.0));
    assert_eq!(line.width(), Length::from_pt(200.0));
    // The 14pt that are missing go to 3 spaces: a word every 42 + 6 + 14 / 3 pt.
    let starts: Vec<i32> = glyphs(lines[0]).into_iter().step_by(8).collect();
    assert_eq!(starts.len(), 4);
    for (start, expected) in starts.into_iter().zip([0, 52_667, 105_333, 158_000]) {
        assert!((start - expected).abs() <= 1, "{start} {expected}");
    }
    // The last line is not justified.
    let last = lines[1].shaped_line().expect("test: glyphs");
    assert_eq!((lines[1].width(), last.width()), (mpt(42_000), mpt(42_000)));
}

/// Dots at equal distances, the last of which ends within the leader (7.22.5)
#[test]
fn the_dots_of_a_leader_fill_its_width() {
    let block = r#"<fo:block><fo:leader leader-pattern="dots" leader-pattern-width="9pt" leader-length="100%"/></fo:block>"#;
    let tree = LayoutEngine::new().layout(&document_in("Courier", block));
    let tree = tree.expect("test: layout");
    let leader = texts(&tree)[0];
    // 22 patterns of 9pt fit into 200pt; each gets 200pt / 22
    let expected: Vec<i32> = (0..22).map(|dot| dot * 9090).collect();
    assert_eq!(glyphs(leader), expected);
    assert_eq!(area_text(leader), ".".repeat(22));
}

/// 200pt hold 40 dots of 5pt, also if the font moves two dots together.
#[test]
fn the_dots_of_a_leader_are_not_kerned() {
    let font = FontBuilder::new("Boxes")
        .char('.', 500)
        .kern('.', '.', -100);
    let block = r#"<fo:block><fo:leader leader-pattern="dots" leader-length="100%"/></fo:block>"#;
    let tree = Job::with(&font).layout(&document(block));
    let expected: Vec<i32> = (0..40).map(|dot| dot * 5000).collect();
    assert_eq!(glyphs(texts(&tree)[0]), expected);
}

/// Numbers are put into an area that exists already.
#[test]
fn page_numbers_are_measured_too() {
    let numbers = FontBuilder::new("Boxes").chars("?0123456789", 700);
    let job = Job::with(&numbers);
    let tree = job.layout(&document(
        r#"<fo:block id="x"><fo:page-number/></fo:block><fo:block><fo:page-number-citation ref-id="x"/></fo:block><fo:block><fo:page-number-citation ref-id="y"/></fo:block>"#,
    ));
    let lines: Vec<_> = texts(&tree)
        .into_iter()
        .map(|area| {
            let line = area.shaped_line().expect("test: glyphs");
            (area_text(area), line.width().millipoints())
        })
        .collect();
    assert_eq!(lines, [("1", 7000), ("1", 7000), ("??", 14_000)]);
}

/// The columns of an automatic table have the widths of their texts, plus a share
/// of what is left in proportion to them.
#[test]
fn automatic_columns_are_measured_in_the_added_font() {
    let font = FontBuilder::new("Boxes").char('a', 1000).char('b', 3000);
    let cells = ["a", "b"]
        .map(|text| format!("<fo:table-cell><fo:block>{text}</fo:block></fo:table-cell>"));
    let table = format!(
        r#"<fo:table table-layout="auto" width="100%"><fo:table-body><fo:table-row>{}</fo:table-row></fo:table-body></fo:table>"#,
        cells.concat()
    );
    let tree = Job::with(&font).layout(&document(&table));
    let widths: Vec<f64> = tree
        .iter()
        .filter(|(id, _)| {
            let children = tree.children(*id);
            let child = children.first().and_then(|child| tree.get(*child));
            child.is_some_and(|child| {
                let texts = tree.children(children[0]);
                child.area.area_type == AreaType::Block
                    && texts
                        .first()
                        .and_then(|text| tree.get(*text))
                        .is_some_and(|text| text.area.area_type == AreaType::Text)
            })
        })
        .map(|(_, cell)| cell.area.width().to_pt())
        .collect();
    assert_eq!(widths, [50.0, 150.0]);
}

#[test]
fn small_capitals_come_from_the_font_that_has_them() {
    // The substitution of `ab` by one glyph, under the name of another feature
    let mut file = font().ligature("ab", 800).build();
    let tag = file.windows(4).position(|tag| tag == b"liga");
    let tag = tag.expect("test: the feature");
    file[tag..tag + 4].copy_from_slice(b"smcp");
    let job = Job::new(&[file], &CancelToken::default());
    let tree = job.layout(&document(
        r#"<fo:block>ab</fo:block><fo:block font-variant="small-caps">ab</fo:block>"#,
    ));
    assert_eq!(places(&tree), [("ab", 0, 10_730), ("ab", 0, 8000)]);
}

#[test]
fn a_missing_character_is_reported_once() {
    let job = Job::with(&font());
    let tree = job.layout(&document(
        "<fo:block>a\u{416}</fo:block><fo:block>\u{416}b</fo:block>",
    ));
    assert_eq!(texts(&tree).len(), 2);
    let events = job.sink.take();
    let events: Vec<_> = events
        .iter()
        .map(|event| (event.id.as_str(), event.param("code")))
        .collect();
    assert_eq!(events, [("fonts.glyph-missing", Some("U+0416"))]);
}

/// The streaming engine has the same lines, also in nested blocks, which take
/// another way through it.
#[test]
fn both_engines_have_the_same_lines() {
    let text = "ab a ba ".repeat(20);
    let tree = document(&format!(
        r#"<fo:block text-align="justify">{text}</fo:block><fo:block><fo:block>{text}</fo:block></fo:block>"#
    ));
    let job = Job::with(&font());
    let config = StreamingConfig {
        // The body of its pages is 144pt narrower.
        page_width: Length::from_pt(344.0),
        page_height: Length::from_pt(644.0),
        ..StreamingConfig::default()
    };
    let engine = StreamingLayoutEngine::with_services(config, job.services());
    let pages: Result<Vec<_>, _> = engine.layout_streaming(&tree).collect();
    let pages = pages.expect("test: layout");
    let whole = job.layout(&tree);
    let of_pages: Vec<_> = pages.iter().flat_map(places).collect();
    assert!(of_pages.len() > 6);
    assert_eq!(of_pages, places(&whole));
    let glyphs = |tree: &AreaTree| -> Vec<_> { texts(tree).into_iter().map(glyphs).collect() };
    let of_pages: Vec<_> = pages.iter().flat_map(glyphs).collect();
    assert_eq!(of_pages, glyphs(&whole));
}

#[test]
fn layout_stops_with_its_job() {
    let cancel = CancelToken::default();
    let job = Job::new(&[font().build()], &cancel);
    cancel.cancel();
    let tree = document("<fo:block>ab</fo:block>");
    let stopped = |result: Result<_, FopError>| {
        matches!(result, Err(FopError::Stopped(StopReason::Cancelled)))
    };
    let engine = LayoutEngine::with_services(job.services());
    assert!(stopped(engine.layout(&tree).map(drop)));
    let config = StreamingConfig::default();
    let engine = StreamingLayoutEngine::with_services(config, job.services());
    let pages: Result<Vec<_>, _> = engine.layout_streaming(&tree).collect();
    assert!(stopped(pages.map(drop)));
    // The older method has no way to say so, but keeps the text.
    let breaker = KnuthPlassBreaker::with_services(Length::from_pt(9.0), job.services());
    let traits = Default::default();
    assert!(stopped(
        breaker.try_break_into_lines("ab a", &traits).map(drop)
    ));
    assert_eq!(breaker.break_text("ab a", &traits), ["ab a"]);
}

/// All of its fonts are standard fonts, whatever the document asks for.
#[test]
fn the_engine_without_services_needs_no_fonts() {
    let tree = document("<fo:block>ab a</fo:block>");
    let tree = LayoutEngine::new().layout(&tree).expect("test: layout");
    // Helvetica: 556 + 556 + 278 + 556
    assert_eq!(places(&tree), [("ab a", 0, 19_460)]);
    let line = texts(&tree)[0].shaped_line().expect("test: glyphs");
    let standard = FontSet::standard_only();
    for run in &line.runs {
        assert!(matches!(run.font, FontKey::Standard(_)));
        assert_eq!(standard.metrics(run.font).units_per_em, 1000);
    }
}
