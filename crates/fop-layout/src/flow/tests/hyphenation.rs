//! Words that are divided at the ends of lines
//!
//! Courier 10pt is 6pt wide in every character, also the hyphen, so that lengths are numbers
//! of characters. All expected lines have been found by hand. In ragged text a line that is
//! short by the share r of a sixth of its width costs (10 + 100 (6r)^3)^2, a hyphen 2,500.

use super::support::Rng;
use super::text::{document, lines, Job};
use crate::area::{PageArea, PageNodeKind, PageSink};
use crate::events::{HYPHENATION_LADDER, HYPHENATION_LANGUAGE, HYPHENATION_VARIANT, KEEP_BROKEN};
use crate::flow::inline::collect::WORK;
use crate::flow::DocumentLayout;
use crate::hyphenation::{Hyphenator, PatternFiles};
use crate::Services;
use fop_context::Severity;
use fop_core::FoTree;
use fop_fonts::{LanguageTag, ShapedLine};
use fop_resources::{MemoryResolver, Uri};
use fop_types::Result;
use std::sync::Arc;

/// The lines of all pages. A hyphen that is not in the text is a soft one here.
fn texts(pages: &[PageArea]) -> Vec<String> {
    let lines = pages.iter().flat_map(lines);
    lines.map(|line| line.text.trim_end().to_owned()).collect()
}

