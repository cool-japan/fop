//! Command lines as Apache FOP accepts them.

use crate::common::*;

#[test]
fn output_options() {
    let dir = Dir::new();
    for (format, magic) in FORMATS {
        let option = format!("-{format}");
        dir.fop(&["-fo", "input.fo", &option, "out.bin"])
            .expect_code(0);
        assert!(dir.read("out.bin").starts_with(magic), "{option}");
    }
    dir.fop(&["-fo", "input.fo", "-out", "image/svg+xml", "out.bin"])
        .expect_code(0);
    assert!(contains(&dir.read("out.bin"), "<svg"));
    dir.fop(&["-fo", "input.fo", "positional.pdf"])
        .expect_code(0);
    assert_eq!(
        pdf_text(&dir.read("positional.pdf")),
        ["Hello from page one"]
    );
}

/// `-out` used to be read as `-o` with the owner password `ut`: the file was
/// encrypted with a password that nobody had chosen.
#[test]
fn out_is_not_an_owner_password() {
    let dir = Dir::new();
    dir.fop(&["input.fo", "out.pdf", "-out"])
        .expect_code(2)
        .expect_stderr("option '-out' needs two values");
    assert!(!dir.exists("out.pdf"));
}

#[test]
fn unknown_and_unsupported_words_are_errors() {
    let dir = Dir::new();
    for (word, message) in [
        ("-conserve", "--conserve is not supported yet"),
        ("-flush", "--flush is not supported yet"),
        ("-a", "--accessibility (-a) is not supported yet"),
        ("-x", "'-x' is not supported"),
        ("-at", "use -out <mime> <file>"),
        ("-print", "'-print' is not supported"),
        ("-nonsense", "unknown option '-nonsense'"),
        ("-stats", "did you mean '--stats'?"),
    ] {
        let run = dir
            .fop(&["-fo", "input.fo", "-pdf", "out.pdf", word])
            .expect_code(2)
            .expect_stderr(message);
        assert!(run.stdout.is_empty());
    }
    assert!(!dir.exists("out.pdf"));
}

#[test]
fn restrictions() {
    let dir = Dir::new();
    dir.fop(&[
        "-fo", "input.fo", "-pdf", "out.pdf", "-o", "own", "-noprint", "-nocopy",
    ])
    .expect_code(0);
    // ISO 32000-1 table 22: bit 3 is printing, bit 5 is copying
    assert!(contains(&dir.read("out.pdf"), "/P -24"), "bits 3 and 5");
    dir.fop(&[
        "-fo",
        "input.fo",
        "-pdf",
        "out.pdf",
        "-o",
        "own",
        "-nofillinforms",
        "-noaccesscontent",
        "-noassembledoc",
        "-noprinthq",
    ])
    .expect_code(0);
    // Bits 9 (256), 10 (512), 11 (1024) and 12 (2048)
    assert!(contains(&dir.read("out.pdf"), "/P -3844"), "bits 9 to 12");
}

#[test]
fn pdfa1b() {
    let dir = Dir::new();
    dir.write("drawing.fo", drawing());
    dir.fop(&["-fo", "drawing.fo", "-pdfa1b", "out.pdf"])
        .expect_code(0);
    let pdf = dir.read("out.pdf");
    assert!(contains(&pdf, "<pdfaid:part>1</pdfaid:part>"));
    assert!(contains(&pdf, "/GTS_PDFA1"));
}

#[cfg(feature = "xslt")]
#[test]
fn xslt_parameters_are_passed_on_unchanged() {
    let dir = Dir::new();
    dir.write("data.xml", "<data/>");
    dir.write(
        "style.xsl",
        stylesheet("[<xsl:value-of select='$a'/>][<xsl:value-of select='$b'/>]"),
    );
    dir.fop(&[
        "-xml",
        "data.xml",
        "-xsl",
        "style.xsl",
        "-param",
        "a",
        "-pdf",
        "-param",
        "b",
        "x y",
        "-pdf",
        "out.pdf",
    ])
    .expect_code(0);
    assert_eq!(pdf_text(&dir.read("out.pdf")), ["[-pdf][x y]"]);
}

#[cfg(feature = "xslt")]
#[test]
fn foout() {
    let dir = Dir::new();
    dir.write("data.xml", "<data/>");
    dir.write("style.xsl", stylesheet("&#233;"));
    dir.fop(&["-xml", "data.xml", "-xsl", "style.xsl", "-foout", "out.fo"])
        .expect_code(0);
    assert_eq!(dir.files().len(), 6, "there is no other output");
    // The saved document is one that the program can read.
    dir.fop(&["-fo", "out.fo", "-pdf", "out.pdf"])
        .expect_code(0);
    assert_eq!(pdf_text(&dir.read("out.pdf")), ["\u{e9}"]);
}
