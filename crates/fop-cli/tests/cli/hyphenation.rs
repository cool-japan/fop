//! Words that are divided: patterns of the program and of files, and the text in the PDF file.

use crate::common::*;
use crate::support::latin_font;

const TEX: &str = "% made for this test\n\\patterns{\nn1b\n}\n";
const XML: &str = r#"<?xml version="1.0"?><hyphenation-info><hyphen-min before="2" after="2"/><classes>aA bB dD eE kK nN oO rR wW</classes><exceptions/><patterns>r1d</patterns></hyphenation-info>"#;

/// A block for lines of 20 letters of Courier 10pt
fn document(language: &str, text: &str) -> String {
    let block = format!(
        r#"<fo:block font-family="Courier" font-size="10pt" end-indent="180pt" start-indent="0pt" hyphenate="true" xml:lang="{language}">"#
    );
    ONE_PAGE
        .replace("<fo:block>", &block)
        .replace("Hello from page one", text)
}

fn body(text: &str) -> Vec<String> {
    text.lines()
        .map(|line| line.trim().replace('\u{2010}', "-"))
        .filter(|line| !line.is_empty())
        .collect()
}

#[test]
fn patterns_of_the_user() {
    let dir = Dir::new();
    for name in ["conf/hyph", "other"] {
        std::fs::create_dir_all(dir.path(name)).expect("test: directory");
    }
    dir.write("nl.tex", TEX);
    dir.write("conf/hyph/nl.xml", XML);
    dir.write("conf/hyph/dutch.xml", XML);
    dir.write("in.fo", document("nl", "abcd efghi woordenboek"));
    let lines = |args: &[&str]| {
        let run = dir.fop(&[&["in.fo", "o.txt"], args].concat());
        let run = run.expect_code(0);
        (
            body(&String::from_utf8(dir.read("o.txt")).expect("test: UTF-8")),
            run.stderr,
        )
    };
    let config = |content: &str| dir.write("conf/fop.xconf", format!("<fop>{content}</fop>"));
    let (plain, messages) = lines(&[]);
    assert_eq!(plain, ["abcd efghi", "woordenboek"]);
    assert!(
        messages.contains("[layout.hyphenation-language]"),
        "{messages}"
    );

    let (tex, messages) = lines(&["--hyphenation", "nl=nl.tex"]);
    assert_eq!(tex, ["abcd efghi woorden-", "boek"]);
    assert!(!messages.contains("WARN"), "{messages}");

    let xml = ["abcd efghi woor-", "denboek"];
    for content in [
        "<hyphenation-base>hyph</hyphenation-base>",
        "<hyphenation-base>hyph</hyphenation-base><hyphenation-pattern lang='nl'>dutch</hyphenation-pattern>",
        "<hyphenation-pattern lang='nl' country='' extension='xml'>hyph/dutch.xml</hyphenation-pattern>",
    ] {
        config(content);
        let (found, messages) = lines(&["-c", "conf/fop.xconf"]);
        assert_eq!(found, xml, "{content}");
        assert!(!messages.contains("WARN"), "{messages}");
    }
    // The option wins over the file.
    let (found, _) = lines(&["-c", "conf/fop.xconf", "--hyphenation", "nl=nl.tex"]);
    assert_eq!(found, tex);
    // The files are read by the rules for all others.
    let (found, messages) = lines(&["--hyphenation", "nl=nl.tex", "--allow", "other"]);
    assert_eq!(found, plain);
    assert!(messages.contains("[resources.denied]"), "{messages}");

    for (content, message) in [
        (
            "<hyphenation-pattern lang='nl' extension='hyp'>nl</hyphenation-pattern>",
            "files with patterns that Apache FOP has compiled cannot be read",
        ),
        (
            "<hyphenation-pattern lang='x'>nl</hyphenation-pattern>",
            "the attributes lang and country are not codes",
        ),
        (
            "<hyphenation-base>none</hyphenation-base>",
            "<hyphenation-base> has no effect: there is no such directory",
        ),
    ] {
        config(content);
        let (_, messages) = lines(&["-c", "conf/fop.xconf"]);
        assert!(messages.contains(message), "{messages}");
    }
}

#[test]
fn mistakes_in_the_option() {
    let dir = Dir::new();
    dir.write("a.tex", TEX);
    for (option, code, message) in [
        ("a.tex", 2, "the form is LANG=FILE"),
        ("=a.tex", 2, "there is no language"),
        ("nl=none.tex", 4, "does not exist: none.tex"),
    ] {
        dir.fop(&["input.fo", "o.pdf", "--hyphenation", option])
            .expect_code(code)
            .expect_stderr(message);
    }
}

/// A reader that copies the text gets a soft hyphen, which it can leave out, in the place of
/// each hyphen that has been added.
#[test]
fn copied_words_have_no_hard_hyphen() {
    let dir = Dir::new();
    dir.write("boxes.ttf", latin_font("Boxes"));
    dir.write(
        "in.fo",
        document("de", "abcdef ghijkl mn Eisenbahn").replace("Courier", "Boxes"),
    );
    dir.fop(&["-q", "in.fo", "o.pdf", "--font-file", "boxes.ttf"])
        .expect_code(0);
    let text = pdf_text(&dir.read("o.pdf")).concat();
    assert!(text.contains("Eisen\u{AD}"), "{text:?}");
    let whole: String = text.replace('\u{AD}', "").split_whitespace().collect();
    assert_eq!(whole, "abcdefghijklmnEisenbahn");
}

/// A soft hyphen of the author is painted where a line ends at it, and only there. That needs
/// neither `hyphenate` nor a language.
#[test]
fn a_soft_hyphen_is_painted_at_the_end_of_a_line() {
    let dir = Dir::new();
    dir.write("boxes.ttf", latin_font("Boxes"));
    // The letters of the second font are narrower. In both the line has room for `Eisen-` only.
    for (font, text) in [
        ("Courier", "abc\u{AD}def ghijk Eisen\u{AD}bahn"),
        ("Boxes", "abc\u{AD}def ghijkl mn Eisen\u{AD}bahn"),
    ] {
        let plain = document("de", text).replace(r#"hyphenate="true" xml:lang="de""#, "");
        assert!(!plain.contains("hyphenate"), "{plain}");
        dir.write("in.fo", plain.replace("Courier", font));
        for output in ["o.pdf", "o.svg"] {
            dir.fop(&["-q", "in.fo", output, "--font-file", "boxes.ttf"])
                .expect_code(0);
        }
        let pdf = pdf_text(&dir.read("o.pdf")).concat();
        let count = pdf.matches(['\u{AD}', '-', '\u{2010}']).count();
        assert_eq!(count, 1, "{font}: {pdf:?}");
        let svg = String::from_utf8(dir.read("o.svg")).expect("test: UTF-8");
        let shown = [">-</tspan>", ">\u{2010}</tspan>"];
        let count: usize = shown.iter().map(|text| svg.matches(text).count()).sum();
        assert_eq!(count, 1, "{font}: {svg}");
    }
}
