//! Page numbers: the first one, blank pages at the end, and how numbers are written

use super::document::document;
use super::support::Rng;
use super::text::{lines, Job};
use crate::area::page::{PageArea, PageNodeKind};
use fop_context::Event;
use fop_core::FoTree;
use std::fmt::Write;

/// The events, without those for letters that Courier does not have
fn events(job: &Job) -> Vec<Event> {
    let mut events = job.events.take();
    events.retain(|event| event.id.as_str() != "fonts.glyph-missing");
    events
}

/// Pages of one line. The width tells the master: 100 for the others, 200 for the last
/// page, 300 for a blank one that is not the last, and 400 for one that is.
const MASTERS: [(&str, u32); 4] = [("other", 100), ("last", 200), ("blank", 300), ("end", 400)];

/// `alike` tells whether all bodies are 80 wide. Otherwise their margins are.
fn masters(alike: bool) -> String {
    masters_of(MASTERS, alike)
}

fn masters_of(masters: [(&str, u32); 4], alike: bool) -> String {
    let mut set = String::new();
    for (name, width) in masters {
        let right = if alike { width - 90 } else { 10 };
        let _ = write!(
            set,
            r#"<fo:simple-page-master master-name="{name}" page-width="{width}pt" page-height="32pt" margin="10pt {right}pt 10pt 10pt"><fo:region-body/></fo:simple-page-master>"#
        );
    }
    set + r#"<fo:page-sequence-master master-name="m"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="end" page-position="last" blank-or-not-blank="blank"/><fo:conditional-page-master-reference master-reference="blank" blank-or-not-blank="blank"/><fo:conditional-page-master-reference master-reference="last" page-position="last"/><fo:conditional-page-master-reference master-reference="other"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master>"#
}

/// A page sequence with as many blocks as pages
fn sequence(attributes: &str, affixes: &str, pages: usize) -> String {
    let block = r#"<fo:block break-after="page"><fo:page-number/></fo:block>"#;
    let blocks = block.repeat(pages);
    format!(
        r#"<fo:page-sequence master-reference="m" {attributes}>{affixes}<fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt" line-height="12pt">{blocks}</fo:flow></fo:page-sequence>"#
    )
}

fn tree(sequences: &str) -> FoTree {
    document(&masters(false), sequences)
}

/// The label of each page and the width of its master, which has to fit what is on it
fn pages(sequences: &str) -> Vec<(String, i32)> {
    let job = Job::new();
    let pages = job.pages(&tree(sequences));
    for (index, page) in pages.iter().enumerate() {
        assert_eq!(page.index as usize, index);
        let text: String = lines(page).into_iter().map(|line| line.text).collect();
        // fo:page-number is the label.
        assert_eq!(text, if page.blank { "" } else { &*page.label });
        assert_eq!(page.blank, page.size.0 > 200_000);
    }
    let events = events(&job);
    assert!(events.is_empty(), "{events:?}");
    let found = pages.iter();
    let found = found.map(|page| (page.label.to_string(), page.size.0 / 1_000));
    found.collect()
}

fn page(label: &str, width: i32) -> (String, i32) {
    (label.to_owned(), width)
}

