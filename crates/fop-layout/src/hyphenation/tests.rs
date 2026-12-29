use super::*;
use fop_context::{CollectSink, Limits};
use fop_resources::MemoryResolver;

fn tag(text: &str) -> LanguageTag {
    LanguageTag::parse(text).expect("test: a language")
}

fn uri(name: &str) -> Uri {
    Uri::parse(&format!("file:///patterns/{name}")).expect("test: a URI")
}

/// The word with a hyphen at each place
fn divided(patterns: &Patterns, word: &str) -> String {
    let mut text = word.to_owned();
    for at in patterns.points(word).into_iter().rev() {
        text.insert(at as usize, '-');
    }
    text
}

fn own(file: &str) -> Patterns {
    let found = parse(file.as_bytes());
    found.expect("test: patterns").patterns
}

fn wrong(file: &[u8]) -> String {
    parse(file).expect_err("test: an error")
}

/// The example of the thesis of Liang, which is also in Appendix H of the TeXbook: these
/// are all patterns for American English that are in the word.
const HYPHENATION: &str = "hy3ph he2n hena4 hen5at 1na n2at 1tio 2io o2n";

#[test]
fn the_example_of_the_texbook() {
    let patterns = own(&format!("\\patterns{{ % all of them\n{HYPHENATION}\n}}"));
    assert_eq!(divided(&patterns, "hyphenation"), "hy-phen-ation");
    let elements: String = HYPHENATION.split(' ').map(|p| format!(" {p}\n")).collect();
    let xml = format!(
        "<?xml version=\"1.0\"?><hyphenation-info><hyphen-min before=\"2\" after=\"3\"/>\
         <patterns>{elements}</patterns></hyphenation-info>"
    );
    let patterns = own(&xml);
    assert_eq!(divided(&patterns, "hyphenation"), "hy-phen-ation");
    assert_eq!(patterns.bounds(), [2, 3]);
}

/// Dots are the ends of a word, the highest digit counts, and an odd one divides.
#[test]
fn how_patterns_work_together() {
    let patterns = own(r"\patterns{.a1b b1a. 1c x2c a3x4b}");
    assert_eq!(divided(&patterns, "ababa"), "a-bab-a");
    assert_eq!(divided(&patterns, "bab"), "bab");
    assert_eq!(divided(&patterns, "acxc"), "a-cxc");
    assert_eq!(divided(&patterns, "axb"), "a-xb");
    assert_eq!(divided(&patterns, "a"), "a");
    assert_eq!(divided(&patterns, ""), "");
}

#[test]
fn files_of_tex() {
    let file = "\u{FEFF}% title: a test\n% hyphenmins:\n%     typesetting:\n%         left: 3 # 2 is possible\n%         right: 4\n\
        \\message{Patterns}\n\\begingroup\n\\patterns{ % \\patterns{x1y}\na1b\né1É 1l\u{2019}2\n}\n\
        \\hyphenation{\nOca-bu-lary\nabab\n}\n\\endgroup\n";
    let patterns = own(file);
    assert_eq!(patterns.bounds(), [3, 4]);
    assert!(patterns.has_apostrophe());
    assert_eq!(divided(&patterns, "éé"), "é-é");
    assert_eq!(divided(&patterns, "ocabulary"), "oca-bu-lary");
    // This one is in the list so that nothing divides it.
    assert_eq!(divided(&patterns, "abab"), "abab");
    assert_eq!(divided(&patterns, "ababa"), "a-ba-ba");
    assert_eq!(divided(&patterns, "xy"), "xy");
}

/// The patterns for Greek have a pattern with U+1FBF, which Unicode counts as a sign and not as
/// a letter. The others in the file count nevertheless.
#[test]
fn patterns_with_signs() {
    let patterns = own("\\patterns{α1 4\u{1FBF} 4'}");
    assert_eq!(divided(&patterns, "καλα"), "κα-λα");
    assert_eq!(divided(&patterns, "κα\u{1FBF}λ"), "κα\u{1FBF}λ");
    assert_eq!(divided(&patterns, "κα'λ"), "κα'λ");
}

/// As many files of Apache FOP are: with the name of a DTD, which is not read, and in another
/// encoding. A capital can stand first in a class.
#[test]
fn files_of_apache_fop_in_latin_1() {
    let file = b"<?xml version=\"1.0\" encoding=\"ISO-8859-1\"?>\n\
        <!DOCTYPE hyphenation-info SYSTEM \"hyphenation.dtd\">\n\
        <hyphenation-info><classes>Aa \xC9\xE9 &#x6E;N</classes>\
        <patterns>\xE91n a1a</patterns></hyphenation-info>";
    let found = parse(file).expect("test: patterns");
    assert_eq!(divided(&found.patterns, "a\u{E9}naa"), "a\u{E9}-na-a");
}

