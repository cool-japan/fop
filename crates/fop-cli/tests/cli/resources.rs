//! Fonts, files that the document names, limits, and what is said about them.

use crate::common::*;
use crate::support::build_font::FontBuilder;
use crate::support::{bmp, latin_font, picture_document};

/// How often a text is in another
fn count(text: &str, part: &str) -> usize {
    text.matches(part).count()
}

/// Whether the system has a font with Japanese letters, as the program itself sees it
fn has_japanese_font(dir: &Dir) -> bool {
    dir.write("probe.fo", ONE_PAGE.replace("Hello from page one", "日"));
    let run = dir.fop(&["-q", "probe.fo", "probe.pdf"]).expect_code(0);
    let found = !run.stderr.contains("[fonts.glyph-missing]");
    if !found {
        eprintln!("skipped: no font with Japanese letters is installed");
    }
    found
}

#[test]
fn japanese_needs_no_option_in_any_format() {
    const TEXT: &str = "日本語の文章です。";
    let dir = Dir::new();
    if !has_japanese_font(&dir) {
        return;
    }
    dir.write("ja.fo", ONE_PAGE.replace("Hello from page one", TEXT));
    // None of these letters is in it, and no font for boxes in their place.
    dir.write("no.fo", ONE_PAGE.replace("Hello from page one", ""));
    for (format, _) in FORMATS {
        let name = format!("ja.{format}");
        let run = dir.fop(&["-q", "ja.fo", &name]).expect_code(0);
        assert_eq!(run.stderr, "", "{format}");
        let file = dir.read(&name);
        match format {
            "pdf" => assert_eq!(pdf_text(&file), [TEXT]),
            "txt" => assert!(contains(&file, TEXT)),
            // The font is named, and each letter has its place.
            "svg" => {
                assert!(TEXT.chars().all(|c| contains(&file, &c.to_string())));
                assert!(!contains(&file, "Times"));
            }
            // Fonts of the system are embedded as outlines.
            "ps" => assert!(contains(&file, "/FontType 3")),
            _ => {
                let without = dir.fop(&["-q", "no.fo", &name]).expect_code(0);
                assert_eq!(without.stderr, "", "{format}");
                assert!(file.len() > dir.read(&name).len() + 500, "{format}");
            }
        }
    }
}

