//! The last page of a sequence, if its body has a width of its own

use super::breaks::{all_words, document, ids, shape, words, LAST};
use super::support::Rng;
use super::text::Job;
use crate::area::PageArea;
use crate::flow::inline::collect::WORK;
use fop_context::Severity;
use fop_core::FoTreeBuilder;

/// The width of the body of each page
fn widths(pages: &[PageArea]) -> Vec<u32> {
    let width = |page: &PageArea| page.size.0.unsigned_abs() / 1_000 - 20;
    pages.iter().map(width).collect()
}

/// Lines that are short at both widths do not become more or fewer.
#[test]
fn short_paragraphs_are_as_high_on_a_narrow_last_page() {
    for (normal, last) in [(100, 60), (60, 100)] {
        let masters = [("a", normal, 120), ("b", last, 120)];
        for (count, expected) in [
            (10, vec![last]),
            (20, vec![normal, last]),
            (21, vec![normal, normal, last]),
        ] {
            let content = "<fo:block>x</fo:block>".repeat(count);
            let job = Job::new();
            let pages = job.pages(&document(&masters, LAST, &content));
            assert_eq!(widths(&pages), expected, "{count}");
            assert_eq!(ids(&job), [""; 0]);
        }
    }
    // The same with line feeds in one paragraph
    let content = format!(
        r#"<fo:block linefeed-treatment="preserve">{}x</fo:block>"#,
        "x\n".repeat(9)
    );
    let masters = [("a", 100, 120), ("b", 60, 120)];
    let pages = Job::new().pages(&document(&masters, LAST, &content));
    assert_eq!(widths(&pages), [60]);
}

/// A break that leaves enough lines at the width of the other pages can leave a widow on
/// the last one.
#[test]
fn widows_are_counted_at_the_width_of_the_last_page() {
    // Two words in a line, and four on the last page
    let masters = [("a", 60, 36), ("b", 100, 24)];
    let content = format!("<fo:block>{}</fo:block>", words(0, 10));
    let job = Job::new();
    let pages = job.pages(&document(&masters, LAST, &content));
    // After three lines the other four words would be a single line.
    assert_eq!(shape(&pages), [vec![2, 2], vec![4, 2]]);
    assert_eq!(ids(&job), [""; 0]);
}

/// What a page has: words in a line, and lines
type Size = (usize, usize);

/// The fewest breaks with too few lines and the least room left over, among all ways to
/// break `words` equal words, of which the last page has the master `last`
fn best(
    words: usize,
    before: usize,
    [normal, last]: [Size; 2],
    limits: (usize, usize),
) -> Option<(usize, usize)> {
    let is_few = |width: usize| {
        let few = before < limits.0 || words.div_ceil(width) < limits.1;
        usize::from(before > 0 && few)
    };
    let end = (words.div_ceil(last.0) <= last.1).then(|| (is_few(last.0), 0));
    let others = (1..=normal.1)
        .filter(|lines| lines * normal.0 < words)
        .filter_map(|lines| {
            let rest = words - lines * normal.0;
            let (few, room) = best(rest, before + lines, [normal, last], limits)?;
            Some((few + is_few(normal.0), room + normal.1 - lines))
        });
    others.chain(end).min()
}

