//! Boxes with lengths by hand. Every character of Courier is 600/1000 em wide, so
//! 6pt at 10pt.

use super::*;
use crate::flow::inline::breaker::{break_lines, Widths};
use crate::flow::inline::collect::tests::{collect, Job};
use crate::flow::inline::white_space::Removed;
use fop_core::FoTreeBuilder;
use fop_types::Length;

/// The width of a character
const W: Mpt = 6_000;
const WIDE: Mpt = 1_000_000;

fn courier(attributes: &str, content: &str) -> String {
    format!(
        r#"<fo:block id="b" font-family="Courier" font-size="10pt" {attributes}>{content}</fo:block>"#
    )
}

/// The paragraph of a block with this content
fn paragraph(attributes: &str, content: &str, width: Mpt) -> Paragraph {
    let job = Job::new();
    let (collected, _) = collect(&job, &courier(attributes, content));
    Paragraph::new(&collected[0], job.services(), width).expect("test: a paragraph")
}

/// The boxes with the white space after them
fn words(paragraph: &Paragraph) -> Vec<&str> {
    let text = paragraph.text.shaped.text();
    let items = (0..paragraph.items.len()).filter_map(|n| paragraph.items.get(n));
    items
        .map(|item| {
            let range = &item.payload.text;
            &text[range.start as usize..range.end as usize]
        })
        .collect()
}

/// The text of all boxes
fn boxes_text(paragraph: &Paragraph) -> String {
    words(paragraph).concat()
}

fn lens(paragraph: &Paragraph) -> Vec<Mpt> {
    let items = (0..paragraph.items.len()).filter_map(|n| paragraph.items.get(n));
    items.map(|item| item.len.opt).collect()
}

fn joint(paragraph: &Paragraph, at: usize) -> [Mpt; 3] {
    let joint = paragraph.items.joint(at).expect("test: a joint");
    [joint.none.opt, joint.before.opt, joint.after.opt]
}

/// The text of the lines at a width
fn lines(paragraph: &Paragraph, width: Mpt) -> Vec<&str> {
    let widths = Widths {
        first: &[],
        rest: width,
    };
    let broken = break_lines(&paragraph.items, 0, widths, false, None);
    let mut from = 0;
    let text = paragraph.text.shaped.text();
    broken
        .ends
        .iter()
        .map(|&to| {
            let range = paragraph.line_text(from, to);
            from = to;
            &text[range.start as usize..range.end as usize]
        })
        .collect()
}

#[test]
fn words_and_the_spaces_between_them() {
    let p = paragraph("", "one two  three", WIDE);
    assert_eq!(words(&p), ["one ", "two ", "three"]);
    assert_eq!(lens(&p), [3 * W, 3 * W, 5 * W]);
    assert_eq!(joint(&p, 1), [W, 0, 0]);
    // Half a space of room
    let space = p.items.joint(1).expect("test: a joint").none;
    assert_eq!((space.min, space.max), (W, W + W / 2));
    assert_eq!(joint(&p, 3), [0, 0, 0]);
    assert_eq!(
        p.items.extent(0, 3),
        Elastic {
            min: 13 * W,
            opt: 13 * W,
            max: 14 * W
        }
    );
    assert_eq!(p.items.extent(0, 1), Elastic::rigid(3 * W));
    assert_eq!(p.text.removed[Removed::Collapsed as usize], 1);
}