/// Two groups of letters, a word with a sign of its own for the hyphen, and one whose
/// spelling changes at the end of a line
#[test]
fn files_of_apache_fop() {
    let file = "<!DOCTYPE hyphenation-info SYSTEM \"hyphenation.dtd\">
        <hyphenation-info>
          <hyphen-char value=\"=\"/>
          <classes>aA bB cC kK<!-- all --> sSſ</classes>
          <exceptions>ab=ba Ba<hyphen pre=\"k-\" no=\"c\"/>kab as<hyphen/>as</exceptions>
          <patterns>a1b
            s1<![CDATA[s]]></patterns>
        </hyphenation-info>";
    let found = parse(file.as_bytes()).expect("test: patterns");
    assert_eq!(found.changed, 1);
    let patterns = found.patterns;
    assert_eq!(divided(&patterns, "abba"), "ab-ba");
    assert_eq!(divided(&patterns, "backab"), "backab");
    assert_eq!(divided(&patterns, "asas"), "as-as");
    assert_eq!(divided(&patterns, "cabas"), "ca-bas");
    // The long s is an s for these patterns, and no letter has been told to be a d.
    assert_eq!(divided(&patterns, "asſa"), "as-ſa");
    assert_eq!(divided(&patterns, "dab"), "dab");
}

#[test]
fn files_that_cannot_be_used() {
    for (file, expected) in [
        (
            &b"\\patterns{\xE9 1}"[..],
            "it is neither XML nor a text in UTF-8",
        ),
        (b"a1b", "there are no patterns in it"),
        (b"", "there are no patterns in it"),
        (b"\\patterns{a1b", "\\patterns has no closing bracket"),
        (
            b"\\patterns{a12b}",
            "the pattern a12b has two digits in a row",
        ),
        (b"\\patterns{a^^e4}", "a^^e4 is not a pattern"),
        (b"\\patterns{1}", "1 is not a pattern"),
        (
            b"\\patterns{a1b}\\hyphenation{a/b}",
            "a/b is not a word with hyphens",
        ),
        (
            b"<fop/>",
            "the root element is fop and not hyphenation-info",
        ),
        (b"<hyphenation-info/>", "there are no patterns in it"),
        (
            b"<hyphenation-info><hyphen-min before='x'/></hyphenation-info>",
            "the value before of hyphen-min is not a number",
        ),
    ] {
        assert_eq!(wrong(file), expected);
    }
    assert!(!wrong(b"<hyphenation-info><patterns>").is_empty());
}

struct Files {
    events: Arc<CollectSink>,
    ctx: Context,
    hyphenator: Hyphenator,
}

fn files(files: &[(&str, &str)], patterns: PatternFiles, limits: Limits) -> Files {
    let events = Arc::new(CollectSink::default());
    let mut resolver = MemoryResolver::new();
    for (name, content) in files {
        resolver.insert(&uri(name), content.as_bytes().to_vec());
    }
    let ctx = Context::builder().sink(events.clone()).limits(limits);
    Files {
        events,
        ctx: ctx.build().expect("test: a context"),
        hyphenator: Hyphenator::new(Arc::new(resolver), Arc::new(patterns)),
    }
}

impl Files {
    fn divided(&self, language: &str, word: &str) -> Option<String> {
        let found = self.hyphenator.patterns(&self.ctx, &tag(language));
        let found = found.expect("test: not stopped");
        found.map(|patterns| divided(&patterns, word))
    }

    fn events(&self) -> Vec<(&'static str, String)> {
        let events = self.events.take().into_iter();
        events
            .map(|e| (e.id.as_str(), e.message.to_string()))
            .collect()
    }
}

/// Files that are named, then those of the directory, each first for the country
#[test]
fn the_file_for_a_language() {
    let mut patterns = PatternFiles::default();
    patterns.add(tag("qx-CH"), uri("swiss.tex"));
    patterns.add(tag("qy"), uri("old.tex"));
    patterns.add(tag("qy"), uri("new.tex"));
    patterns.set_base(uri("dir/"));
    let content = [
        ("swiss.tex", r"\patterns{a1a}"),
        ("new.tex", r"\patterns{b1b}"),
        (
            "dir/qx.xml",
            "<hyphenation-info><patterns>c1c</patterns></hyphenation-info>",
        ),
        (
            "dir/qx_AT.xml",
            "<hyphenation-info><patterns>d1d</patterns></hyphenation-info>",
        ),
        (
            "dir/qy.xml",
            "<hyphenation-info><patterns>e1e</patterns></hyphenation-info>",
        ),
    ];
    let files = files(&content, patterns, Limits::default());
    for (language, expected) in [
        ("qx", Some("aabbc-cddee")),
        ("qx-CH", Some("a-abbccddee")),
        ("qx-AT", Some("aabbccd-dee")),
        ("qx-LI", Some("aabbc-cddee")),
        ("qy-CH", Some("aab-bccddee")),
        ("qz", None),
    ] {
        assert_eq!(
            files.divided(language, "aabbccddee").as_deref(),
            expected,
            "{language}"
        );
    }
    assert_eq!(files.events(), []);
}

