//! Help, version, formats, validation, messages.

use crate::common::*;
use crate::support::png_with_profile;

#[test]
fn help_names_the_program_and_its_unsupported_options() {
    let run = Dir::new().fop(&["--help"]).expect_code(0);
    let help = run.stdout_text();
    for text in [
        "Usage: fop",
        "Apache FOP",
        "EXIT CODES",
        "NOT SUPPORTED YET",
    ] {
        assert!(help.contains(text), "{text}");
    }
    assert!(run.stderr.is_empty());
}

#[test]
fn version_in_every_spelling() {
    let dir = Dir::new();
    for option in ["--version", "-version", "-V", "-v"] {
        let run = dir.fop(&[option]).expect_code(0);
        assert!(run
            .stdout_text()
            .contains(concat!("Version: ", env!("CARGO_PKG_VERSION"))));
    }
}

#[test]
fn basic_conversion() {
    let dir = Dir::new();
    let run = dir.fop(&["two.fo", "out.pdf"]).expect_code(0);
    assert_eq!(
        pdf_text(&dir.read("out.pdf")),
        ["Hello from page one", "Second page"]
    );
    assert!(run.stdout.is_empty(), "messages belong on stderr");
    run.expect_stderr("PDF rendered (2 pages)")
        .expect_stderr("Saved to out.pdf");
}

#[test]
fn the_extension_selects_the_format_in_any_case() {
    let dir = Dir::new();
    for (extension, magic) in FORMATS {
        for name in [
            format!("out.{extension}"),
            format!("OUT.{}", extension.to_uppercase()),
        ] {
            dir.fop(&["input.fo", &name]).expect_code(0);
            assert!(dir.read(&name).starts_with(magic), "{name}");
        }
    }
    let text = String::from_utf8(dir.read("out.txt")).expect("UTF-8");
    assert!(text.contains("Hello from page one"));
}

#[test]
fn a_mime_type_selects_the_format() {
    let dir = Dir::new();
    for (mime, magic) in [
        ("application/pdf", &b"%PDF-"[..]),
        ("image/svg+xml", b"<?xml"),
        ("application/postscript", b"%!PS"),
        ("image/png", b"\x89PNG"),
        ("image/jpeg", b"\xff\xd8"),
    ] {
        for option in ["--out", "--at"] {
            dir.fop(&["--fo", "input.fo", option, mime, "out.bin"])
                .expect_code(0);
            assert!(dir.read("out.bin").starts_with(magic), "{mime}");
        }
    }
}

#[test]
fn images_have_one_file_per_page() {
    let dir = Dir::new();
    dir.fop(&["two.fo", "out.png"]).expect_code(0);
    dir.fop(&["two.fo", "--jpeg", "photo.JPG"]).expect_code(0);
    assert_eq!(
        dir.files(),
        [
            "bad.fo",
            "input.fo",
            "out-page2.png",
            "out.png",
            "photo-page2.JPG",
            "photo.JPG",
            "two.fo"
        ]
    );
    // PNG: width and height are at bytes 16 to 23; 300pt x 400pt at 96 dpi
    // is 400 x 533.3, rounded up
    let size = |name: &str| dir.read(name)[16..24].to_vec();
    assert_eq!(size("out.png"), [0, 0, 1, 144, 0, 0, 2, 22]);
    dir.fop(&["input.fo", "out.png", "--dpi", "144"])
        .expect_code(0)
        .expect_stderr("out-page2.png is left over");
    assert_eq!(size("out.png"), [0, 0, 2, 88, 0, 0, 3, 32]);
}

/// Text in PNG output used to be missing, so all pages were the same.
#[test]
fn images_show_the_text_of_their_page() {
    let dir = Dir::new();
    dir.fop(&["two.fo", "out.png"]).expect_code(0);
    assert!(dir.read("out.png") != dir.read("out-page2.png"));
    dir.write("empty.fo", ONE_PAGE.replace("Hello from page one", ""));
    dir.fop(&["empty.fo", "empty.png"]).expect_code(0);
    assert!(dir.read("out.png") != dir.read("empty.png"));
}