/// 7.27.6: a page that is added is the last one.
#[test]
fn an_odd_number_of_pages_can_be_made_even() {
    let force = |value: &str| format!(r#"force-page-count="{value}""#);
    let expected = [
        page("1", 100),
        page("2", 100),
        page("3", 100),
        page("4", 400),
    ];
    assert_eq!(pages(&sequence(&force("even"), "", 3)), expected);
    let expected = [page("1", 100), page("2", 200)];
    assert_eq!(pages(&sequence(&force("even"), "", 2)), expected);
}

/// All values, with a first page that has an odd or an even number. `true` is a page that
/// is added.
#[test]
fn every_value_of_force_page_count() {
    // For one and two pages from number 1 on, and the same from number 4 on
    for (value, expected) in [
        ("auto", [false, false, false, false]),
        ("no-force", [false, false, false, false]),
        ("even", [true, false, true, false]),
        ("odd", [false, true, false, true]),
        ("end-on-even", [true, false, false, true]),
        ("end-on-odd", [false, true, true, false]),
    ] {
        let cases = [(1, 1), (1, 2), (4, 1), (4, 2)];
        for ((first, count), is_added) in cases.into_iter().zip(expected) {
            let attributes = format!(r#"initial-page-number="{first}" force-page-count="{value}""#);
            let found = pages(&sequence(&attributes, "", count));
            let widths: Vec<_> = found.iter().map(|(_, width)| *width).collect();
            let mut wanted = vec![100; count];
            if is_added {
                wanted.push(400);
            } else {
                wanted[count - 1] = 200;
            }
            assert_eq!(widths, wanted, "{value} from {first}, {count} pages");
            assert_eq!(found[0].0, first.to_string());
        }
    }
}

/// 7.27.6 and 7.27.7: with `auto`, the number of the next sequence decides whether a page
/// is added; it is never one of its own pages.
#[test]
fn the_next_sequence_begins_on_the_right_side() {
    for (count, first, force, expected) in [
        (1, "auto", "auto", ["1", "2", ""]),
        (2, "auto", "auto", ["1", "2", "3"]),
        (1, "auto-odd", "auto", ["1", "2 blank", "3"]),
        (2, "auto-odd", "auto", ["1", "2", "3"]),
        (1, "auto-even", "auto", ["1", "2", ""]),
        (2, "auto-even", "auto", ["1", "2", "3 blank"]),
        (1, "1", "auto", ["1", "2 blank", "1"]),
        (2, "1", "auto", ["1", "2", "1"]),
        (1, "8", "auto", ["1", "8", ""]),
        (2, "8", "auto", ["1", "2", "3 blank"]),
        // No page is added, but the number is still odd.
        (1, "auto-odd", "no-force", ["1", "3", ""]),
        (2, "auto-even", "end-on-even", ["1", "2", "4"]),
    ] {
        let one = sequence(&format!(r#"force-page-count="{force}""#), "", count);
        let two = sequence(&format!(r#"initial-page-number="{first}""#), "", 1);
        // A wrapper does not matter.
        let two = format!("<fo:page-sequence-wrapper>{two}</fo:page-sequence-wrapper>");
        let mut found = pages(&(one + &two)).into_iter().map(|(label, width)| {
            if width == 400 {
                label + " blank"
            } else {
                label
            }
        });
        for expected in expected.iter().filter(|label| !label.is_empty()) {
            assert_eq!(found.next().as_deref(), Some(*expected), "{count} {first}");
        }
    }
}

/// `auto-even` and `auto-odd` of the first sequence
#[test]
fn the_first_sequence_can_begin_with_two() {
    let begin = |value: &str| {
        let attributes = format!(r#"initial-page-number="{value}""#);
        pages(&sequence(&attributes, "", 1))[0].0.clone()
    };
    assert_eq!(begin("auto-even"), "2");
    assert_eq!(begin("auto-odd"), "1");
    // 7.27.7: rounded to the nearest positive integer
    assert_eq!(begin("-3"), "1");
    assert_eq!(begin("2.6"), "3");
    assert_eq!(begin("4294967295"), "4294967295");
}

#[test]
fn roman_front_matter_comes_before_arabic_pages() {
    let front = sequence(r#"format="i" force-page-count="even""#, "", 3);
    let main = sequence(r#"format="1" initial-page-number="1""#, "", 2);
    let expected = [
        page("i", 100),
        page("ii", 100),
        page("iii", 100),
        page("iv", 400),
        page("1", 100),
        page("2", 200),
    ];
    assert_eq!(pages(&(front + &main)), expected);
}

/// Breaks to odd and even pages follow the page number, and so do `inside` and
/// `outside` (6.4.5).
#[test]
fn sides_follow_the_page_number() {
    let content = |place| {
        format!(
            r#"<fo:page-sequence master-reference="m" initial-page-number="4"><fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt" line-height="12pt"><fo:block text-align="inside">a</fo:block><fo:block break-before="{place}-page" text-align="inside">b</fo:block></fo:flow></fo:page-sequence>"#
        )
    };
    let found = |place| -> Vec<_> {
        let pages = Job::new().pages(&tree(&content(place)));
        let line = |page: &PageArea| lines(page).first().map(|line| line.left);
        let of = |page: &PageArea| (page.label.to_string(), line(page).map(|x| x / 1_000));
        pages.iter().map(of).collect()
    };
    // Even pages are bound at the right: 80 - 6, and 180 - 6 on the last page.
    let four = ("4".to_owned(), Some(74));
    assert_eq!(found("odd"), [four.clone(), ("5".to_owned(), Some(0))]);
    let blank = ("5".to_owned(), None);
    let six = ("6".to_owned(), Some(174));
    assert_eq!(found("even"), [four, blank, six]);
}

/// The numbers 1, 4, 28 and 1234 in each format (7.7.1 of XSLT 1.0)
#[test]
fn numbers_are_written_in_their_format() {
    for (format, expected) in [
        ("1", ["1", "4", "28", "1234"]),
        ("001", ["001", "004", "028", "1234"]),
        ("i", ["i", "iv", "xxviii", "mccxxxiv"]),
        ("I", ["I", "IV", "XXVIII", "MCCXXXIV"]),
        // 1234 = 1 x 676 + 21 x 26 + 12
        ("a", ["a", "d", "ab", "aul"]),
        ("A", ["A", "D", "AB", "AUL"]),
        // 28 = 1 x 24 + 4; 1234 = 2 x 576 + 3 x 24 + 10
        ("α", ["α", "δ", "αδ", "βγκ"]),
        ("١", ["١", "٤", "٢٨", "١٢٣٤"]),
        ("０１", ["０１", "０４", "２８", "１２３４"]),
        // Five signs for each of A Ka Sa Ta Na, then Ha Hi Fu (28) He Ho Ma Mi Mu Me (34):
        // 1234 = 25 x 48 + 34
        ("あ", ["あ", "え", "ふ", "のめ"]),
        ("ア", ["ア", "エ", "フ", "ノメ"]),
        // I Ro Ha Ni ... Wo (12) ... No (26) O Ku (28): 1234 = 26 x 47 + 12
        ("い", ["い", "に", "く", "のを"]),
        ("一", ["一", "四", "二十八", "千二百三十四"]),
        // What stands around the token stands around the number.
        ("- 1 -", ["- 1 -", "- 4 -", "- 28 -", "- 1234 -"]),
        ("(a)", ["(a)", "(d)", "(ab)", "(aul)"]),
        // Only the first token is for a number; the last separator ends it.
        ("I.1)", ["I)", "IV)", "XXVIII)", "MCCXXXIV)"]),
        // Without a token it is 1.
        ("*", ["*1*", "*4*", "*28*", "*1234*"]),
    ] {
        let numbers = [1, 4, 28, 1234];
        let sequences = numbers.map(|number| {
            sequence(
                &format!(
                    r#"force-page-count="no-force" format="{format}" initial-page-number="{number}""#
                ),
                "",
                1,
            )
        });
        let job = Job::new();
        let found = job.pages(&tree(&sequences.concat()));
        let found: Vec<_> = found.iter().map(|page| &*page.label).collect();
        assert_eq!(found, expected, "{format}");
        let events = events(&job);
        assert!(events.is_empty(), "{format}: {events:?}");
    }
}

#[test]
fn large_numbers_and_groups() {
    let label = |attributes: &str| {
        let job = Job::new();
        let pages = job.pages(&tree(&sequence(attributes, "", 1)));
        let events = events(&job);
        assert!(events.is_empty(), "{attributes}: {events:?}");
        pages[0].label.to_string()
    };
    for (attributes, expected) in [
        (
            r#"initial-page-number="1234567" grouping-separator="," grouping-size="3""#,
            "1,234,567",
        ),
        (
            r#"initial-page-number="123" grouping-separator="," grouping-size="3""#,
            "123",
        ),
        (
            r#"initial-page-number="1234" format="00000001" grouping-separator="." grouping-size="4""#,
            "0000.1234",
        ),
        // One without the other has no effect.
        (
            r#"initial-page-number="1234" grouping-separator=",""#,
            "1234",
        ),
        (r#"initial-page-number="1234" grouping-size="3""#, "1234"),
        // Only decimal numbers have groups.
        (
            r#"initial-page-number="1888" format="i" grouping-separator="," grouping-size="3""#,
            "mdccclxxxviii",
        ),
        (r#"initial-page-number="3999" format="I""#, "MMMCMXCIX"),
        (r#"initial-page-number="4000" format="I""#, "4000"),
        (r#"initial-page-number="702" format="a""#, "zz"),
        (r#"initial-page-number="703" format="a""#, "aaa"),
        (r#"initial-page-number="110" format="一""#, "百十"),
        (
            r#"initial-page-number="20301010" format="一""#,
            "二千三十万千十",
        ),
    ] {
        assert_eq!(label(attributes), expected, "{attributes}");
    }
}

/// XSLT 1.0: a format without a numbering sequence is taken as 1.
#[test]
fn unknown_formats_are_reported() {
    let zeros = "0".repeat(200) + "1";
    for (format, letter_value) in [
        ("q", "auto"),
        ("aa", "auto"),
        ("12", "auto"),
        ("\u{5D0}", "auto"),
        ("α", "traditional"),
        (&*zeros, "auto"),
    ] {
        let job = Job::new();
        let attributes = format!(r#"format="({format})" letter-value="{letter_value}""#);
        let pages = job.pages(&tree(&sequence(&attributes, "", 1)));
        assert_eq!(&*pages[0].label, "(1)", "{format}");
        let events = events(&job);
        let found = events.iter().map(|e| (e.id.as_str(), e.param("property")));
        let expected = ("fo.unsupported-property-value", Some("format"));
        assert_eq!(found.collect::<Vec<_>>(), [expected], "{format}");
    }
}

/// 6.6.13 and 6.6.14
#[test]
fn folio_prefix_and_suffix_are_part_of_the_number() {
    let affixes = "<fo:folio-prefix>\n  A\n  - </fo:folio-prefix><fo:folio-suffix> /<fo:character character=\"x\"/> </fo:folio-suffix>";
    let front = sequence(r#"format="(1)" force-page-count="even""#, affixes, 1);
    let main = sequence("", "", 1);
    let expected = [
        page("A - (1) /x", 100),
        page("A - (2) /x", 400),
        page("3", 200),
    ];
    assert_eq!(pages(&(front + &main)), expected);

    for (affix, element) in [
        (
            r#"<fo:folio-prefix>A<fo:inline font-weight="bold">B</fo:inline></fo:folio-prefix>"#,
            "inline",
        ),
        (
            r#"<fo:folio-prefix font-weight="bold">AB</fo:folio-prefix>"#,
            "folio-prefix",
        ),
        (
            r##"<fo:folio-prefix color="#ff0000">AB</fo:folio-prefix>"##,
            "folio-prefix",
        ),
    ] {
        let job = Job::new();
        let pages = job.pages(&tree(&sequence("", affix, 1)));
        assert_eq!(&*pages[0].label, "AB1");
        let events = events(&job);
        let found = events.iter().map(|e| (e.id.as_str(), e.param("element")));
        let expected = ("fo.unsupported-element", Some(element));
        assert_eq!(found.collect::<Vec<_>>(), [expected]);
    }

    // Only spaces, tabs and line ends are white space (XML 1.0, 2.3).
    let hard = "<fo:folio-prefix> \u{A0}p.\u{A0}</fo:folio-prefix><fo:folio-suffix>\u{3000} </fo:folio-suffix>";
    let pages = Job::new().pages(&tree(&sequence("", hard, 1)));
    assert_eq!(&*pages[0].label, "\u{A0}p.\u{A0}1\u{3000}");
}

/// A line is broken before its number is known. What is reserved has all that belongs to the
/// number, so that nothing ends beyond the edge: lines of 30 characters.
#[test]
fn lines_have_room_for_the_whole_number() {
    for (attributes, affix, label) in [
        (r#"format="(i)" initial-page-number="38""#, "", "(xxxviii)"),
        (
            r#"initial-page-number="1234567" grouping-separator="," grouping-size="3""#,
            "",
            "1,234,567",
        ),
        (
            "",
            r#"<fo:folio-prefix>pp<fo:character character="p"/></fo:folio-prefix>"#,
            "ppp1",
        ),
    ] {
        for before in 1..30 {
            let block = format!(
                "<fo:block>{} <fo:page-number/> b</fo:block>",
                "a".repeat(before)
            );
            let sequence = format!(
                r#"<fo:page-sequence master-reference="m" {attributes}>{affix}<fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt" line-height="12pt">{block}</fo:flow></fo:page-sequence>"#
            );
            let wide = masters_of(MASTERS.map(|(name, _)| (name, 200)), false);
            let wide = wide.replace(r#"page-height="32pt""#, r#"page-height="60pt""#);
            let job = Job::new();
            let pages = job.pages(&document(&wide, &sequence));
            let found = lines(&pages[0]);
            let text: Vec<_> = found.iter().map(|line| line.text.as_str()).collect();
            assert_eq!(text.join(" "), format!("{} {label} b", "a".repeat(before)));
            assert!(found.iter().all(|line| line.right <= 180_000), "{found:?}");
            assert!(events(&job).is_empty(), "{label} after {before}");
        }
    }
}

/// A number that is longer than what was reserved can still end beyond the edge.
#[test]
fn numbers_without_room_are_reported() {
    let words = "aaaaaaaaaaaaaaaaa <fo:page-number/>";
    let find = |first: &str, words: &str| {
        let sequence = format!(
            r#"<fo:page-sequence master-reference="m" format="i" initial-page-number="{first}"><fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="5pt" line-height="12pt"><fo:block>{words}</fo:block></fo:flow></fo:page-sequence>"#
        );
        let job = Job::new();
        job.pages(&document(&masters(true), &sequence));
        let events = events(&job).into_iter();
        let events = events.map(|event| (event.id.as_str().to_owned(), event.message));
        events.collect::<Vec<_>>()
    };
    // 26 characters fit; 17, a space and the 7 that are reserved are 25, and
    // mmmdccclxxxviii has 15.
    let message = r#"with the page number "mmmdccclxxxviii" a line is 19pt wider than its area"#;
    let event = ("layout.content-overflow".to_owned(), message.to_owned());
    assert_eq!(find("3888", words), [event]);
    assert_eq!(find("38", words), []);
    assert_eq!(find("3888", "a <fo:page-number/>"), []);
}

/// Any text with any rule for the number of pages: the last page has the master for it,
/// the numbers follow each other, and nothing is lost.
#[test]
fn random_sequences_end_as_they_should() {
    const FORCE: [&str; 6] = [
        "auto",
        "even",
        "odd",
        "end-on-even",
        "end-on-odd",
        "no-force",
    ];
    const FIRST: [&str; 5] = ["auto", "auto-odd", "auto-even", "7", "12"];
    let mut rng = Rng(9);
    let mut added = 0;
    for seed in 0..300 {
        let mut content = String::new();
        let (mut rules, mut counts) = (Vec::new(), Vec::new());
        for _ in 0..1 + rng.below(4) {
            let force = FORCE[rng.below(6) as usize];
            let first = FIRST[rng.below(5) as usize];
            let count = 1 + rng.below(60) as usize;
            rules.push((force, first));
            counts.push(count);
            let words = vec!["abc"; count].join(" ");
            let place = ["auto", "odd-page", "even-page"][rng.below(3) as usize];
            let _ = write!(
                content,
                r#"<fo:page-sequence master-reference="m" force-page-count="{force}" initial-page-number="{first}"><fo:flow flow-name="xsl-region-body" font-family="Courier" font-size="10pt" line-height="12pt"><fo:block orphans="1" widows="1" break-before="{place}">{words}</fo:block></fo:flow></fo:page-sequence>"#
            );
        }
        // If the last page is wider, the text seldom ends where a page has to be added.
        let pages = Job::new().pages(&document(&masters(seed % 2 == 0), &content));
        // A last page has a master of its own, so that the sequences can be told apart.
        let is_last = |page: &&PageArea| matches!(page.size.0, 200_000 | 400_000);
        assert_eq!(
            pages.iter().filter(is_last).count(),
            rules.len(),
            "seed {seed}"
        );
        let sequences = pages.split_inclusive(|page| is_last(&page));
        let mut previous = 0;
        for (at, sequence) in sequences.enumerate() {
            let number = |page: &PageArea| -> u32 { page.label.parse().expect("test: a number") };
            let (force, first) = rules[at];
            let begin = number(&sequence[0]);
            let next = previous + 1;
            let expected = match first {
                "auto" => next,
                "auto-odd" => next + u32::from(next % 2 == 0),
                "auto-even" => next + next % 2,
                number => number.parse().expect("test: a number"),
            };
            assert_eq!(begin, expected, "seed {seed}");
            let numbers = sequence.iter().map(number);
            assert!(numbers.eq(begin..begin + sequence.len() as u32));
            previous = begin + sequence.len() as u32 - 1;
            let ends = match force {
                "even" => sequence.len() % 2 == 0,
                "odd" => sequence.len() % 2 == 1,
                "end-on-even" => previous % 2 == 0,
                "end-on-odd" => previous % 2 == 1,
                "auto" => match rules.get(at + 1).map(|rule| rule.1) {
                    Some("auto-odd" | "7") => previous % 2 == 0,
                    Some("auto-even" | "12") => previous % 2 == 1,
                    _ => true,
                },
                _ => true,
            };
            assert!(ends, "seed {seed}: {force} to {previous}");
            let last = &sequence[sequence.len() - 1];
            added += usize::from(last.blank);
            // Never two blank pages at the end, and none without a reason
            let blanks = sequence.iter().rev().take_while(|page| page.blank).count();
            assert_eq!(blanks, usize::from(last.blank));
            let texts = sequence.iter().flat_map(|page| &page.nodes);
            let words = texts.filter_map(|node| match &node.kind {
                PageNodeKind::Text(run) => Some(
                    run.line
                        .positions()
                        .filter(|g| g.cluster_text == "a")
                        .count(),
                ),
                _ => None,
            });
            assert_eq!(words.sum::<usize>(), counts[at], "seed {seed}");
        }
    }
    assert!(added > 100, "{added}");
}