/// Compared with all possible breaks: the text ends on a page with the master for the last
/// one whenever that can be, without a widow or an orphan that could be avoided.
#[test]
fn no_way_to_the_last_page_is_better() {
    let (mut compared, mut fuller) = (0, 0);
    for seed in 1..=1_000 {
        let mut rng = Rng(seed * 0x0765_4321);
        let limits = [(); 2].map(|()| 1 + rng.below(3) as usize);
        let sizes = [(); 2].map(|()| (1 + rng.below(5) as usize, 2 + rng.below(5) as usize));
        let count = 1 + rng.below((sizes[0].0 * sizes[0].1 * 3) as u64) as usize;
        let body = |name, (words, lines): Size, more| {
            let (width, height) = (words as u32 * 24 + more, lines as u32 * 12);
            (name, width, height)
        };
        // The widths are never the same.
        let masters = [body("a", sizes[0], 0), body("b", sizes[1], 1)];
        let text = words(0, count);
        let [orphans, widows] = limits;
        let content =
            format!(r#"<fo:block orphans="{orphans}" widows="{widows}">{text}</fo:block>"#);
        let job = Job::new();
        let pages = job.pages(&document(&masters, LAST, &content));
        assert_eq!(all_words(&pages), text, "seed {seed}");
        let limits = (orphans, widows);
        let has_last = widths(&pages).last() == Some(&masters[1].1);
        let Some((few, room)) = best(count, 0, sizes, limits) else {
            assert!(!has_last, "seed {seed}");
            assert!(ids(&job).contains(&"layout.last-page-too-small".into()));
            continue;
        };
        assert!(has_last, "seed {seed}");
        let found = shape(&pages);
        let (mut before, mut left) = (0, count);
        let mut cost = (0, 0);
        for (number, page) in found.iter().enumerate() {
            let is_last = number + 1 == found.len();
            let width = sizes[usize::from(is_last)].0;
            let too_few = before < orphans || left.div_ceil(width) < widows;
            cost.0 += usize::from(number > 0 && too_few);
            if !is_last {
                cost.1 += sizes[0].1 - page.len();
            }
            before += page.len();
            left -= page.iter().sum::<usize>();
        }
        assert_eq!(cost.0, few, "seed {seed}: {found:?}");
        compared += 1;
        // That the text does not fit is found out when the page before is final. Then
        // another page can begin earlier than it had to.
        fuller += usize::from(cost.1 != room);
    }
    assert!(compared > 900 && fuller < 10, "{compared} and {fuller}");
}

#[test]
fn a_last_page_takes_no_more_work_in_long_documents() {
    let steps = |count: usize| {
        let content = "<fo:block>abc abc abc abc abc</fo:block>".repeat(count);
        let tree = document(&[("a", 60, 120), ("b", 100, 90)], LAST, &content);
        WORK.with(|work| work.set(0));
        let pages = Job::new().pages(&tree);
        assert_eq!(all_words(&pages).len(), count * 20 - 1);
        assert_eq!(widths(&pages).last(), Some(&100));
        WORK.with(std::cell::Cell::get)
    };
    let (few, many) = (steps(200), steps(800));
    assert!(many < few * 5, "{few} and {many} steps");
}

/// A reference to a page master that does not exist is not left out in silence.
#[test]
fn unknown_page_masters_are_reported() {
    let sequence = r#"<fo:single-page-master-reference master-reference="none"/><fo:repeatable-page-master-reference master-reference="b"/>"#;
    let job = Job::new();
    let pages = job.pages(&document(
        &[("b", 60, 120)],
        sequence,
        "<fo:block>x</fo:block>",
    ));
    assert_eq!(widths(&pages), [60]);
    let events = job.events.take();
    let found: Vec<_> = events
        .iter()
        .map(|e| (e.id.as_str(), &*e.message))
        .collect();
    let message = "there is no page master \"none\"; the references to it in \"s\" are left out";
    assert_eq!(found, [("layout.unknown-page-master", message)]);
}

/// XSL-FO 1.1, 7.27.9: without the page master, no page has the size and the margins that the
/// document asks for, so this is an error and has a name that programs can tell from others.
#[test]
fn a_sequence_without_a_page_master_is_an_error() {
    let fo = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set><fo:simple-page-master master-name="p"><fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="q"><fo:flow flow-name="xsl-region-body"><fo:block>x</fo:block></fo:flow></fo:page-sequence></fo:root>"#;
    let tree = FoTreeBuilder::new()
        .parse_str(fo)
        .expect("test: a document");
    let job = Job::new();
    assert_eq!(job.pages(&tree).len(), 1);
    let events = job.events.take();
    let [event] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(event.id.as_str(), "layout.unknown-page-master");
    assert_eq!(event.severity, Severity::Error);
    assert_eq!(event.param("master"), Some("q"));
    assert_eq!(event.location.map(|place| place.line), Some(2));
    assert_eq!(
        event.message,
        "there is no page master \"q\"; the pages are A4"
    );
}