/// As in Apache FOP. The pages used to be on top of each other in one file.
#[test]
fn svg_has_one_file_per_page() {
    let dir = Dir::new();
    dir.fop(&["two.fo", "out.svg"]).expect_code(0);
    assert_eq!(
        dir.files(),
        ["bad.fo", "input.fo", "out-page2.svg", "out.svg", "two.fo"]
    );
    for (name, own, other) in [
        ("out.svg", "Hello from page one", "Second page"),
        ("out-page2.svg", "Second page", "Hello from page one"),
    ] {
        let svg = dir.read(name);
        assert!(contains(&svg, own) && !contains(&svg, other), "{name}");
        assert!(contains(
            &svg,
            r#"width="300pt" height="400pt" viewBox="0 0 300 400""#
        ));
    }
    dir.fop(&["input.fo", "out.svg"])
        .expect_code(0)
        .expect_stderr("out-page2.svg is left over");
}

#[test]
fn characters_that_postscript_cannot_show_are_reported() {
    let dir = Dir::new();
    // Fonts of the system show Japanese, but another font does not stand in for a
    // character of private use.
    dir.write(
        "private.fo",
        ONE_PAGE.replace("Hello from page one", "caf\u{e9} \u{E000}"),
    );
    dir.fop(&["private.fo", "out.ps"])
        .expect_code(0)
        .expect_stderr("[fonts.glyph-missing]");
    let program = dir.read("out.ps");
    assert!(contains(&program, "(caf\\351 ) SH") && contains(&program, " eofill\n"));
}

#[test]
fn a_page_that_is_too_large_for_an_image_is_an_error() {
    let dir = Dir::new();
    dir.write(
        "big.fo",
        ONE_PAGE
            .replace("300pt", "1000000pt")
            .replace("400pt", "1000000pt"),
    );
    dir.fop(&["big.fo", "out.png"])
        .expect_code(1)
        .expect_stderr("Page 1")
        .expect_stderr("too many");
    assert!(!dir.exists("out.png"));
}

#[test]
fn validate_only() {
    let dir = Dir::new();
    let before = dir.files();
    let run = dir.fop(&["input.fo", "--validate-only"]).expect_code(0);
    assert_eq!(
        run.stdout_text(),
        "Document is valid (parsed without errors)\n"
    );
    let run = dir
        .fop(&["bad.fo", "--validate-only"])
        .expect_code(3)
        .expect_stderr("Failed to parse XSL-FO document bad.fo");
    assert!(run.stdout.is_empty());
    assert_eq!(dir.files(), before);
}

#[test]
fn statistics_go_to_stderr() {
    let dir = Dir::new();
    let run = dir.fop(&["two.fo", "out.pdf", "--stats"]).expect_code(0);
    assert!(run.stdout.is_empty());
    for line in ["Statistics:", "Parsing:", "Layout:", "Pages:        2"] {
        assert!(run.stderr.contains(line), "{line}: {}", run.stderr);
    }
}

#[test]
fn json_report() {
    let dir = Dir::new();
    let run = dir
        .fop(&[
            "two.fo",
            "out.pdf",
            "--stats",
            "--validate",
            "--output-format",
            "json",
        ])
        .expect_code(0);
    let report = run.json();
    assert_eq!(report["status"], "success");
    assert_eq!(report["exit_code"], 0);
    assert_eq!(report["rendering"]["pages"], 2);
    assert_eq!(report["total"]["output_bytes"], dir.read("out.pdf").len());
    assert_eq!(report["total"]["input_bytes"], two_pages().len());
    assert!(report["validation"]["issues"].is_array());

    // Quiet or not, the report was asked for
    let run = dir
        .fop(&["bad.fo", "-q", "--validate-only", "--output-format", "json"])
        .expect_code(3);
    let report = run.json();
    assert_eq!(report["status"], "error");
    assert_eq!(report["exit_code"], 3);
    assert_eq!(report["message"], "Failed to parse XSL-FO document bad.fo");
}

