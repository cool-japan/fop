//! Every accepted PDF option must be visible in the file.

use crate::common::*;

/// A document with bookmarks and a language, and optionally XMP metadata.
fn document(xmp_title: Option<&str>) -> String {
    let declarations = xmp_title.map_or(String::new(), |title| {
        format!(
            r#"<fo:declarations><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF
            xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about=""
            xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{title}</dc:title>
            </rdf:Description></rdf:RDF></x:xmpmeta></fo:declarations>"#
        )
    });
    two_pages()
        .replace("<fo:root ", r#"<fo:root xml:lang="de" "#)
        .replace(
            "</fo:layout-master-set>",
            &format!(
                r#"</fo:layout-master-set>{declarations}<fo:bookmark-tree>
                <fo:bookmark internal-destination="two">
                <fo:bookmark-title>Chapter Two</fo:bookmark-title></fo:bookmark>
                </fo:bookmark-tree>"#
            ),
        )
}

#[test]
fn metadata_and_version() {
    let dir = Dir::new();
    dir.fop(&[
        "input.fo",
        "out.pdf",
        "--title",
        "My Title",
        "--author",
        "Jane Doe",
        "--subject",
        "Tests (größer)",
        "--keywords",
        "日本, fop",
        "--no-compress",
        "--pdf-version",
        "1.7",
    ])
    .expect_code(0);
    let pdf = dir.read("out.pdf");
    assert!(pdf.starts_with(b"%PDF-1.7\n"));
    for entry in [
        "/Title (My Title)",
        "/Author (Jane Doe)",
        "/Subject <546573747320286772F6DF657229>",
        // ISO 32000-1, 7.9.2.2: UTF-16BE with a byte order mark
        "/Keywords <FEFF65E5672C002C00200066006F0070>",
        "/CreationDate (D:20260102030405Z)",
        "<xmp:CreateDate>2026-01-02T03:04:05Z</xmp:CreateDate>",
        "<pdf:Keywords>日本, fop</pdf:Keywords>",
        "Hello from page one",
    ] {
        assert!(contains(&pdf, entry), "{entry}");
    }
}

#[test]
fn page_contents_are_compressed() {
    let dir = Dir::new();
    let line = "<fo:block>Hello from page one</fo:block>";
    dir.write("long.fo", ONE_PAGE.replace(line, &line.repeat(20)));
    dir.fop(&["long.fo", "small.pdf"]).expect_code(0);
    dir.fop(&["long.fo", "large.pdf", "--no-compress"])
        .expect_code(0);
    let (small, large) = (dir.read("small.pdf"), dir.read("large.pdf"));
    assert!(contains(&small, "/FlateDecode") && !contains(&small, "Hello from page one"));
    assert!(!contains(&large, "/FlateDecode") && contains(&large, "Hello from page one"));
    assert!(small.len() + 500 < large.len());
    assert_eq!(pdf_text(&small), pdf_text(&large));
}

/// ISO 19005-1, 6.4: nothing may be transparent. A file that claims the conformance
/// without having it must not be written.
///
/// The standard fonts are no reason any more where the system has fonts with the same
/// widths, because these are embedded; see
/// `standard_fonts_in_pdfa` in `tests/integration/pdf_fonts.rs` for the others.
#[test]
fn pdfa_fails_with_the_reasons() {
    let dir = Dir::new();
    let glass = drawing().replace("<fo:block ", r#"<fo:block opacity="0.5" "#);
    dir.write("glass.fo", glass);
    dir.fop(&["glass.fo", "out.pdf", "--pdfa"])
        .expect_code(1)
        .expect_stderr("cannot conform to PDF/A-1b")
        .expect_stderr("transparency is used on page 1 (6.4)");
    assert!(!dir.exists("out.pdf"));
    dir.write("drawing.fo", drawing());
    let title = "A & B <c>";
    dir.fop(&[
        "drawing.fo",
        "out.pdf",
        "--pdfa",
        "--title",
        title,
        "--author",
        "山田",
    ])
    .expect_code(0);
    let pdf = dir.read("out.pdf");
    for entry in [
        "<pdfaid:part>1</pdfaid:part>",
        "/Title (A & B <c>)",
        "A &amp; B &lt;c",
        "/Author <FEFF5C717530>",
        "<rdf:li>山田</rdf:li>",
    ] {
        assert!(contains(&pdf, entry), "{entry}");
    }
}

/// ISO 19005-1 has no transparency (6.4), ISO 19005-2 has (6.2.10).
#[test]
fn levels_of_pdfa() {
    let dir = Dir::new();
    let glass = "data:image/svg+xml,%3Csvg xmlns=%22http://www.w3.org/2000/svg%22 \
                 width=%2210%22 height=%2210%22%3E%3Crect width=%2210%22 height=%2210%22 \
                 opacity=%220.5%22/%3E%3C/svg%3E";
    let picture = format!(r#"<fo:block><fo:external-graphic src="url('{glass}')"/></fo:block>"#);
    let input = ONE_PAGE.replace("<fo:block>Hello from page one</fo:block>", &picture);
    assert!(input.contains(glass));
    dir.write("glass.fo", input);
    for (level, part, conformance) in [
        ("PDF/A-2b", 2, "B"),
        ("2u", 2, "U"),
        ("PDF/A-3b", 3, "B"),
        ("3u", 3, "U"),
    ] {
        let option = format!("--pdfa={level}");
        for threads in ["-j1", "-j2"] {
            dir.fop(&[
                "glass.fo",
                "out.pdf",
                &option,
                threads,
                "--validate",
                "--strict",
            ])
            .expect_code(0);
            let pdf = dir.read("out.pdf");
            assert!(contains(&pdf, &format!("<pdfaid:part>{part}<")));
            assert!(contains(
                &pdf,
                &format!("<pdfaid:conformance>{conformance}<")
            ));
        }
    }
    dir.fop(&["glass.fo", "refused.pdf", "--pdfa"])
        .expect_code(1)
        .expect_stderr("--pdfa-transparency flatten");
    assert!(!dir.exists("refused.pdf"));
    let flatten = [
        "glass.fo",
        "flat.pdf",
        "--pdfa",
        "--pdfa-transparency",
        "flatten",
        "--validate",
    ];
    dir.fop(&flatten)
        .expect_code(0)
        .expect_stderr("render.transparency-flattened");
    assert!(contains(&dir.read("flat.pdf"), "<pdfaid:part>1<"));
    dir.fop(&["glass.fo", "out.pdf", "--pdfa=PDF/A-1u"])
        .expect_code(2)
        .expect_stderr("the profiles are PDF/A-1a, 1b, 2a, 2b, 2u, 3a, 3b and 3u");
}

/// ISO 32000-1, 14.7 and ISO 14289-1. The document has no text, because that needs embedded
/// fonts, and those of the system are not known here.
#[test]
fn tagged_files() {
    let dir = Dir::new();
    dir.write(
        "in.fo",
        ONE_PAGE.replace("<fo:block>", r#"<fo:block role="H1">"#),
    );
    dir.fop(&["in.fo", "plain.pdf", "--no-compress"])
        .expect_code(0);
    assert!(!contains(&dir.read("plain.pdf"), "/StructTreeRoot"));
    dir.write(
        "fop.xconf",
        "<fop><accessibility>true</accessibility></fop>",
    );
    let common = ["in.fo", "a.pdf", "--no-compress", "--validate", "--strict"];
    let mut files = Vec::new();
    for more in [
        &["-a"][..],
        &["--accessibility", "-j2"],
        &["-c", "fop.xconf"],
    ] {
        dir.fop(&[&common, more].concat()).expect_code(0);
        files.push(dir.read("a.pdf"));
    }
    for entry in ["/Marked true", "/S /H1", "/H1 <</MCID 0>> BDC"] {
        assert!(contains(&files[0], entry), "{entry}");
    }
    assert!(files.iter().all(|file| *file == files[0]));

    let german = drawing().replace("<fo:root ", r#"<fo:root xml:lang="de" "#);
    dir.write("de.fo", german);
    dir.fop(&["de.fo", "ua.pdf", "--pdf-ua"])
        .expect_code(1)
        .expect_stderr("it has no title (7.1)");
    assert!(!dir.exists("ua.pdf"));
    for (options, entries) in [
        (
            &["--pdf-ua"][..],
            &["<pdfuaid:part>1<", "/DisplayDocTitle true"][..],
        ),
        (
            &["--pdfa=2a"],
            &["<pdfaid:conformance>A<", "/StructTreeRoot"],
        ),
        (
            &["--pdf-ua", "--pdfa=3a"],
            &["<pdfuaid:part>1<", "<pdfaid:part>3<"],
        ),
    ] {
        let common = ["de.fo", "ua.pdf", "--title", "T", "--validate", "--strict"];
        dir.fop(&[&common, options].concat()).expect_code(0);
        for entry in entries {
            assert!(contains(&dir.read("ua.pdf"), entry), "{options:?}: {entry}");
        }
    }
}

/// The sequential and the parallel renderer have different entry points, and
/// only one of them knows the FO tree.
#[test]
fn bookmarks_language_and_xmp_with_and_without_threads() {
    let dir = Dir::new();
    dir.write("doc.fo", document(Some("From XMP")));
    dir.fop(&["doc.fo", "one.pdf"]).expect_code(0);
    let pdf = dir.read("one.pdf");
    for entry in [
        "/Outlines",
        "/Title (Chapter Two)",
        "/Lang (de)",
        "<rdf:li xml:lang=\"x-default\">From XMP</rdf:li>",
        "/Title (From XMP)",
    ] {
        assert!(contains(&pdf, entry), "{entry}");
    }
    for jobs in ["0", "4"] {
        dir.fop(&["doc.fo", "many.pdf", "-j", jobs]).expect_code(0);
        assert!(dir.read("many.pdf") == pdf, "--jobs {jobs} differs");
    }
}

#[test]
fn metadata_of_the_document_takes_precedence() {
    let dir = Dir::new();
    dir.write("doc.fo", document(Some("From XMP")));
    dir.fop(&["doc.fo", "out.pdf", "--title", "CLI", "--author", "Jane"])
        .expect_code(0)
        .expect_stderr("--title is ignored, because the document defines it as 'From XMP'");
    let pdf = dir.read("out.pdf");
    assert!(contains(&pdf, "/Title (From XMP)"));
    assert!(contains(&pdf, "/Author (Jane)"));
}

#[test]
fn encryption() {
    let dir = Dir::new();
    dir.write("doc.fo", document(Some("Hidden")));
    for algorithm in ["rc4", "aes128", "aes256"] {
        for name in ["a.pdf", "b.pdf"] {
            dir.fop(&[
                "doc.fo",
                name,
                "-o",
                "own",
                "-u",
                "usr",
                "--no-compress",
                "--encryption",
                algorithm,
                "--validate",
                "--strict",
            ])
            .expect_code(0);
        }
        let (a, b) = (dir.read("a.pdf"), dir.read("b.pdf"));
        assert!(contains(&a, "/Encrypt") && contains(&a, "/Filter /Standard"));
        for text in ["Hello", "Chapter Two", "Hidden", "(de)", "xmpmeta"] {
            assert!(!contains(&a, text), "{algorithm}: {text}");
        }
        // AES needs a new initialisation vector for each string (ISO 32000-1, 7.6.2), and RC4
        // a new file ID, even with SOURCE_DATE_EPOCH.
        assert_ne!(a, b, "{algorithm}");
    }
    // The file ID is part of the key. RC4 with one key for two documents
    // reveals both of them (ISO 32000-1 §7.6.2, algorithm 1).
    let rc4 = |name: &str, content: String| {
        dir.write("other.fo", content);
        dir.fop(&["other.fo", name, "-u", "usr", "--encryption", "rc4"])
            .expect_code(0)
            .expect_stderr("RC4 encryption can be broken");
        let pdf = dir.read(name);
        let start = pdf.windows(5).position(|w| w == b"/ID [");
        let start = start.expect("there must be a file ID");
        pdf[start..start + 40].to_vec()
    };
    let hullo = ONE_PAGE.replace("Hello from page one", "Hullo from page one");
    assert_ne!(rc4("c.pdf", ONE_PAGE.to_string()), rc4("d.pdf", hullo));

    // The documents are the same here, but not the pictures that they name.
    let image = r#"<fo:external-graphic src="picture.svg"/>"#;
    let shows_picture = ONE_PAGE.replace("Hello from page one", image);
    let with_picture = |name: &str, color: &str| {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">"#;
        let rect = format!(r#"<rect width="9" height="9" fill="{color}"/></svg>"#);
        dir.write("picture.svg", format!("{svg}{rect}"));
        rc4(name, shows_picture.clone())
    };
    assert_ne!(
        with_picture("e.pdf", "#ff0000"),
        with_picture("f.pdf", "#00ff00")
    );

    // As in Apache FOP, `-u` may stand alone, but that protects nothing
    dir.fop(&["-q", "input.fo", "c.pdf", "-o", "own", "-u"])
        .expect_code(0)
        .expect_stderr("The user password is empty");
}

#[test]
fn the_version_follows_the_encryption() {
    let dir = Dir::new();
    for (args, version, warning) in [
        (&["--encryption", "rc4"][..], "1.4", false),
        (&["--encryption", "aes128"], "1.6", false),
        (&[], "1.7", false),
        (&["--pdf-version", "1.7"], "1.7", false),
        (&["--pdf-version", "1.5"], "1.7", true),
    ] {
        let args = [&["input.fo", "out.pdf", "-u", "usr"], args].concat();
        let run = dir.fop(&args).expect_code(0);
        let header = format!("%PDF-{version}\n");
        assert!(dir.read("out.pdf").starts_with(header.as_bytes()));
        assert_eq!(run.stderr.contains("is ignored"), warning, "{args:?}");
    }
}

#[test]
fn encryption_that_protects_nothing_or_is_impossible_is_refused() {
    let dir = Dir::new();
    for (args, message) in [
        (&["--encryption", "aes256"][..], "would protect nothing"),
        (&["-o", ""], "would protect nothing"),
        (
            &["-o", "パス", "--encryption", "aes128"],
            "outside PDFDocEncoding",
        ),
    ] {
        let args = [args, &["input.fo", "--pdf", "out.pdf"]].concat();
        dir.fop(&args).expect_code(2).expect_stderr(message);
        assert!(!dir.exists("out.pdf"));
    }
}

/// Each restriction clears its bit of /P (ISO 32000-1, table 22).
#[test]
fn restrictions() {
    let dir = Dir::new();
    for (option, bit) in [
        ("--noprint", 3),
        ("--noedit", 4),
        ("--nocopy", 5),
        ("--noannotations", 6),
        ("--nofillinforms", 9),
        ("--noaccesscontent", 10),
        ("--noassembledoc", 11),
        ("--noprinthq", 12),
    ] {
        dir.fop(&["input.fo", "out.pdf", option]).expect_code(0);
        let expected = format!("/P {}\n", -4 - (1 << (bit - 1)));
        assert!(contains(&dir.read("out.pdf"), &expected), "{option}");
    }
}

/// The fonts of the directory are embedded, whatever renders the pages. Characters
/// that the standard fonts lack are taken from them, and PDF/A becomes possible
/// (ISO 19005-1, 6.3.4).
#[test]
fn fonts_of_a_directory_are_embedded() {
    let Some(font) = crate::installed_font::dejavu_sans(400) else {
        eprintln!("skipped: DejaVu Sans is not installed");
        return;
    };
    let dir = Dir::new();
    std::fs::create_dir_all(dir.path("fonts/deeper")).expect("test: directory");
    dir.write("fonts/deeper/some.ttf", font);
    dir.write("fonts/notes.txt", "not a font");
    let text = "Grüße Привет";
    let named = r#"<fo:block font-family="DejaVuSans">"#;
    let input = ONE_PAGE
        .replace("Hello from page one", text)
        .replace("<fo:block>", named);
    dir.write("named.fo", &input);
    dir.write("unnamed.fo", input.replace(named, "<fo:block>"));

    for (input, options, subset_only) in [
        ("named.fo", &["--pdfa"][..], true),
        ("named.fo", &["-j2"], true),
        ("unnamed.fo", &["-u", "secret"], false),
        ("unnamed.fo", &[], false),
    ] {
        let mut args = vec![input, "out.pdf", "--font-dir", "fonts", "--no-compress"];
        args.extend(options);
        let run = dir.fop(&args).expect_code(0);
        assert!(!run.stderr.contains("no available font"), "{}", run.stderr);
        let pdf = dir.read("out.pdf");
        assert!(contains(&pdf, "+DejaVuSans\n"), "{options:?}");
        assert_eq!(!contains(&pdf, "/BaseFont /Times-Roman"), subset_only);
        if !options.contains(&"-u") {
            assert_eq!(pdf_text(&pdf), [text], "{options:?}");
        }
    }

    dir.fop(&["named.fo", "out.pdf", "--font-dir", "nowhere"])
        .expect_code(4)
        .expect_stderr("nowhere");
    std::fs::create_dir(dir.path("empty")).expect("test: directory");
    dir.fop(&["input.fo", "out.pdf", "--font-dir", "empty"])
        .expect_code(0)
        .expect_stderr("There are no TrueType or OpenType fonts in empty");
}

/// Japanese without `font-family` is shown and can be searched where the system has a
/// font for it.
#[test]
fn japanese_without_a_font_family() {
    const TEXT: &str = "日本語の文章です。名前はまだ無い。吾輩は";
    let fonts = crate::installed_font::installed_fonts();
    if !fonts.families().any(|name| name.contains(" CJK ")) {
        eprintln!("skipped: no font of Noto CJK is installed");
        return;
    }
    let dir = Dir::new();
    let input = ONE_PAGE.replace("Hello from page one", TEXT);
    dir.write("japanese.fo", input);
    for options in [&["--no-compress"][..], &["--no-compress", "-j2"]] {
        let mut args = vec!["japanese.fo", "out.pdf"];
        args.extend(options);
        let run = dir.fop(&args).expect_code(0);
        assert!(!run.stderr.contains("glyph"), "{}", run.stderr);
        let pdf = dir.read("out.pdf");
        assert!(contains(&pdf, "/Subtype /CIDFontType0"), "{options:?}");
        assert_eq!(pdf_text(&pdf), [TEXT], "{options:?}");
    }
}