/// The documents of the corpus. The widths are those of `Helvetica.afm`.
#[test]
fn texts_of_the_corpus() {
    let corpus = concat!(env!("CARGO_MANIFEST_DIR"), "/../../tests/corpus/text/");
    let expected: [(&str, &[&[&str]]); 3] = [
        (
            "cdata-and-comments",
            &[&["one", "two", "<three>", "fourfive", "six"]],
        ),
        (
            "character-references",
            &[
                &["café", "naïve", "€5", "a", "—", "b"],
                &["Tom", "&", "Jerry", "<x>"],
                &["AT&T", "R&D", "\"quoted\""],
            ],
        ),
        (
            "spaces-at-inline-boundaries",
            &[&["red", "green", "blue,", "unbroken,", "xy", "end"]],
        ),
    ];
    for (name, blocks) in expected {
        let source = std::fs::read(format!("{corpus}{name}.fo")).expect("test: a document");
        let tree = FoTreeBuilder::new()
            .parse(&source[..])
            .expect("test: a tree");
        let job = Job::new();
        let collected = job.blocks(&tree);
        let paragraphs: Vec<Paragraph> = collected
            .iter()
            .map(|c| Paragraph::new(c, job.services(), WIDE).expect("test: a paragraph"))
            .collect();
        let found: Vec<Vec<&str>> = paragraphs
            .iter()
            .map(|p| words(p).into_iter().map(str::trim_end).collect())
            .collect();
        assert_eq!(found, blocks, "{name}");
        if name == "spaces-at-inline-boundaries" {
            // r 333, e 556, d 556, space 278; g 556, r 333, e, e, n 556 each
            let list = &paragraphs[0].items;
            assert_eq!(list.inner(0, 1).opt, 14_450);
            assert_eq!(list.inner(0, 1).opt + joint(&paragraphs[0], 1)[0], 17_230);
            assert_eq!(list.inner(0, 2).opt + joint(&paragraphs[0], 2)[0], 45_580);
        }
    }
}

#[test]
fn spaces_between_adjacent_inlines() {
    for (content, expected) in [
        (
            "<fo:inline>a</fo:inline> <fo:inline>b</fo:inline>",
            &["a ", "b"][..],
        ),
        ("<fo:inline>a</fo:inline><fo:inline>b</fo:inline>", &["ab"]),
        (
            "<fo:inline>a </fo:inline><fo:inline> b</fo:inline>",
            &["a ", "b"],
        ),
        ("a<fo:inline> </fo:inline>b", &["a ", "b"]),
        (
            "<fo:inline> a</fo:inline>\n<fo:inline>b </fo:inline>\n",
            &["a ", "b"],
        ),
        (
            "a<fo:wrapper><fo:inline>b</fo:inline></fo:wrapper>c d",
            &["abc ", "d"],
        ),
        ("a<fo:character character=' '/>b", &["a ", "b"]),
    ] {
        let p = paragraph("", content, WIDE);
        assert_eq!(words(&p), expected, "{content}");
        assert!(lens(&p).iter().all(|len| len % W == 0));
    }
}

#[test]
fn special_characters() {
    // No-break space: one box
    let p = paragraph("", "a&#xA0;b c", WIDE);
    assert_eq!(words(&p), ["a\u{A0}b ", "c"]);
    assert_eq!(lens(&p), [3 * W, W]);
    // It is a word space for justification.
    assert_eq!(p.items.get(0).map(|i| i.len.max), Some(3 * W + W / 2));

    // Soft hyphen: only a break shows it.
    let p = paragraph("", "ab&#xAD;cd", WIDE);
    assert_eq!(words(&p), ["ab\u{AD}", "cd"]);
    assert_eq!(lens(&p), [2 * W, 2 * W]);
    assert_eq!(joint(&p, 1), [0, W, 0]);
    assert_eq!(p.items.extent(0, 2), Elastic::rigid(4 * W));
    let ends = |p: &Paragraph| [0, 1, 2].map(|to| p.line_end(to));
    assert_eq!(ends(&p), [LineEnd::Plain, LineEnd::Hyphen, LineEnd::Plain]);
    // Before a space it is not where the line ends.
    let p = paragraph("", "ab&#xAD; cd", WIDE);
    assert_eq!(ends(&p), [LineEnd::Plain; 3]);
    assert_eq!(p.items.extent(0, 1), Elastic::rigid(2 * W));

    // Zero-width space: a break without a hyphen
    let p = paragraph("", "ab&#x200B;cd", WIDE);
    assert_eq!(words(&p), ["ab\u{200B}", "cd"]);
    assert_eq!(joint(&p, 1), [0, 0, 0]);
    assert_eq!(p.line_text(0, 1), 0..2);
}