/// Every format measures and paints with the font of the option. Its letters are half
/// an em wide: 19 letters of 12pt are 114pt.
#[test]
fn a_font_of_the_options_is_used_in_every_format() {
    let dir = Dir::new();
    std::fs::create_dir(dir.path("fonts")).expect("test: directory");
    dir.write("fonts/boxes.ttf", latin_font("Boxes"));
    dir.write("boxes.ttf", latin_font("Boxes"));
    dir.write(
        "font.fo",
        ONE_PAGE.replace("<fo:block>", r#"<fo:block font-family="Boxes">"#),
    );
    for font in [["--font-dir", "fonts"], ["--font-file", "boxes.ttf"]] {
        for (format, mark) in [("pdf", "+Boxes"), ("svg", "Boxes"), ("ps", "/FontType 3")] {
            let name = format!("o.{format}");
            let mut args = vec!["-q", "font.fo", &name, "--no-system-fonts", "--no-compress"];
            if format != "pdf" {
                args.pop();
            }
            args.extend(font);
            let run = dir.fop(&args).expect_code(0);
            assert_eq!(run.stderr, "", "{format}");
            assert!(contains(&dir.read(&name), mark), "{format}");
        }
        // The standard fonts would need one of the system here; this one does not.
        let args = [
            "-q",
            "font.fo",
            "o.png",
            "--no-system-fonts",
            font[0],
            font[1],
        ];
        assert_eq!(dir.fop(&args).expect_code(0).stderr, "");
        // Plain text has no fonts, and says so.
        dir.fop(&["-q", "font.fo", "o.txt", font[0], font[1]])
            .expect_code(0)
            .expect_stderr(&format!("No effect on text output: {}", font[0]));
    }
    for args in [["--font-file", "none.ttf"], ["--font-dir", "none"]] {
        dir.fop(&["input.fo", "o.pdf", args[0], args[1]])
            .expect_code(4)
            .expect_stderr("does not exist: none");
    }
}

/// Without the fonts of the system, none of them is used, also not in PNG and JPEG (a decision
/// of the owner for 0.2.0). An error names the font that is missing and the options that help.
#[test]
fn no_font_of_the_system_is_used_against_the_wish_of_the_user() {
    let dir = Dir::new();
    dir.write("own.ttf", latin_font("Own"));
    std::fs::create_dir(dir.path("fonts")).expect("test: directory");
    dir.write("fonts/own.ttf", latin_font("Own"));
    let config = "<fop><renderers><renderer mime='image/png'><fonts/></renderer>\
                  <renderer mime='image/jpeg'><fonts/></renderer></renderers></fop>";
    dir.write("no-auto.xconf", config);
    let run = |output: &str, args: &[&str]| {
        let mut all = vec!["-q", "input.fo", output];
        all.extend(args);
        dir.fop(&all)
    };
    for output in ["o.png", "o.jpg"] {
        // As in Apache FOP, a configuration of fonts has to ask for those of the system.
        for without in [&["--no-system-fonts"][..], &["-c", "no-auto.xconf"]] {
            let found = run(output, without).expect_code(1);
            for text in [
                "has to be drawn, but there is no font file that can stand in for it",
                "such as Liberation",
                "--font-file or --font-dir",
                "<auto-detect/>",
            ] {
                assert!(found.stderr.contains(text), "{output}: {}", found.stderr);
            }
            assert!(!dir.exists(output));
        }
        for own in [["--font-file", "own.ttf"], ["--font-dir", "fonts"]] {
            let found = run(output, &[&["--no-system-fonts"], &own[..]].concat());
            assert_eq!(found.expect_code(0).stderr, "");
            std::fs::remove_file(dir.path(output)).expect("test: remove");
        }
    }
    // These formats have the standard fonts themselves.
    for output in ["o.pdf", "o.ps", "o.svg"] {
        assert_eq!(
            run(output, &["--no-system-fonts"]).expect_code(0).stderr,
            ""
        );
    }
    // Text under the filter of a picture is drawn in every format.
    let picture = "<svg xmlns='http://www.w3.org/2000/svg' width='90' height='30' \
                   font-family='Courier'><filter id='f'><feGaussianBlur stdDeviation='1'/>\
                   </filter><text y='20' filter='url(#f)'>Word</text></svg>";
    dir.write("p.svg", picture);
    dir.write("picture.fo", picture_document("p.svg"));
    let none = ["-q", "picture.fo", "p.pdf", "--no-system-fonts"];
    let found = dir.fop(&none).expect_code(1);
    let expected = "the font Courier has to be drawn";
    assert!(found.stderr.contains(expected), "{}", found.stderr);
    dir.fop(&[&none[..], &["--font-file", "own.ttf"]].concat())
        .expect_code(0);

    // A symbol of the standard fonts comes from any font that has it.
    let symbol = '\u{25CF}';
    let font = FontBuilder::new("Dot").chars(&format!("abc{symbol}"), 700);
    dir.write("dot.ttf", font.build());
    let dot = String::from_utf8(dir.read("input.fo")).expect("test: text");
    let start = dot.find("<fo:flow").expect("test: a flow");
    let flow = format!(
        "<fo:flow flow-name='xsl-region-body'><fo:block>{symbol}<fo:instream-foreign-object>\
         <svg xmlns='http://www.w3.org/2000/svg' width='90' height='30'><text y='20' \
         stroke='red'>{symbol}</text></svg></fo:instream-foreign-object></fo:block></fo:flow>\
         </fo:page-sequence></fo:root>"
    );
    dir.write("dot.fo", format!("{}{flow}", &dot[..start]));
    let args = ["-q", "dot.fo", "dot.png", "--no-system-fonts"];
    let found = dir.fop(&args).expect_code(1);
    let expected = "the font ZapfDingbats has to be drawn";
    assert!(found.stderr.contains(expected), "{}", found.stderr);
    let found = dir.fop(&[&args[..], &["--font-file", "dot.ttf"]].concat());
    assert_eq!(found.expect_code(0).stderr, "");

    let found = run("o.pdf", &["--no-system-fonts", "--render-verify"]).expect_code(0);
    assert!(
        found.stderr.contains("installed fonts are not to be used"),
        "{}",
        found.stderr
    );
    // What is not drawn is a failure with `--strict`. A font of the user is in the file, so that
    // everything can be checked.
    let own = String::from_utf8(dir.read("input.fo")).expect("test: text");
    let own = own.replacen("<fo:root ", "<fo:root font-family='Own' ", 1);
    dir.write("own.fo", own);
    let strict = [
        "-q",
        "--no-system-fonts",
        "--render-verify",
        "--strict",
        "--font-file",
        "own.ttf",
    ];
    dir.fop(&[&strict[..], &["input.fo", "strict.pdf"]].concat())
        .expect_code(3)
        .expect_stderr("[verify.not-checked]");
    assert!(!dir.exists("strict.pdf"));
    let found = dir.fop(&[&strict[..], &["own.fo", "strict.pdf"]].concat());
    assert_eq!(found.expect_code(0).stderr, "");
}

/// Outside of the allowed directories, a file that is there and one that is not get
/// the same answer. The document is written without the picture.
#[test]
fn a_resource_outside_the_allowed_directories_is_refused() {
    let dir = Dir::new();
    for name in ["public", "private"] {
        std::fs::create_dir(dir.path(name)).expect("test: directory");
        dir.write(&format!("{name}/logo.bmp"), bmp(2, 1, [255, 0, 0]));
    }
    let refused = "line 11, column 17: the image logo.bmp cannot be shown: access is not allowed";
    dir.write("private.fo", picture_document("private/logo.bmp"));
    dir.write("escape.fo", picture_document("public/../private/logo.bmp"));
    dir.write("missing.fo", picture_document("private/sub/logo.bmp"));
    dir.write("public.fo", picture_document("public/logo.bmp"));
    for input in ["private.fo", "escape.fo", "missing.fo"] {
        let args = [
            "-q",
            input,
            "o.pdf",
            "--no-system-fonts",
            "--allow",
            "public",
        ];
        let run = dir.fop(&args).expect_code(0);
        assert_eq!(count(&run.stderr, refused), 1, "{input}: {}", run.stderr);
        assert_eq!(count(&run.stderr, "[resources.denied]"), 1);
        assert_eq!(pdf_text(&dir.read("o.pdf")), ["Hello from page one"]);

        dir.write("o.pdf", "old");
        let strict: Vec<_> = args.into_iter().chain(["--abort-on", "error"]).collect();
        let run = dir.fop(&strict).expect_code(1);
        assert_eq!(count(&run.stderr, refused), 1, "{input}: {}", run.stderr);
        assert!(run
            .stderr
            .ends_with("Error: Stopped by the event resources.denied\n"));
        assert_eq!(dir.read("o.pdf"), b"old");
    }
    let run = dir
        .fop(&["-q", "public.fo", "o.pdf", "--allow", "public"])
        .expect_code(0);
    assert!(!run.stderr.contains("[resources."), "{}", run.stderr);
    dir.fop(&["public.fo", "o.pdf", "--allow", "nowhere"])
        .expect_code(4)
        .expect_stderr("cannot allow access below nowhere");
}

#[test]
fn references_are_relative_to_the_input_or_the_option() {
    let dir = Dir::new();
    std::fs::create_dir_all(dir.path("sub/pictures")).expect("test: directory");
    dir.write("sub/logo.bmp", bmp(2, 1, [255, 0, 0]));
    dir.write("sub/doc.fo", picture_document("logo.bmp"));
    let found = |args: &[&str], stdin: &str| {
        let args: Vec<_> = ["-q", "--no-system-fonts", "--ps", "o.ps"]
            .iter()
            .chain(args)
            .copied()
            .collect();
        let run = dir.fop_with_stdin(&args, stdin).expect_code(0);
        (!run.stderr.contains("[resources.not-found]"), run.stderr)
    };
    let document = picture_document("logo.bmp");
    // The directory of the document, not the working directory
    assert!(found(&["sub/doc.fo"], "").0);
    // A directory with and without a separator, a file in it, and a URI
    let uri = format!("file://{}/", dir.path("sub").display());
    for base in ["sub", "sub/", "sub/other.fo", &uri] {
        assert!(found(&["-", "--base-uri", base], &document).0, "{base}");
    }
    assert!(!found(&["sub/doc.fo", "--base-uri", "sub/pictures"], "").0);
    let (is_found, messages) = found(&["-"], &document);
    assert!(!is_found);
    assert!(messages.contains("there is no base URI"), "{messages}");
}

/// The run ends with the documented code, and there is no new file: no temporary one, and
/// no first pages. That of an earlier run stays as it was.
#[test]
fn a_run_that_is_stopped_leaves_no_file() {
    let dir = Dir::new();
    let long: String = (0..20_000)
        .map(|i| format!("<fo:block>Paragraph number {i}</fo:block>"))
        .collect();
    let long = ONE_PAGE.replace("<fo:block>Hello from page one</fo:block>", &long);
    for format in ["pdf", "ps", "svg", "png", "txt"] {
        dir.write(&format!("o.{format}"), "old");
        let before = dir.files();
        for (input, option, message) in [
            ("two.fo", ["--limit", "pages=1"], "pages (maximum 1)"),
            (
                "two.fo",
                ["--limit", "output-bytes=5"],
                "output bytes (maximum 5)",
            ),
            ("two.fo", ["--limit", "nodes=3"], "nodes (maximum 3)"),
            ("two.fo", ["--limit", "areas=1"], "areas (maximum 1)"),
            (
                "two.fo",
                ["--limit", "input-bytes=99"],
                "input bytes (maximum 99)",
            ),
            (
                "two.fo",
                ["--limit", "depth=3"],
                "nesting depth (maximum 3)",
            ),
            (
                "-",
                ["--timeout", "0.2"],
                "the time limit of the job is exceeded",
            ),
        ] {
            let name = format!("o.{format}");
            let run = dir
                .fop_with_stdin(&["-q", input, &name, option[0], option[1]], &long)
                .expect_code(1)
                .expect_stderr(message);
            assert_eq!(count(&run.stderr, "Error: "), 1);
            assert_eq!(dir.files(), before, "{format} {option:?}");
            assert_eq!(dir.read(&name), b"old", "{format} {option:?}");
        }
        // One more is enough.
        dir.fop(&["-q", "two.fo", &format!("o.{format}"), "--limit", "pages=2"])
            .expect_code(0);
        assert_ne!(dir.read(&format!("o.{format}")), b"old");
    }
    dir.fop(&["two.fo", "--validate-only", "--limit", "nodes=3"])
        .expect_code(3);
}

/// The first image is written before the second one is painted, but nobody sees it if
/// that fails.
#[test]
fn images_are_visible_when_all_are_complete() {
    let dir = Dir::new();
    let before = dir.files();
    for format in ["png", "jpg"] {
        let (first, second) = (format!("o.{format}"), format!("o-page2.{format}"));
        dir.fop(&["-q", "two.fo", &first]).expect_code(0);
        let sizes = [&first, &second].map(|name| dir.read(name).len());
        for name in [&first, &second] {
            std::fs::remove_file(dir.path(name)).expect("test: remove");
        }
        let run = |limit: usize| {
            let limit = format!("output-bytes={limit}");
            dir.fop(&["-q", "two.fo", &first, "--limit", &limit])
        };
        run(sizes[0] + sizes[1] - 1)
            .expect_code(1)
            .expect_stderr("output bytes (maximum");
        assert_eq!(dir.files(), before, "{format}");

        // A directory in the place of the second page
        std::fs::create_dir(dir.path(&second)).expect("test: mkdir");
        let failed = run(sizes[0] + sizes[1]);
        std::fs::remove_dir(dir.path(&second)).expect("test: rmdir");
        assert_eq!(count(&failed.stderr, "Error: "), 1);
        failed
            .expect_code(4)
            .expect_stderr("Output path is a directory");
        assert_eq!(dir.files(), before, "{format}");

        run(sizes[0] + sizes[1]).expect_code(0);
        for (name, size) in [&first, &second].into_iter().zip(sizes) {
            assert_eq!(dir.read(name).len(), size);
            std::fs::remove_file(dir.path(name)).expect("test: remove");
        }
    }
}

/// A picture beyond a limit is left out, and the run goes on.
#[test]
fn a_picture_beyond_a_limit_is_left_out() {
    let dir = Dir::new();
    // 54 bytes for the headers, 3 for each pixel
    dir.write("logo.bmp", bmp(100, 1, [255, 0, 0]));
    dir.write("logo.fo", picture_document("logo.bmp"));
    let run = |limit: &str| {
        dir.fop(&[
            "-q",
            "logo.fo",
            "o.pdf",
            "--no-system-fonts",
            "--limit",
            limit,
        ])
        .expect_code(0)
    };
    run("resource-bytes=353").expect_stderr("more than 353 bytes");
    assert!(!run("resource-bytes=354").stderr.contains("bytes"));
    run("image-pixels=99").expect_stderr("[images.too-large]");
    assert!(!run("image-pixels=100").stderr.contains("images."));
    assert_eq!(pdf_text(&dir.read("o.pdf")), ["Hello from page one"]);
}

#[test]
fn each_problem_is_shown_once() {
    let dir = Dir::new();
    let twice = picture_document("none.bmp").replace(
        "<fo:external-graphic",
        r#"&#x16A0;&#x16A0;<fo:external-graphic src="none.bmp"/><fo:external-graphic"#,
    );
    // The parser finds this one, and the text uses it again in a list of its own.
    dir.write(
        "odd.fo",
        twice.replace("<fo:block>Hello", "<fo:block odd='1'>Hello"),
    );
    for (format, jobs) in [("pdf", "1"), ("pdf", "2"), ("ps", "1")] {
        let name = format!("o.{format}");
        let mut args = vec!["-q", "odd.fo", &name, "--no-system-fonts"];
        if jobs != "1" {
            args.extend(["--jobs", jobs]);
        }
        let run = dir.fop(&args).expect_code(0);
        for (event, place) in [
            ("[fo.unknown-property]", "line 10, column 7: "),
            ("[resources.not-found]", "line 11, column 33: "),
            ("[fonts.glyph-missing]", ""),
        ] {
            assert_eq!(count(&run.stderr, event), 1, "{event}: {}", run.stderr);
            assert!(run.stderr.contains(place), "{place}: {}", run.stderr);
        }
        assert_eq!(run.stderr.lines().count(), 3, "{}", run.stderr);
    }

    // The parser fails after it has found something: that is still shown.
    dir.write(
        "odd.fo",
        twice.replace("<fo:block>Hello", "<fo:block odd='1'><"),
    );
    let run = dir.fop(&["-q", "odd.fo", "o.pdf"]).expect_code(1);
    assert_eq!(count(&run.stderr, "odd is not"), 1, "{}", run.stderr);
}

/// Even if messages of its severity are not shown otherwise
#[test]
fn the_message_that_stops_the_run_is_shown_once() {
    let dir = Dir::new();
    dir.write("logo.fo", picture_document("none.bmp"));
    let message = "line 11, column 17: the image none.bmp cannot be shown";
    for (severity, option) in [("error", "-q"), ("info", "-q"), ("info", "-v")] {
        let changed = format!("resources={severity}");
        let run = dir
            .fop(&[
                "logo.fo",
                "o.pdf",
                "--no-system-fonts",
                option,
                "--severity",
                &changed,
                "--abort-on",
                severity,
            ])
            .expect_code(1)
            .expect_stderr("Error: Stopped by the event resources.not-found");
        assert_eq!(count(&run.stderr, message), 1, "{}", run.stderr);
    }
}

/// Text output needs no fonts, so nothing about them can stop it.
#[test]
fn fonts_do_not_stop_text_output() {
    let dir = Dir::new();
    dir.write("ja.fo", ONE_PAGE.replace("Hello from page one", "日本"));
    for (severity, abort_on) in [("info", "info"), ("error", "error"), ("fatal", "fatal")] {
        let fonts = format!("fonts={severity}");
        let glyphs = format!("fonts.glyph-missing={severity}");
        for changed in [&fonts, &glyphs] {
            let options = ["--severity", changed, "--abort-on", abort_on];
            let run = |args: &[&str]| dir.fop(&[&["-q", "ja.fo"], args, &options].concat());
            assert_eq!(run(&["o.txt"]).expect_code(0).stderr, "");
            assert!(contains(&dir.read("o.txt"), "日本"));
            run(&["o.pdf", "--no-system-fonts"])
                .expect_code(1)
                .expect_stderr("Stopped by the event fonts.glyph-missing");
        }
    }
}

#[test]
fn events_in_the_json_report() {
    let dir = Dir::new();
    dir.write("logo.fo", picture_document("none.bmp"));
    let run = dir
        .fop(&[
            "logo.fo",
            "o.pdf",
            "--no-system-fonts",
            "--severity",
            "resources=warning",
            "--output-format",
            "json",
        ])
        .expect_code(0);
    let report = run.json();
    let events = report["events"].as_array().expect("a list");
    assert_eq!(events.len(), 1, "{events:?}");
    assert_eq!(events[0]["id"], "resources.not-found");
    assert_eq!(events[0]["severity"], "warning");
    assert_eq!(events[0]["line"], 11);
    assert_eq!(events[0]["column"], 17);
    let message = events[0]["message"].as_str().expect("a text");
    assert_eq!(
        message,
        "the image none.bmp cannot be shown: the resource does not exist"
    );
    let path = events[0]["params"]["path"].as_str().expect("a path");
    assert!(path.ends_with("none.bmp"));
}

#[test]
fn wrong_values_change_nothing() {
    let dir = Dir::new();
    dir.write("o.pdf", "old");
    for (option, value, message) in [
        ("--timeout", "0", "above 0"),
        ("--timeout", "1e300", "above 0"),
        ("--timeout", "NaN", "above 0"),
        ("--limit", "pages", "NAME=NUMBER"),
        ("--limit", "pages=many", "'many' is neither"),
        ("--limit", "sheets=1", "there is no limit 'sheets'"),
        ("--limit", "depth=201", "200 at most"),
        ("--limit", "depth=none", "200 at most"),
        ("--abort-on", "nothing", "Invalid severity: nothing"),
        ("--severity", "fonts", "NAME=SEVERITY"),
        ("--severity", "fonts=bad", "Invalid severity: bad"),
        ("--base-uri", "", "--base-uri"),
        ("--base-uri", "http://host:port/", "is not a URI"),
    ] {
        dir.fop(&["input.fo", "o.pdf", option, value])
            .expect_code(2)
            .expect_stderr(message);
        assert_eq!(dir.read("o.pdf"), b"old");
    }
}
