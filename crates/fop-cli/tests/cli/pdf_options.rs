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
        "Tests",
        "--pdf-version",
        "1.7",
    ])
    .expect_code(0);
    let pdf = dir.read("out.pdf");
    assert!(pdf.starts_with(b"%PDF-1.7\n"));
    for entry in [
        "/Title (My Title)",
        "/Author (Jane Doe)",
        "/Subject (Tests)",
    ] {
        assert!(contains(&pdf, entry), "{entry}");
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
    dir.fop(&["input.fo", "a.pdf", "-o", "own", "-u", "usr"])
        .expect_code(0);
    dir.write(
        "other.fo",
        ONE_PAGE.replace("Hello from page one", "Hullo from page one"),
    );
    dir.fop(&["other.fo", "b.pdf", "-o", "own", "-u", "usr"])
        .expect_code(0);
    let (a, b) = (dir.read("a.pdf"), dir.read("b.pdf"));
    assert!(contains(&a, "/Encrypt") && contains(&a, "/Filter /Standard"));
    assert!(!contains(&a, "Hello"), "the text must be encrypted");

    // The file ID is part of the key. RC4 with one key for two documents
    // reveals both of them (ISO 32000-1 §7.6.2, algorithm 1).
    let id = |pdf: &[u8]| {
        let start = pdf
            .windows(5)
            .position(|w| w == b"/ID [")
            .expect("there must be a file ID");
        pdf[start..start + 40].to_vec()
    };
    assert_ne!(id(&a), id(&b));

    // As in Apache FOP, `-u` may stand alone, but that protects nothing
    dir.fop(&["-q", "input.fo", "c.pdf", "-o", "own", "-u"])
        .expect_code(0)
        .expect_stderr("The user password is empty");
}

/// These gave files that no reader can open, or that open without a password.
#[test]
fn requests_that_would_not_protect_the_document_are_refused() {
    let dir = Dir::new();
    dir.write("doc.fo", document(None));
    for (args, code, message) in [
        (
            &["input.fo", "-o", "own", "--encryption", "aes256"][..],
            2,
            "aes256 is not supported yet",
        ),
        (
            &["input.fo", "--encryption", "aes256"],
            2,
            "aes256 is not supported yet",
        ),
        (&["input.fo", "-u", "usr"], 2, "without any password"),
        (&["input.fo", "-o", "pässwort"], 2, "non-ASCII"),
        (&["input.fo", "--noprint"], 2, "without any password"),
        (&["input.fo", "--encryption", "rc4"], 2, "owner password"),
        // Only page contents are encrypted; the title would become garbage
        (&["doc.fo", "-o", "own"], 1, "documents with bookmarks"),
    ] {
        let args = [args, &["--pdf", "out.pdf"]].concat();
        dir.fop(&args).expect_code(code).expect_stderr(message);
        assert!(!dir.exists("out.pdf"));
    }
}