/// JIS X 4051: 「 does not end a line, 、 and 」 do not begin one. No font has the
/// characters here, and the mark for a missing glyph has a width that is the same
/// for all.
#[test]
fn japanese() {
    let p = paragraph("", "東京、「大阪」。abc", WIDE);
    assert_eq!(words(&p), ["東", "京、", "「大", "阪」。", "abc"]);
    assert_eq!(p.items.len(), 5);
    // 10pt / 8 between two ideographs, here at a joint
    let gap = p.items.joint(1).expect("test: a joint").none;
    assert_eq!((gap.opt, gap.max), (0, 1_250));
    assert_eq!(p.items.inner(0, 5).opt, p.text.shaped.position(33 - 6));
}

/// Line feeds are kept, and an empty line has a box.
#[test]
fn preserved_line_feeds() {
    let code = "if x:\n\n  run()  \nend\n";
    let p = paragraph(
        r#"linefeed-treatment="preserve" white-space-treatment="preserve" white-space-collapse="false""#,
        code,
        WIDE,
    );
    assert_eq!(words(&p), ["if ", "x:\n", "\n", "  ", "run()  \n", "end\n"]);
    let forced = |at: usize| p.items.joint(at).expect("test: a joint").cost.forced;
    let found: Vec<bool> = (0..=6).map(|at| forced(at) != BreakTo::None).collect();
    assert_eq!(found, [false, false, true, true, false, true, false]);
    // The indent is a box. Spaces that no line end removes belong to their box.
    assert_eq!(lens(&p), [3 * W, 2 * W, 0, 2 * W, 7 * W, 3 * W]);
    assert_eq!(lines(&p, WIDE), ["if x:", "", "  run()  ", "end"]);
    // A line of the indent and the word alone
    assert_eq!(p.items.extent(3, 5).opt, 9 * W);
}