#[test]
fn quiet_is_silent() {
    let dir = Dir::new();
    for option in ["-q", "--quiet"] {
        let run = dir
            .fop(&["input.fo", "out.pdf", option, "--stats"])
            .expect_code(0);
        assert_eq!((run.stderr.as_str(), run.stdout_text()), ("", ""));
    }
    let run = dir
        .fop(&["input.fo", "--validate-only", "-q"])
        .expect_code(0);
    assert_eq!((run.stderr.as_str(), run.stdout_text()), ("", ""));
    // Problems are still reported
    dir.fop(&["input.fo", "out.svg", "-q", "--title", "T"])
        .expect_code(0)
        .expect_stderr("No effect on SVG output: --title");
    dir.fop(&["bad.fo", "out.pdf", "-q"])
        .expect_code(1)
        .expect_stderr("Failed to parse");
}

/// Fatal errors used to go through the logger, so this printed only the causes.
#[test]
fn errors_do_not_depend_on_the_log_level() {
    let run = Dir::new()
        .fop_with_rust_log(&["-q", "bad.fo", "out.pdf"], "off")
        .expect_code(1);
    assert!(
        run.stderr
            .starts_with("Error: Failed to parse XSL-FO document bad.fo\n"),
        "{}",
        run.stderr
    );
}

#[test]
fn no_progress_hides_the_phases() {
    let dir = Dir::new();
    let run = dir
        .fop(&["input.fo", "out.pdf", "--no-progress"])
        .expect_code(0);
    assert!(!run.stderr.contains("Parsed FO tree"), "{}", run.stderr);
}

#[test]
fn render_verify() {
    let dir = Dir::new();
    dir.fop(&["two.fo", "out.pdf", "--render-verify"])
        .expect_code(0)
        .expect_stderr("Render-verify complete (2 pages)");
    assert!(dir.read("out.pdf").starts_with(b"%PDF-"));
    // It used to be ignored silently for other formats
    dir.fop(&["input.fo", "out.svg", "--render-verify"])
        .expect_code(0)
        .expect_stderr("No effect on SVG output: --render-verify");
}

/// A document with an invalid value is processed with the initial value, but it
/// must not be called valid.
#[test]
fn validate_only_reports_the_warnings_about_the_document() {
    let dir = Dir::new();
    dir.write(
        "odd.fo",
        ONE_PAGE.replace("<fo:block>", "<fo:block color=\"no-colour\">"),
    );
    let run = dir.fop(&["odd.fo", "--validate-only"]).expect_code(0);
    assert_eq!(
        run.stdout_text().trim(),
        "Document can be processed, with 1 warning(s)"
    );
    let report = dir
        .fop(&["odd.fo", "-q", "--validate-only", "--output-format", "json"])
        .expect_code(0)
        .json();
    assert_eq!(report["validation"]["status"], "warning");
    let issues = report["validation"]["issues"]
        .as_array()
        .expect("test: a list");
    assert_eq!(issues.len(), 1);
    let issue = issues[0].as_str().expect("test: text");
    assert!(
        issue.starts_with("line 10") && issue.contains("no-colour"),
        "{issue}"
    );
}

