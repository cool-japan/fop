//! The command writes what the library writes with the same settings.

use crate::common::{two_pages, Dir, SOURCE_DATE_EPOCH};
use fop::{
    Context, DocumentInformation, Format, Input, JpegOptions, Output, OutputOptions, PdfOptions,
    PngOptions,
};
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

/// Documents of many kinds; without the repository around this crate, only a short one
fn documents() -> Vec<(String, String)> {
    let corpus = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus");
    let names = [
        "docbook/book",
        "invoice/sixty-rows",
        "catalogue/garden",
        "bilingual/annual-report",
    ];
    let mut documents = vec![("two".to_string(), two_pages())];
    if corpus.is_dir() {
        documents.extend(names.map(|name| {
            let path = corpus.join(name).with_extension("fo");
            let text = std::fs::read_to_string(&path);
            let text = text.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            (name.replace('/', "-"), text)
        }));
    }
    documents
}

fn pdf_options(is_tagged: bool) -> PdfOptions {
    let seconds = SOURCE_DATE_EPOCH.parse().expect("test: number");
    PdfOptions {
        information: DocumentInformation {
            title: Some("Title".into()),
            ..DocumentInformation::default()
        },
        produced_at: Some(UNIX_EPOCH + Duration::from_secs(seconds)),
        is_tagged,
        ..PdfOptions::default()
    }
}

/// Converts with the library to files whose names begin with `library`.
fn convert(dir: &Dir, input: Input<'_>, options: impl Into<OutputOptions>, extension: &str) {
    let output = Output::to_file(options, dir.path(&format!("library.{extension}")));
    fop::process(input, output, &Context::new()).expect("test: library");
}

/// All files of the last conversion are those of the library, whose files are removed.
fn assert_same(dir: &Dir, what: &str) {
    let files = dir.files();
    let made: Vec<_> = files.iter().filter(|n| n.starts_with("command")).collect();
    let expected: Vec<_> = files.iter().filter(|n| n.starts_with("library")).collect();
    assert!(!made.is_empty(), "{what}");
    assert_eq!(made.len(), expected.len(), "{what}: {files:?}");
    for (made, expected) in made.into_iter().zip(expected) {
        assert_eq!(made.replace("command", "library"), **expected);
        assert!(dir.read(made) == dir.read(expected), "{what}: {made}");
        for name in [made, expected] {
            std::fs::remove_file(dir.path(name)).expect("test: remove");
        }
    }
}

#[test]
fn every_format_is_that_of_the_library() {
    let dir = Dir::new();
    for (name, document) in documents() {
        dir.write("document.fo", &document);
        let input = || Input::file(dir.path("document.fo"));
        let run = |extension: &str, options: &[&str]| {
            let output = format!("command.{extension}");
            // PNG and JPEG would take fonts of the system for the standard ones.
            let mut args = vec!["-q", "--no-system-fonts", "document.fo", &output];
            args.extend(options);
            dir.fop(&args).expect_code(0);
        };
        run("pdf", &["--title", "Title"]);
        convert(&dir, input(), pdf_options(false), "pdf");
        assert_same(&dir, &name);
        run("pdf", &["--title", "Title", "-a", "--jobs", "2"]);
        convert(&dir, input(), pdf_options(true), "pdf");
        assert_same(&dir, &name);
        for (extension, format) in [
            ("ps", Format::PostScript),
            ("svg", Format::Svg),
            ("txt", Format::Text),
        ] {
            run(extension, &[]);
            convert(&dir, input(), format, extension);
            assert_same(&dir, &name);
        }
    }
}

/// With rules and backgrounds only, so that no font of the system is necessary
#[test]
fn images_are_those_of_the_library() {
    let dir = Dir::new();
    dir.write("document.fo", crate::common::drawing());
    let input = || Input::file(dir.path("document.fo"));
    dir.fop(&["-q", "document.fo", "command.png", "--dpi", "150"])
        .expect_code(0);
    let options = PngOptions {
        resolution: Some(150),
    };
    convert(&dir, input(), options, "png");
    assert_same(&dir, "PNG");
    dir.fop(&["-q", "document.fo", "command.jpg", "--jpeg-quality", "40"])
        .expect_code(0);
    let options = JpegOptions {
        quality: Some(40),
        ..JpegOptions::default()
    };
    convert(&dir, input(), options, "jpg");
    assert_same(&dir, "JPEG");
}

#[cfg(feature = "xslt")]
#[test]
fn a_stylesheet_gives_the_file_of_the_library() {
    let dir = Dir::new();
    dir.write("data.xml", "<data/>");
    let sheet = crate::common::stylesheet("<xsl:value-of select='$a'/>");
    dir.write("style.xsl", sheet);
    dir.fop(&[
        "-q",
        "-xml",
        "data.xml",
        "-xsl",
        "style.xsl",
        "-param",
        "a",
        "words",
        "--title",
        "Title",
        "-pdf",
        "command.pdf",
    ])
    .expect_code(0);
    let sheet = fop::Stylesheet::file(dir.path("style.xsl")).with_parameter("a", "words");
    let input = Input::file(dir.path("data.xml")).with_stylesheet(sheet);
    convert(&dir, input, pdf_options(false), "pdf");
    assert_same(&dir, "XSLT");
}