#[test]
fn a_file_with_a_problem_is_reported_once() {
    let mut patterns = PatternFiles::default();
    patterns.add(tag("qx"), uri("none.tex"));
    patterns.add(tag("qy"), uri("wrong.tex"));
    patterns.add(tag("qz"), uri("large.tex"));
    let large = format!("\\patterns{{{}}}", "a1b ".repeat(100));
    let content = [("wrong.tex", "nothing"), ("large.tex", large.as_str())];
    let limits = Limits::default().with_max_resource_bytes(Some(300));
    let files = files(&content, patterns, limits);
    // Text that is only measured does not take the event away from the text of the page.
    let quiet = files.ctx.without_events();
    assert!(files.hyphenator.patterns(&quiet, &tag("qx")).is_ok());
    for language in ["qx", "qy", "qz", "qx", "qy", "qz"] {
        assert_eq!(files.divided(language, "ab"), None);
    }
    let message = |name: &str, reason: &str| {
        format!("the hyphenation patterns in {name} cannot be used: {reason}")
    };
    let expected = [
        (
            "resources.not-found",
            message("none.tex", "the resource does not exist"),
        ),
        (
            "layout.hyphenation-file",
            message("wrong.tex", "there are no patterns in it"),
        ),
        (
            "resources.too-large",
            message("large.tex", "the resource has more than 300 bytes"),
        ),
    ];
    assert_eq!(files.events(), expected);
}

#[cfg(feature = "hyphenation")]
mod built_in {
    use super::*;

    fn all(language: &str, words: &[&str]) {
        let patterns = Hyphenator::built_in().patterns(&Context::default(), &tag(language));
        let patterns = patterns.expect("test: not stopped");
        let patterns = patterns.expect("test: patterns");
        for expected in words {
            let word = expected.replace('-', "");
            // The patterns count on it that the letters at the ends stay together.
            let [before, after] = patterns.bounds().map(|bound| bound as usize);
            let count = word.chars().count();
            let number = |at: u32| word[..at as usize].chars().count();
            let points = patterns.points(&word).into_iter();
            let points = points.filter(|&at| number(at) >= before && count - number(at) >= after);
            let mut found = word.clone();
            for at in points.collect::<Vec<_>>().into_iter().rev() {
                found.insert(at as usize, '-');
            }
            assert_eq!(found, *expected, "{language}");
        }
    }

    /// Published divisions: Appendix H of the TeXbook and the list of exceptions of its
    /// patterns, and the dictionary of Duden for German
    #[test]
    fn words_with_known_divisions() {
        all(
            "en",
            &[
                "hy-phen-ation",
                "con-cate-na-tion",
                "as-so-ciate",
                "present",
                "ta-ble",
            ],
        );
        all("eng", &["hy-phen-ation"]);
        all(
            "de",
            &[
                "sil-ben-tren-nung",
                "do-nau-dampf-schiff-fahrt",
                "ei-sen-bahn",
                "wör-ter-buch",
                "zu-cker",
            ],
        );
        all("fr", &["or-di-na-teur", "l'hô-pi-tal", "au-jour-d'hui"]);
    }

    /// The bounds are those of the authors of the patterns.
    #[test]
    fn languages_that_are_there() {
        let find = |language: &str| {
            let found = Hyphenator::built_in().patterns(&Context::default(), &tag(language));
            found.expect("test: not stopped")
        };
        for (language, bounds) in [
            ("en", [2, 3]),
            ("de", [2, 2]),
            ("nb", [2, 2]),
            ("fr", [2, 2]),
        ] {
            assert_eq!(
                find(language).map(|p| p.bounds()),
                Some(bounds),
                "{language}"
            );
        }
        // Their patterns have licences that the program does not allow.
        for language in [
            "nl", "sv", "ru", "uk", "el", "tr", "ca", "hu", "sk", "ja", "x",
        ] {
            assert!(find(language).is_none(), "{language}");
        }
        assert!(find("en-GB").is_some_and(|patterns| patterns.is_american()));
    }
}