/// What a document refers to has to exist. That needs no layout.
#[test]
fn validate_only_looks_up_references() {
    let dir = Dir::new();
    let link = r#"<fo:block id="a"><fo:basic-link internal-destination="b">"#;
    let lost = ONE_PAGE
        .replace("<fo:block>", link)
        .replace("</fo:block>", "</fo:basic-link></fo:block>")
        .replace("master-reference=\"", "master-reference=\"x");
    dir.write("lost.fo", &lost);
    let before = dir.files();
    let run = dir.fop(&["lost.fo", "--validate-only"]).expect_code(0);
    assert_eq!(
        run.stdout_text().trim(),
        "Document can be processed, with 2 warning(s)"
    );
    let report = dir
        .fop(&[
            "lost.fo",
            "-q",
            "--validate-only",
            "--output-format",
            "json",
        ])
        .expect_code(0)
        .json();
    let line_of = |part: &str| {
        let line = lost.lines().position(|line| line.contains(part));
        1 + line.expect("test: a line")
    };
    let expected = [
        (
            "layout.unknown-page-master",
            "error",
            line_of("<fo:page-sequence"),
        ),
        (
            "layout.unresolved-reference",
            "warning",
            line_of("<fo:basic-link"),
        ),
    ];
    let events = report["events"].as_array().expect("test: a list");
    let found: Vec<_> = events
        .iter()
        .map(|event| {
            let text = |name: &str| event[name].as_str().expect("test: text");
            let line = event["line"].as_u64().expect("test: a line");
            (text("id"), text("severity"), line as usize)
        })
        .collect();
    assert_eq!(found, expected);
    assert_eq!(report["validation"]["status"], "warning");
    let issues = report["validation"]["issues"].as_array();
    assert_eq!(issues.map(Vec::len), Some(2));

    // Strict validation refuses the document, by the option or the configuration file.
    let strict = "<fop><strict-validation>true</strict-validation></fop>";
    dir.write("strict.xconf", strict);
    for option in [&["--strict"][..], &["-c", "strict.xconf"]] {
        dir.fop(&[&["lost.fo", "--validate-only"], option].concat())
            .expect_code(3)
            .expect_stderr("layout.unknown-page-master");
        dir.fop(&[&["input.fo", "--validate-only"], option].concat())
            .expect_code(0);
        let relaxed = [&["lost.fo", "--validate-only", "--relaxed"], option].concat();
        dir.fop(&relaxed).expect_code(0);
    }
    std::fs::remove_file(dir.path("strict.xconf")).expect("test: remove");
    assert_eq!(dir.files(), before);
}

/// A property that XSL-FO requires was missing: this was exit code 1 without a place.
#[test]
fn a_missing_property_is_an_error_that_the_document_survives() {
    let dir = Dir::new();
    let picture = "<fo:block>\n<fo:external-graphic/>";
    let source = ONE_PAGE.replace("<fo:block>", picture);
    dir.write("missing.fo", &source);
    let line = source.lines().position(|line| line.contains("external"));
    let line = 1 + line.expect("test: a line");
    let message = format!(
        "line {line}, column 1: fo:external-graphic: the required property src is missing; the \
         object is left out [fo.missing-property]"
    );
    dir.fop(&["missing.fo", "out.pdf"])
        .expect_code(0)
        .expect_stderr(&message);
    assert!(dir.exists("out.pdf"));
    dir.fop(&["missing.fo", "stopped.pdf", "--abort-on", "error"])
        .expect_code(1)
        .expect_stderr("fo.missing-property");
    assert!(!dir.exists("stopped.pdf"));
}

/// The events of a JSON report without information, such as that about the fonts of the system
fn warnings(report: &serde_json::Value) -> Vec<&serde_json::Value> {
    let events = report["events"].as_array().expect("test: a list");
    let events = events.iter();
    events.filter(|event| event["severity"] != "info").collect()
}

/// The document with three pages, and this in the last two
fn with_pictures(picture: &str) -> String {
    let page = "<fo:block break-before=\"page\">a</fo:block>";
    let blocks = format!("{page}{page}{picture}{page}{picture}");
    let document = two_pages();
    let start = document.find("<fo:block").expect("test: a block");
    let end = document.find("</fo:flow>").expect("test: a flow");
    format!("{}{blocks}{}", &document[..start], &document[end..])
}

/// A picture that is used again is a form XObject in the PDF, which was not checked before.
#[test]
fn render_verify_draws_svg_pictures() {
    let dir = Dir::new();
    let picture = "<fo:block><fo:instream-foreign-object>\
         <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\">\
         <rect width=\"9\" height=\"9\" opacity=\"0.5\"/></svg>\
         </fo:instream-foreign-object></fo:block>";
    dir.write("svg.fo", with_pictures(&picture.repeat(2)));
    let args = [
        "svg.fo",
        "a.pdf",
        "--render-verify",
        "--strict",
        "--no-compress",
    ];
    dir.fop(&args)
        .expect_code(0)
        .expect_stderr("Render-verify complete (3 pages)");
    let pdf = dir.read("a.pdf");
    assert!(String::from_utf8_lossy(&pdf).contains("/Subtype /Form"));
}