fn block(chars: u32, properties: &str, text: &str) -> Vec<String> {
    let block = format!(r#"<fo:block hyphenate="true" {properties}>{text}</fo:block>"#);
    let job = Job::new();
    let found = texts(&job.pages(&document((6 * chars, 700), &block)));
    let events: Vec<_> = job.events.take();
    assert!(events.is_empty(), "{events:?}");
    found
}

/// Words with published divisions: Sil-ben-tren-nung, Ei-sen-bahn, Wör-ter-buch (Duden),
/// al-go-rithm, hy-phen-ation (TeXbook), dé-ve-lop-pe-ment, or-di-na-teur.
#[test]
fn words_are_divided_where_dictionaries_do_it() {
    for (language, chars, text, expected) in [
        (
            "de",
            12,
            "Die Silbentrennung",
            &["Die Silben-", "trennung"][..],
        ),
        ("de", 8, "Die Eisenbahn", &["Die Ei-", "senbahn"]),
        ("en", 8, "an algorithm", &["an algo-", "rithm"]),
        ("en", 9, "a hyphenation", &["a hyphen-", "ation"]),
        ("fr", 12, "le développement", &["le dévelop-", "pement"]),
        // Capitals, punctuation and an apostrophe
        ("de", 10, "DIE EISENBAHN", &["DIE EISEN-", "BAHN"]),
        ("de", 11, "a „Eisenbahn“,", &["a „Eisen-", "bahn“,"]),
        ("fr", 11, "a l’ordinateur", &["a l’ordina-", "teur"]),
        ("fr", 11, "a l'ordinateur", &["a l'ordina-", "teur"]),
        // A hyphen of the author gets no second one.
        (
            "de",
            12,
            "a Eisenbahn-Wörterbuch",
            &["a Eisenbahn-", "Wörterbuch"],
        ),
        (
            "de",
            10,
            "Eisenbahn-Wörterbuch",
            &["Eisenbahn-", "Wörterbuch"],
        ),
        // Only at the soft hyphen, although Eisenbahn-verbindung is a better line
        (
            "de",
            16,
            "a Eisen\u{AD}bahnverbindung",
            &["a Eisen-", "bahnverbindung"],
        ),
        // Addresses are divided where Unicode allows it, and never with a hyphen:
        // org/doku-mentation would fill the line better.
        (
            "de",
            20,
            "http://example.org/dokumentation",
            &["http://example.org/", "dokumentation"],
        ),
    ] {
        let found = block(chars, &format!(r#"language="{language}""#), text);
        let expected: Vec<String> = expected.iter().map(|line| (*line).to_owned()).collect();
        let found: Vec<String> = found
            .iter()
            .map(|line| line.replace('\u{AD}', "-"))
            .collect();
        assert_eq!(found, expected, "{text}");
    }
}

/// `xml:lang` gives the language, too. Text without it, or with one that has no patterns, is
/// left as it is, and each language is reported once.
#[test]
fn languages_without_patterns() {
    assert_eq!(
        block(12, r#"xml:lang="de-AT""#, "Die Silbentrennung"),
        ["Die Silben\u{AD}", "trennung"]
    );
    let text = |properties: &str| {
        format!(r#"<fo:block hyphenate="true" {properties}>an algorithm</fo:block>"#)
    };
    let content = [
        text(r#"language="nl""#),
        text(""),
        text(r#"language="nl" country="BE""#),
        text(r#"language="en" country="GB""#),
        text(r#"language="en" country="US""#),
    ];
    let job = Job::new();
    let pages = job.pages(&document((54, 700), &content.concat()));
    let plain = ["an", "algorithm"];
    let divided = ["an algo\u{AD}", "rithm"];
    let expected = [plain, plain, plain, divided, divided].concat();
    assert_eq!(texts(&pages), expected);
    let events = job.events.take().into_iter();
    let events: Vec<_> = events
        .map(|e| (e.id, e.severity, e.message.to_string()))
        .collect();
    let expected = [
        (
            HYPHENATION_LANGUAGE,
            Severity::Warning,
            "words in the language nl are not hyphenated: there are no patterns for it",
        ),
        (
            HYPHENATION_LANGUAGE,
            Severity::Warning,
            "hyphenate=\"true\" has no effect on text without a language: set language or xml:lang",
        ),
        (
            HYPHENATION_VARIANT,
            Severity::Info,
            "words of en-GB are hyphenated with the patterns for American English",
        ),
    ];
    assert_eq!(events, expected.map(|(id, s, m)| (id, s, m.to_owned())));
}

/// Ei-sen-bahn has 2 letters before the first place, and 4 after the second one.
#[test]
fn letters_that_stay_together() {
    let with = |properties: &str| {
        let properties = format!(r#"language="de" {properties}"#);
        block(10, &properties, "in Eisenbahn")
    };
    assert_eq!(with(""), ["in Eisen\u{AD}", "bahn"]);
    let push = r#"hyphenation-push-character-count="5""#;
    assert_eq!(with(push), ["in Ei\u{AD}", "senbahn"]);
    let remain = r#"hyphenation-remain-character-count="3""#;
    assert_eq!(with(remain), ["in Eisen\u{AD}", "bahn"]);
    assert_eq!(with(&format!("{push} {remain}")), ["in", "Eisenbahn"]);
    // One line, which is too long
    let one =
        r#"<fo:block hyphenate="true" language="de" wrap-option="no-wrap">in Eisenbahn</fo:block>"#;
    let pages = Job::new().pages(&document((60, 700), one));
    assert_eq!(texts(&pages), ["in Eisenbahn"]);
}

/// The runs of the lines of text on a page
fn runs(page: &PageArea) -> Vec<Arc<ShapedLine>> {
    let nodes = page.nodes.iter();
    let texts = nodes.filter_map(|node| match &node.kind {
        PageNodeKind::Text(run) => Some(Arc::clone(&run.line)),
        _ => None,
    });
    texts.collect()
}

/// Every line but the last has exactly the width of the block, with the hyphen in it. In
/// Times the spaces have to be stretched for that.
#[test]
fn justified_lines_have_the_width_of_the_block() {
    let content = r#"<fo:block font-family="Times" text-align="justify" hyphenate="true" language="de">Die Donaudampfschifffahrtsgesellschaft veröffentlichte die Geschwindigkeitsbegrenzung für Eisenbahnverbindungen in allgemeinen Geschäftsbedingungen.</fo:block>"#;
    let found = lines(&Job::new().pages(&document((110, 700), content))[0]);
    let hyphens = found.iter().filter(|line| line.text.ends_with('\u{AD}'));
    assert!(hyphens.count() >= 3, "{found:?}");
    let (last, before) = found.split_last().expect("test: lines");
    for line in before {
        assert_eq!((line.left, line.right), (0, 110_000), "{}", line.text);
    }
    assert!(last.right < 110_000);
}

/// The hyphen has the font of the letter before it, and the character that the property asks
/// for. Links and styles inside of a word do not matter.
#[test]
fn words_with_several_styles() {
    for (word, font) in [
        (
            r#"<fo:inline font-weight="bold">Eisen</fo:inline>bahn"#,
            "Courier-Bold",
        ),
        (
            r#"Eisen<fo:inline font-weight="bold">bahn</fo:inline>"#,
            "Courier",
        ),
        (
            r#"<fo:basic-link external-destination="url(x)">Ei<fo:inline font-weight="bold">sen</fo:inline>bahn</fo:basic-link>"#,
            "Courier-Bold",
        ),
    ] {
        let content = format!(
            r#"<fo:block hyphenate="true" language="de" hyphenation-character="~">in {word}</fo:block>"#
        );
        let job = Job::new();
        let pages = job.pages(&document((60, 700), &content));
        assert_eq!(texts(&pages), ["in Eisen\u{AD}", "bahn"], "{word}");
        let hyphens = runs(&pages[0])
            .into_iter()
            .flat_map(|line| line.runs.to_vec());
        let hyphens: Vec<_> = hyphens.filter(|run| run.hyphen.is_some()).collect();
        assert_eq!(hyphens.len(), 1);
        assert_eq!(hyphens[0].hyphen, Some('~'));
        let set = job.services().fonts.fonts().set().clone();
        assert_eq!(set.metrics(hyphens[0].font).units_per_em, 1000);
        let fop_fonts::FontKey::Standard(found) = hyphens[0].font else {
            panic!("test: a standard font");
        };
        assert_eq!(found.name(), font);
    }
    // A place counts only if both letters are in text that is hyphenated, and two languages
    // make no word.
    let plain = |word: &str| block(10, r#"language="de""#, &format!("in {word}"));
    assert_eq!(
        plain(r#"<fo:inline hyphenate="false">Eisen</fo:inline>bahn"#),
        ["in", "Eisenbahn"]
    );
    assert_eq!(
        plain(r#"Eisen<fo:inline language="fr">bahn</fo:inline>"#),
        ["in", "Eisenbahn"]
    );
}

/// Every letter is in an object of its own. The places are the same, but for one beside a letter
/// that is not hyphenated, and the work grows no faster than the word.
#[test]
fn words_in_many_pieces() {
    let split = |word: &str, plain: usize| -> String {
        let letters = word.chars().enumerate();
        letters
            .map(|(at, c)| format!(r#"<fo:inline hyphenate="{}">{c}</fo:inline>"#, at != plain))
            .collect()
    };
    let with = |plain| {
        let word = split("Eisenbahn", plain);
        block(10, r#"language="de""#, &format!("in {word}"))
    };
    assert_eq!(with(9), ["in Eisen\u{AD}", "bahn"]);
    assert_eq!(with(8), ["in Eisen\u{AD}", "bahn"]);
    // The n of Eisen, and the b after it
    assert_eq!(with(4), ["in Ei\u{AD}", "senbahn"]);
    assert_eq!(with(5), ["in Ei\u{AD}", "senbahn"]);
    let work = |count: usize| {
        let word = split(&"eisenbahn".repeat(count), usize::MAX);
        let content = format!(r#"<fo:block hyphenate="true" language="de">{word}</fo:block>"#);
        let tree = document((300, 700), &content);
        WORK.with(|work| work.set(0));
        Job::new().pages(&tree);
        WORK.with(std::cell::Cell::get)
    };
    let (small, large) = (work(50), work(400));
    assert!(large < 10 * small, "{small} and {large}");
}

#[derive(Default)]
struct Pages(Vec<PageArea>);

impl PageSink for Pages {
    fn page(&mut self, page: PageArea) -> Result<()> {
        self.0.push(page);
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<crate::area::PageNode>) -> Result<()> {
        panic!("test: there are no late places");
    }
}

fn with_patterns(tree: &FoTree, language: &str, file: &str) -> Vec<PageArea> {
    let uri = Uri::parse("file:///patterns.tex").expect("test: a URI");
    let mut resolver = MemoryResolver::new();
    resolver.insert(&uri, file.as_bytes().to_vec());
    let mut files = PatternFiles::default();
    files.add(LanguageTag::parse(language).expect("test: a language"), uri);
    let hyphenator = Hyphenator::new(Arc::new(resolver), Arc::new(files));
    let job = Job::new();
    let services = Services {
        hyphenation: &hyphenator,
        ..job.services()
    };
    let mut pages = Pages::default();
    let done = DocumentLayout::new(tree, services).run(&mut pages);
    done.expect("test: laid out");
    pages.0
}

/// In text from right to left the hyphen is at the left end of the line. The standard fonts
/// have no Hebrew, so each letter is a box, but that does not matter here.
#[test]
fn text_from_right_to_left() {
    let content = r#"<fo:block-container writing-mode="rl-tb"><fo:block hyphenate="true" language="he">אב גדהוזחט</fo:block></fo:block-container>"#;
    let pages = with_patterns(&document((54, 700), content), "he", "\\patterns{ו1ז}");
    let lines = runs(&pages[0]);
    assert_eq!(lines.len(), 2);
    let first = lines[0].runs.first().expect("test: a run");
    assert_eq!(first.hyphen, Some('\u{2010}'));
    assert_eq!(first.level % 2, 1);
    let glyphs = lines[0].positions();
    let from_left: String = glyphs.map(|glyph| glyph.cluster_text).collect();
    assert_eq!(from_left, "\u{AD}והדג בא");
}

/// Four words, and each line but the last could end with a hyphen: 2 characters are left
/// over without one.
#[test]
fn lines_in_a_row_with_a_hyphen() {
    let text = "in Eisenbahn um Eisenbahn um Eisenbahn";
    let with = |ladder: &str| {
        let properties = format!(r#"language="de" hyphenation-ladder-count="{ladder}""#);
        block(10, &properties, text)
    };
    let longest = |lines: &[String]| {
        let rows = lines.split(|line| !line.ends_with('\u{AD}'));
        rows.map(<[String]>::len).max().unwrap_or(0)
    };
    assert_eq!(longest(&with("1")), 1);
    assert!(longest(&with("no-limit")) <= 3);
    // A word that needs three lines cannot keep to the limit, and that is reported.
    let long = r#"<fo:block hyphenate="true" language="de" hyphenation-ladder-count="1">Eisenbahneisenbahneisenbahn</fo:block>"#;
    let job = Job::new();
    let found = texts(&job.pages(&document((60, 700), long)));
    let rejoined: String = found.concat().replace('\u{AD}', "");
    assert_eq!(rejoined, "Eisenbahneisenbahneisenbahn");
    let events = job.events.take();
    let ladder = events.iter().filter(|e| e.id == HYPHENATION_LADDER).count();
    assert_eq!(ladder, 1, "{events:?}");
}

/// The page has room for two lines, and the second one would end with a hyphen.
#[test]
fn a_word_stays_on_one_page() {
    let content = |keep: &str, before: &str| {
        document(
            (60, 24),
            &format!(
                r#"<fo:block orphans="1" widows="1" hyphenate="true" language="de" {keep}>{before}in Eisenbahn</fo:block>"#
            ),
        )
    };
    let split = |keep: &str| {
        let job = Job::new();
        let pages = job.pages(&content(keep, "abcdefghi "));
        let pages: Vec<_> = pages
            .iter()
            .map(|page| texts(std::slice::from_ref(page)))
            .collect();
        assert!(job.events.take().is_empty());
        pages
    };
    let divided = [vec!["abcdefghi", "in Eisen\u{AD}"], vec!["bahn"]];
    let kept = [vec!["abcdefghi"], vec!["in Eisen\u{AD}", "bahn"]];
    assert_eq!(split(""), divided);
    assert_eq!(split(r#"hyphenation-keep="page""#), kept);
    assert_eq!(split(r#"hyphenation-keep="column""#), kept);
    // On pages of one line there is no other way.
    let job = Job::new();
    let one = document(
        (60, 12),
        r#"<fo:block orphans="1" widows="1" hyphenate="true" language="de" hyphenation-keep="page">in Eisenbahn</fo:block>"#,
    );
    assert_eq!(job.pages(&one).len(), 2);
    let events: Vec<_> = job.events.take().iter().map(|event| event.id).collect();
    assert_eq!(events, [KEEP_BROKEN]);
}

/// The columns of a table are not made so narrow that words have to be divided.
#[test]
fn columns_have_room_for_whole_words() {
    let edges = |hyphenate: &str| {
        let content = format!(
            r#"<fo:table table-layout="auto" width="auto" hyphenate="{hyphenate}" language="de"><fo:table-body><fo:table-row><fo:table-cell><fo:block>Eisenbahn</fo:block></fo:table-cell><fo:table-cell><fo:block>ab cd ef gh ij kl mn op qr st uv wx</fo:block></fo:table-cell></fo:table-row></fo:table-body></fo:table>"#
        );
        let pages = Job::new().pages(&document((90, 700), &content));
        let found = lines(&pages[0]).into_iter();
        found.map(|l| (l.text, l.left)).collect::<Vec<_>>()
    };
    assert_eq!(edges("true"), edges("false"));
}

/// Random words in random widths: apart from hyphens and spaces at line ends, the text is
/// that of the document.
#[test]
fn no_letter_is_lost_or_doubled() {
    const WORDS: [&str; 16] = [
        "Silbentrennung",
        "Eisenbahn,",
        "e\u{301}le\u{301}phant",
        "Straßenverkehrsordnung",
        "in",
        "l’ordinateur",
        "Wörter-buch",
        "ＡＢＣ",
        "日本語",
        "http://example.org/x",
        "a\u{AD}bc\u{AD}def",
        "“Geschäft”",
        "GESELLSCHAFT",
        "<fo:inline font-size=\"7pt\">Ge</fo:inline>schichte",
        "x\u{200D}y",
        "ﬁnden",
    ];
    let mut rng = Rng(77);
    let mut hyphens = 0;
    for n in 0..1_500 {
        let count = 1 + rng.below(25);
        let words: Vec<&str> = (0..count).map(|_| WORDS[rng.below(16) as usize]).collect();
        let text = words.join(" ");
        let align = ["justify", "start"][rng.below(2) as usize];
        let ladder = ["no-limit", "1", "2"][rng.below(3) as usize];
        let language = ["de", "en", "fr"][rng.below(3) as usize];
        let content = format!(
            r#"<fo:block hyphenate="true" language="{language}" text-align="{align}" hyphenation-ladder-count="{ladder}">{text}</fo:block>"#
        );
        let size = (12 + rng.below(200) as u32, 30 + rng.below(60) as u32);
        let pages = Job::new().pages(&document(size, &content));
        let mut found = String::new();
        for page in &pages {
            for line in lines(page) {
                hyphens += usize::from(line.text.ends_with('\u{AD}'));
                found.push_str(&line.text);
            }
        }
        let clean = |text: &str| text.replace([' ', '\u{AD}'], "");
        let text = text
            .replace("<fo:inline font-size=\"7pt\">", "")
            .replace("</fo:inline>", "");
        assert_eq!(clean(&found), clean(&text), "document {n}");
    }
    assert!(hyphens > 1_000, "{hyphens} hyphens");
}