/// With the initial `white-space-treatment` the indent goes.
#[test]
fn line_feeds_without_the_spaces_around_them() {
    let p = paragraph(r#"linefeed-treatment="preserve""#, " a \n  b c \n", WIDE);
    assert_eq!(lines(&p, WIDE), ["a", "b c"]);
    assert_eq!(p.text.shaped.text().as_ref(), "a\nb c\n");
}

/// Three digits are reserved, and nothing parts them from the text before.
#[test]
fn page_number_after_text() {
    let p = paragraph("", "see v.<fo:page-number/>, or", WIDE);
    assert_eq!(words(&p), ["see ", "v.000, ", "or"]);
    assert_eq!(lens(&p), [3 * W, 6 * W, 2 * W]);
    let kinds: Vec<_> = p.text.pieces.iter().map(|piece| piece.kind).collect();
    let slot = InlineKind::Slot(Slot::PageNumber);
    assert_eq!(kinds, [InlineKind::Text, slot, InlineKind::Text]);
    assert_eq!(p.text.pieces[1].range, 6..9);
    assert_eq!(p.items.get(1).map(|i| i.payload.pieces.clone()), Some(0..3));
}

/// Border and padding inside of a word are part of its box; around a word they
/// are at its joints.
#[test]
fn edges_of_inlines() {
    let content = r#"a<fo:inline border-start-style="solid" border-start-width="1pt" padding-end="2pt">b c</fo:inline>d <fo:inline padding-start="4pt" padding-start.conditionality="retain">e f</fo:inline>"#;
    let p = paragraph("", content, WIDE);
    assert_eq!(words(&p), ["ab ", "cd ", "e ", "f"]);
    assert_eq!(lens(&p), [2 * W + 1_000, 2 * W + 2_000, W, W]);
    // The first inline is broken here, and nothing of its edges is retained.
    assert_eq!(joint(&p, 1), [W, 0, 0]);
    // The second one begins here, with its padding on the new line.
    assert_eq!(joint(&p, 2), [W + 4_000, 0, 4_000]);
    // It is broken here and has its padding again.
    assert_eq!(joint(&p, 3), [W, 0, 4_000]);
}

/// 7.17.2: half of the spacing is on each side, and that at the ends of a line is
/// dropped.
#[test]
fn letter_spacing() {
    let p = paragraph(r#"letter-spacing="2pt""#, "ab cd", WIDE);
    // Two letters and the room between them; the two halves next to the space
    // belong to the letters.
    let [none, before, after] = joint(&p, 1);
    let whole = p.items.extent(0, 2).opt;
    assert_eq!(whole, p.text.shaped.position(5));
    assert_eq!(lens(&p)[0] + before, 2 * W + 2_000);
    assert_eq!(after + lens(&p)[1] + joint(&p, 2)[1], 2 * W + 2_000);
    assert_eq!(lens(&p)[0] + none + lens(&p)[1], whole);
}

#[test]
fn keeps_and_no_wrap() {
    let p = paragraph(
        "",
        r#"a <fo:inline keep-together.within-line="always">b c</fo:inline> d"#,
        WIDE,
    );
    let kept = |at: usize| p.items.joint(at).expect("test: a joint").cost.column.always;
    assert_eq!([kept(1), kept(2), kept(3)], [0, 1, 0]);

    let p = paragraph(
        "",
        r#"a <fo:inline wrap-option="no-wrap">b c</fo:inline> d"#,
        WIDE,
    );
    assert_eq!(words(&p), ["a ", "b c ", "d"]);
    let p = paragraph(
        r#"wrap-option="no-wrap" linefeed-treatment="preserve""#,
        "a b\nc <fo:inline wrap-option='wrap'>d e</fo:inline>",
        W,
    );
    assert_eq!(words(&p), ["a b\n", "c d ", "e"]);
}

#[test]
fn long_words_can_be_broken_anywhere() {
    let p = paragraph("", "an abcdefg <fo:inline>x</fo:inline>", 3 * W);
    assert_eq!(words(&p), ["an ", "a", "b", "c", "d", "e", "f", "g ", "x"]);
    let emergency = |at: usize| p.items.joint(at).expect("test: a joint").cost.emergency;
    let found: Vec<usize> = (0..=9).filter(|&at| emergency(at)).collect();
    assert_eq!(found, [2, 3, 4, 5, 6, 7]);
    assert_eq!(lines(&p, 3 * W), ["an", "abc", "def", "g x"]);
    // As wide as the line: whole
    let p = paragraph("", "an abc", 3 * W);
    assert_eq!(words(&p), ["an ", "abc"]);
    // Its padding makes it wider.
    let p = paragraph("", "<fo:inline padding-start='1pt'>abc</fo:inline>", 3 * W);
    assert_eq!(words(&p), ["a", "b", "c"]);
    // Not after a control character alone
    let content = "<fo:bidi-override unicode-bidi='embed'>abc</fo:bidi-override>";
    let p = paragraph("", content, W);
    assert_eq!(words(&p), ["\u{202A}a", "b", "c\u{202C}"]);
    // Neither a number nor text that must not wrap
    let p = paragraph("", "<fo:page-number/>", W);
    assert_eq!(words(&p), ["000"]);
    let p = paragraph("wrap-option='no-wrap'", "abc", W);
    assert_eq!(words(&p), ["abc"]);
}

/// 7.17.3
#[test]
fn characters_that_vanish_at_line_ends() {
    let dot = |suppress: &str| {
        let content =
            format!("ab <fo:character character='-' suppress-at-line-break='{suppress}'/> cd");
        paragraph("", &content, WIDE)
    };
    let p = dot("suppress");
    assert_eq!(words(&p), ["ab ", "- ", "cd"]);
    assert_eq!(p.items.extent(0, 3).opt, 7 * W);
    // Only `ab` is left if the line ends after the hyphen.
    assert_eq!(p.items.extent(0, 2).opt, 2 * W);
    assert_eq!(p.line_text(0, 2), 0..2);
    // Only `cd` if one begins with it
    assert_eq!(p.items.extent(1, 3).opt, 2 * W);
    assert_eq!(p.line_text(1, 3), 5..7);
    let p = dot("retain");
    assert_eq!(p.items.extent(0, 2).opt, 4 * W);
    assert_eq!(p.items.extent(1, 3).opt, 4 * W);

    // A space that is retained
    let content = "ab<fo:character character=' ' suppress-at-line-break='retain'/>cd";
    let p = paragraph("", content, WIDE);
    assert_eq!(p.items.extent(0, 1).opt, 3 * W);
    assert_eq!(p.items.extent(0, 2).opt, 5 * W);
}

/// Spaces that are kept at one side of a line end only
#[test]
fn one_sided_treatment() {
    for (treatment, before) in [
        ("preserve", W),
        ("ignore-if-after-linefeed", W),
        ("ignore-if-before-linefeed", 0),
        ("ignore-if-surrounding-linefeed", 0),
    ] {
        let p = paragraph(
            &format!("white-space-treatment='{treatment}'"),
            "ab cd",
            WIDE,
        );
        assert_eq!(p.items.extent(0, 1).opt, 2 * W + before, "{treatment}");
        assert_eq!(p.items.extent(1, 2).opt, 2 * W);
        assert_eq!(p.items.extent(0, 2).opt, 5 * W);
    }
}

#[test]
fn an_empty_inline_with_an_id_has_a_box() {
    let p = paragraph("", r#"<fo:inline id="i"/>"#, WIDE);
    assert!(p.text.is_empty());
    assert_eq!((p.items.len(), p.items.is_closed()), (1, true));
    assert_eq!(p.items.extent(0, 1), Elastic::ZERO);
    let p = paragraph("", r#"<fo:inline padding-start="3pt" id="i"/>"#, WIDE);
    assert!(!p.text.is_empty());
    assert_eq!(p.items.extent(0, 1), Elastic::rigid(3_000));
}

/// A leader has the lengths that `leader-length` gives.
#[test]
fn leaders_have_a_width() {
    let content = r#"a<fo:leader leader-length.minimum="10pt" leader-length.optimum="20pt" leader-length.maximum="50%"/>b"#;
    let p = paragraph("", content, WIDE);
    let whole = p.items.extent(0, p.items.len());
    let two = Elastic::rigid(2 * W);
    let leader = Elastic {
        min: 10_000,
        opt: 20_000,
        max: Length::from_pt(200.0).to_mpt(),
    };
    assert_eq!(whole, two + leader);
}

/// The lengths of the lines are those that the fonts give for their text.
#[test]
fn lengths_agree_with_the_fonts() {
    let job = Job::new();
    let block = r#"<fo:block id="b" font-family="Helvetica" font-size="11pt" letter-spacing="0.3pt" word-spacing="1pt">Taking <fo:inline font-size="7pt">AVAsmall</fo:inline>ones, exam&#xAD;ples of To&#xAD;day's&#xA0;text <fo:inline font-weight="bold">in Yellow</fo:inline> ink</fo:block>"#;
    let (collected, _) = collect(&job, block);
    let p = Paragraph::new(&collected[0], job.services(), WIDE).expect("test: a paragraph");
    let count = p.items.len();
    assert_eq!(count, 10);
    for from in 0..count {
        for to in from + 1..=count {
            let range = p.line_text(from, to);
            let line = p.text.shaped.line(&job.fonts, range, p.line_end(to));
            let width = line.expect("test: a line").width().to_mpt();
            let len = p.items.extent(from, to).opt;
            // One millipoint for each run
            assert!((width - len).abs() <= 6, "{from}..{to}: {width} {len}");
        }
    }
}

/// The work for one paragraph grows with its length only, not with its square.
#[test]
fn many_inlines_take_linear_work() {
    let steps = |count: usize| {
        let mut content = String::new();
        for n in 0..count {
            // Words of one, two and three inlines, and nested ones
            let word = [
                "<fo:inline>ab</fo:inline> ",
                "<fo:inline id='N'>c</fo:inline>",
            ];
            content.push_str(&word[n % 2].replace('N', &format!("i{n}")));
        }
        let job = Job::new();
        let tree = crate::flow::tree::test_support::flow(&courier("", &content));
        super::super::collect::WORK.with(|work| work.set(0));
        let collected = job.blocks(&tree);
        let p = Paragraph::new(&collected[0], job.services(), 100 * W).expect("test: a paragraph");
        assert_eq!(p.items.len(), count / 2 + 1);
        super::super::collect::WORK.with(std::cell::Cell::get)
    };
    let (small, large) = (steps(12_500), steps(50_000));
    assert!(large <= 4 * small + 100, "{small} {large}");
}

/// Paragraphs with all kinds of content: the boxes have the whole text, and every
/// line has the length that the fonts and the edges of its inlines give.
#[test]
fn random_paragraphs() {
    let kinds = [
        "ab ",
        "To",
        " ",
        "AV",
        "&#xAD;",
        "&#x200B;",
        "&#xA0;",
        "日本",
        "、",
        "- ",
        "\n",
        "(x)",
        "e\u{301}",
        "<fo:page-number/>",
        "<fo:bidi-override direction='rtl' unicode-bidi='embed'>de f</fo:bidi-override>",
        "<fo:inline letter-spacing='2pt'>gh i</fo:inline>",
        "<fo:inline font-variant='small-caps'>jK l</fo:inline>",
        "<fo:inline id='N'/>",
        "<fo:leader leader-length='7pt'/>",
        "<fo:inline wrap-option='no-wrap'> m n </fo:inline>",
        "<fo:character character='*' suppress-at-line-break='suppress'/>",
    ];
    let settings = [
        "",
        "letter-spacing='1pt' word-spacing='3pt'",
        "letter-spacing='-0.3pt' white-space-collapse='false'",
        "linefeed-treatment='preserve' white-space-collapse='false' white-space-treatment='preserve'",
        "linefeed-treatment='preserve'",
    ];
    let mut state = 7_u32;
    let mut next = |below: usize| {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as usize % below
    };
    let job = Job::new();
    let mut lines = 0;
    for round in 0..300 {
        let content: String = (0..next(12) + 1)
            .map(|n| kinds[next(kinds.len())].replace('N', &format!("i{n}")))
            .collect();
        let block = format!(
            "<fo:block id='b' font-family='Helvetica' {}>{content}</fo:block>",
            settings[round % settings.len()]
        );
        let (collected, _) = collect(&job, &block);
        let Some(collected) = collected.first() else {
            continue;
        };
        for width in [WIDE, 20_000, 1] {
            let p = Paragraph::new(collected, job.services(), width).expect("test: a paragraph");
            let text = p.text.shaped.text();
            assert_eq!(boxes_text(&p), **text, "{block}");
            for from in 0..p.items.len() {
                for to in from + 1..=p.items.len() {
                    let forced =
                        |at| p.items.joint(at).map(|j| j.cost.forced) != Some(BreakTo::None);
                    if (from + 1..to).any(forced) {
                        break;
                    }
                    let range = p.line_text(from, to);
                    let part = &text[range.start as usize..range.end as usize];
                    let unseen = |c| matches!(c, '\u{AD}' | '\u{200B}' | '\u{202A}'..='\u{202E}');
                    if part.chars().all(unseen) {
                        // The rest vanishes at one of the two ends.
                        let hyphen = p.line_end(to) == LineEnd::Hyphen;
                        assert!(hyphen || p.items.extent(from, to).opt <= 0, "{block}");
                        continue;
                    }
                    let line = p
                        .text
                        .shaped
                        .line(&job.fonts, range.clone(), p.line_end(to));
                    let width = line.expect("test: a line").width().to_mpt();
                    let inside = |piece: &&Piece| range.contains(&piece.range.start);
                    let objects = p
                        .text
                        .pieces
                        .iter()
                        .filter(inside)
                        .map(|piece| piece.len.opt);
                    let expected = width + objects.sum::<Mpt>();
                    let len = p.items.extent(from, to).opt;
                    assert!(
                        (expected - len).abs() <= 40,
                        "{block} {from}..{to}: {expected} {len}, {:?} {range:?}",
                        words(&p)
                    );
                    lines += 1;
                }
            }
        }
    }
    assert!(lines > 10_000, "{lines}");
}