/// The colours of an ICC profile are not converted. That is one event for all pages, which a
/// program finds in the report and can stop at. With `--strict`, it is a failure.
#[test]
fn render_verify_says_what_it_does_not_check() {
    let dir = Dir::new();
    dir.write("p.png", png_with_profile());
    let picture = "<fo:block><fo:external-graphic src=\"p.png\"/></fo:block>";
    dir.write("icc.fo", with_pictures(picture));
    let checked = |output: &str, more: &[&str]| {
        let args = [
            "icc.fo",
            output,
            "--render-verify",
            "--output-format",
            "json",
        ];
        dir.fop(&[&args[..], more].concat())
    };
    let run = checked("a.pdf", &[])
        .expect_code(0)
        .expect_stderr("Render-verify incomplete (3 pages, of which parts were not checked)");
    let report = run.json();
    let events = warnings(&report);
    let [event] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(event["id"], "verify.not-checked");
    assert_eq!(event["params"]["page"], "2");
    let message = event["message"].as_str().expect("test: a text");
    assert!(message.contains("on 2 pages, first on page 2"), "{message}");

    let run = checked("b.pdf", &["--strict"])
        .expect_code(3)
        .expect_stderr("Render-verify is incomplete: a part of the PDF cannot be checked");
    let report = run.json();
    assert_eq!(report["kind"], "validation");
    assert_eq!(report["exit_code"], 3);
    assert_eq!(warnings(&report).len(), 1);

    let run = checked("b.pdf", &["--abort-on", "warning"])
        .expect_code(1)
        .expect_stderr("Stopped by the event verify.not-checked");
    let report = run.json();
    assert_eq!(
        (&report["kind"], &report["code"]),
        (&"event".into(), &"verify.not-checked".into())
    );
    assert!(!dir.exists("b.pdf"));
}

/// Compare kind, code, file, line and column of the report of a run that fails.
fn assert_reported(dir: &Dir, args: &[&str], expected: serde_json::Value) {
    let run = dir.fop(&[args, &["-q", "--output-format", "json"]].concat());
    let report = run.json();
    let found = ["kind", "code", "file", "line", "column"].map(|name| &report[name]);
    assert_eq!(serde_json::json!(found), expected, "{args:?}: {report:#}");
    assert_eq!(report["status"], "error");
}

/// Reports that stdin, which has no name, is not XML.
fn assert_reported_without_file(dir: &Dir, args: &[&str]) {
    let args = [args, &["-q", "--output-format", "json"]].concat();
    let report = dir.fop_with_stdin(&args, "<a>").json();
    assert_eq!(report["kind"], "document", "{args:?}");
    assert_eq!(report.get("file"), None, "{args:?}");
    assert_eq!(report["line"], 1, "{args:?}");
}

/// The report has what `fop.FopError` of Python and `FopError` of JavaScript have. What is not
/// known is left out.
#[test]
fn json_report_of_a_fatal_error() {
    let dir = Dir::new();
    dir.write(
        "blue.fo",
        ONE_PAGE.replace("<fo:block>", "\n<fo:block color=\"no-colour\">"),
    );
    let (before, _) = ONE_PAGE.split_once("<fo:block>").expect("test: a block");
    let line = before.matches('\n').count() + 2;
    // A tag that does not end the last element, in the second line at the third character
    dir.write(
        "tag.fo",
        "<fo:root xmlns:fo=\"http://www.w3.org/1999/XSL/Format\">\n  </a>",
    );
    let absent = ();
    for (args, expected) in [
        (
            &["tag.fo", "o.pdf"][..],
            serde_json::json!(["document", absent, "tag.fo", 2, 3]),
        ),
        (
            &["blue.fo", "o.pdf", "--abort-on", "warning"],
            serde_json::json!(["event", "fo.invalid-property-value", "blue.fo", line, 1]),
        ),
        (
            &["two.fo", "o.pdf", "--limit", "pages=1"],
            serde_json::json!(["limit", "pages", absent, absent, absent]),
        ),
        (
            &["input.fo", "o.png", "--no-system-fonts"],
            serde_json::json!(["conversion", "font-missing", absent, absent, absent]),
        ),
        (
            &["none.fo", "o.pdf"],
            serde_json::json!(["io", absent, "none.fo", absent, absent]),
        ),
        // This one is found before the run begins.
        (
            &["input.fo", "o.pdf", "--font-file", "none.ttf"],
            serde_json::json!(["io", absent, "none.ttf", absent, absent]),
        ),
        (
            &["input.fo", "none/o.pdf"],
            serde_json::json!(["io", absent, "none", absent, absent]),
        ),
    ] {
        assert_reported(&dir, args, expected);
    }
    // A document could be on stdout, so the report is not.
    let args = ["input.fo", "-", "--font-file", "none.ttf"];
    let run = dir.fop(&[&args[..], &["--output-format", "json"]].concat());
    let run = run.expect_code(4).expect_stderr("\"file\": \"none.ttf\"");
    assert_eq!(run.stdout, b"");
    assert_reported_without_file(&dir, &["-", "o.pdf"]);
}

/// The same with a stylesheet
#[cfg(feature = "xslt")]
#[test]
fn json_report_of_a_transformation_that_fails() {
    let dir = Dir::new();
    dir.write("data.xml", "<data/>");
    let sheet = stylesheet("<xsl:value-of select='1 +'/>");
    let (before, _) = sheet
        .split_once("<xsl:value-of")
        .expect("test: the element");
    let last_line = before.lines().last().map_or(0, |line| line.chars().count());
    let xslt_place = (before.lines().count(), last_line + 1);
    dir.write("s.xsl", &sheet);
    let args = ["--xml", "data.xml", "--xsl", "s.xsl", "o.pdf"];
    let (line, column) = xslt_place;
    let expected = serde_json::json!(["stylesheet", "XPST0003", "s.xsl", line, column]);
    assert_reported(&dir, &args, expected);

    // This has a code of the library, and advice on the options of the command.
    dir.write("one.xml", "<chapter/>");
    let book = "<!DOCTYPE book [<!ENTITY one SYSTEM 'one.xml'>]>\n<book>&one;</book>";
    dir.write("book.xml", book);
    dir.write("plain.xsl", stylesheet("<xsl:value-of select='.'/>"));
    for last in ["o.pdf", "--validate-only"] {
        let expected = serde_json::json!(["document", "external-entity", "book.xml", 2, 7]);
        let args = ["--xml", "book.xml", "--xsl", "plain.xsl", last];
        assert_reported(&dir, &args, expected);
    }
    assert_reported_without_file(&dir, &["--xml", "-", "--xsl", "plain.xsl", "o.pdf"]);
}

/// What an SVG picture loses is an event with the place of the picture. The lines of the crate
/// that reads SVG are for its developers, and only there with `--verbose`.
#[test]
fn an_svg_picture_with_an_error_is_reported() {
    let dir = Dir::new();
    let picture = "<fo:instream-foreign-object>\
         <svg xmlns=\"http://www.w3.org/2000/svg\" width=\"9\" height=\"9\">\
         <rect id=\"r\" width=\"9\"/></svg></fo:instream-foreign-object><fo:block>";
    dir.write(
        "svg.fo",
        ONE_PAGE
            .replacen("<fo:block>", &format!("<fo:block>{picture}"), 1)
            .replacen("</fo:block>", "</fo:block></fo:block>", 1),
    );
    let run = dir.fop(&["svg.fo", "a.pdf", "--output-format", "json"]);
    let run = run.expect_code(0);
    assert!(!run.stderr.contains("usvg"), "{}", run.stderr);
    let report = run.json();
    let events = warnings(&report);
    assert_eq!(events.len(), 1);
    assert_eq!(events[0]["id"], "render.svg-simplified");
    let expected = "the rect \"r\" in an SVG image has no height and is left out";
    assert_eq!(events[0]["message"], expected);
    dir.fop(&["svg.fo", "a.pdf", "--verbose"])
        .expect_code(0)
        .expect_stderr("usvg");
    dir.fop(&["svg.fo", "b.pdf", "--abort-on", "warning"])
        .expect_code(1);
    assert!(!dir.exists("b.pdf"));
}
