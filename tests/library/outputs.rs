use super::*;
use fop::{
    DocumentInformation, EncryptionOptions, ErrorKind, Format, JpegOptions, PdfALevel, PdfOptions,
    PdfVersion, PngOptions,
};

/// Width and height from the header of a PNG file
fn png_size(png: &[u8]) -> (u32, u32) {
    assert!(png.starts_with(b"\x89PNG\r\n\x1a\n"));
    let number = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().expect("test: PNG"));
    (number(16), number(20))
}

fn contains(data: &[u8], needle: &str) -> bool {
    data.windows(needle.len())
        .any(|part| part == needle.as_bytes())
}

#[path = "../../crates/fop-fonts/tests/support/build_font.rs"]
#[allow(dead_code)]
mod build_font;

/// PNG and JPEG draw all text, and use no font of the system that nobody has asked for (a
/// decision of the owner for 0.2.0), so they need a font that is given.
fn with_font() -> Context {
    let letters: String = (' '..='~').collect();
    let font = build_font::FontBuilder::new("Boxes").chars(&letters, 500);
    Context::new().with_font_bytes(font.build())
}

/// Without a font there is an error that names it, and nothing is written.
#[test]
fn pictures_of_text_need_a_font() {
    let fo = document("<fo:block font-family=\"monospace\">Hello</fo:block>");
    let directory = directory();
    for (format, name) in [(Format::Png, "PNG"), (Format::Jpeg, "JPEG")] {
        let output = Output::to_file(format, directory.path().join("out"));
        let error = process(Input::text(&fo), output, &Context::new()).expect_err("test: no font");
        assert_eq!(error.kind(), ErrorKind::Conversion);
        assert_eq!(error.code(), Some(fop::Error::FONT_MISSING));
        assert_eq!(
            error.explain(),
            format!(
                "Failed to render {name}: the font Courier has to be drawn, but there is no font \
                 file that can stand in for it; give one with the same widths, such as \
                 Liberation Mono, or allow the fonts of the system"
            )
        );
        assert_eq!(names(&directory), [""; 0]);
        let (_, report) = convert(Input::text(&fo), format, &with_font()).expect("test: a font");
        assert_eq!(ids(&report), [""; 0]);
    }
}

#[test]
fn every_format() {
    let fo = document("<fo:block>Hello</fo:block>");
    for (format, start) in [
        (Format::Pdf, &b"%PDF-1."[..]),
        (Format::PostScript, b"%!PS-Adobe-3.0"),
        (Format::Svg, b"<?xml"),
        (Format::Png, b"\x89PNG"),
        (Format::Jpeg, b"\xff\xd8\xff"),
        (Format::Text, b"Hello"),
    ] {
        let (data, report) = match convert(Input::text(&fo), format, &with_font()) {
            Ok(result) => result,
            Err(error) => panic!("{format:?}: {}", error.explain()),
        };
        assert!(data.starts_with(start), "{format:?}");
        assert_eq!(
            (report.pages, report.bytes),
            (1, data.len() as u64),
            "{format:?}"
        );
        assert!(report.files.is_empty());
    }
}

#[test]
fn a_file_for_each_page() {
    let directory = directory();
    let fo = two_pages();
    let path = directory.path().join("out.png");
    let output = Output::to_file(Format::Png, &path);
    let report = process(Input::text(&fo), output, &with_font()).expect("test: converted");
    let second = directory.path().join("out-page2.png");
    assert_eq!(report.files, [path.clone(), second.clone()]);
    assert_eq!(names(&directory), ["out-page2.png", "out.png"]);
    let size = |path| std::fs::metadata(path).expect("test: file").len();
    assert_eq!(report.bytes, size(&path) + size(&second));

    // PDF has all pages in one file.
    let path = directory.path().join("out.pdf");
    let output = Output::to_file(Format::Pdf, &path);
    let report = process(Input::text(&fo), output, &Context::new()).expect("test: converted");
    assert_eq!((report.pages, report.files), (2, vec![path]));
}

#[test]
fn pages_for_a_function() {
    let fo = two_pages();
    let mut pages = Vec::new();
    let mut add = |number, page| {
        pages.push((number, page));
        Ok(())
    };
    let output = Output::to_pages(
        PngOptions {
            resolution: Some(144),
        },
        &mut add,
    );
    process(Input::text(&fo), output, &with_font()).expect("test: converted");
    assert_eq!(pages.len(), 2);
    for (index, (number, page)) in pages.iter().enumerate() {
        assert_eq!(*number, index + 1);
        // 300 by 400 points are 600 by 800 pixels of 1/144 inch.
        assert_eq!(png_size(page), (600, 800));
    }

    let mut add = |_, _| Ok(());
    let output = Output::to_pages(Format::Pdf, &mut add);
    let error = process(Input::text(&fo), output, &Context::new()).expect_err("test: refused");
    assert_eq!(error.kind(), ErrorKind::Options);

    let mut fail = |number, _| match number {
        2 => Err(std::io::Error::other("full")),
        _ => Ok(()),
    };
    let output = Output::to_pages(Format::Svg, &mut fail);
    let error = process(Input::text(&fo), output, &Context::new()).expect_err("test: full");
    assert_eq!(error.kind(), ErrorKind::Io);
    assert_eq!(error.explain(), "Failed to write page 2: full");
}

/// One picture cannot show two pages, and no page is left out.
#[test]
fn two_pages_for_one_picture() {
    let error = convert(Input::text(two_pages()), Format::Png, &with_font());
    let error = error.expect_err("test: refused");
    assert!(error.to_string().contains("2 pages"), "{error}");
}

#[test]
fn pdf_options() {
    let fo = document("<fo:block>Hello</fo:block>");
    let options = PdfOptions {
        version: Some(PdfVersion::V1_6),
        information: DocumentInformation {
            title: Some("Plan".into()),
            author: Some("Ada".into()),
            ..DocumentInformation::default()
        },
        is_tagged: true,
        ..PdfOptions::default()
    };
    let (pdf, _) = convert(Input::text(&fo), options, &Context::new()).expect("test: converted");
    assert!(pdf.starts_with(b"%PDF-1.6"));
    for entry in ["/Title (Plan)", "/Author (Ada)", "/StructTreeRoot"] {
        assert!(contains(&pdf, entry), "{entry}");
    }
    let (plain, _) = convert(Input::text(&fo), Format::Pdf, &Context::new()).expect("test: PDF");
    assert!(!contains(&plain, "/Title") && !contains(&plain, "/StructTreeRoot"));

    let options = PdfOptions {
        encryption: EncryptionOptions {
            user_password: Some(String::new()),
            owner_password: Some("o".into()),
            ..EncryptionOptions::default()
        },
        ..PdfOptions::default()
    };
    let (pdf, report) = convert(Input::text(&fo), options, &Context::new()).expect("test: PDF");
    assert!(contains(&pdf, "/Encrypt"));
    assert_eq!(ids(&report), [fop::events::EMPTY_USER_PASSWORD.as_str()]);
}

/// ISO 19005 forbids encryption, and needs embedded fonts, of which there are none here.
#[test]
fn what_pdfa_does_not_allow() {
    let fo = document("<fo:block>Hello</fo:block>");
    let mut options = PdfOptions {
        pdfa: Some(PdfALevel::A2b),
        ..PdfOptions::default()
    };
    let error = convert(Input::text(&fo), options.clone(), &Context::new());
    let error = error.expect_err("test: no font");
    assert_eq!(error.kind(), ErrorKind::Conformance, "{}", error.explain());

    options.encryption.owner_password = Some("o".into());
    let error = convert(Input::text(&fo), options, &Context::new());
    let error = error.expect_err("test: encrypted");
    assert_eq!(error.kind(), ErrorKind::Options);
}

#[test]
fn quality_of_jpeg() {
    let fo = document("<fo:block font-size=\"60pt\">Hello</fo:block>");
    let size = |quality| {
        let options = JpegOptions {
            quality: Some(quality),
            ..JpegOptions::default()
        };
        convert(Input::text(&fo), options, &with_font()).map(|(data, _)| data.len())
    };
    assert!(size(5).expect("test: small") < size(100).expect("test: large"));
    for quality in [0, 101] {
        let error = size(quality).expect_err("test: refused");
        assert_eq!(error.kind(), ErrorKind::Options);
    }
}

#[test]
fn a_conversion_that_fails_leaves_files_alone() {
    let directory = directory();
    let old = write(&directory, "out.pdf", "old");
    for document in [document("</fo:nothing>"), two_pages()] {
        let limits = fop::Limits::default().with_max_pages(Some(1));
        let context = Context::new().with_limits(limits);
        let output = Output::to_file(Format::Pdf, &old);
        assert!(process(Input::text(&document), output, &context).is_err());
        assert_eq!(names(&directory), ["out.pdf"]);
        assert_eq!(std::fs::read(&old).expect("test: file"), b"old");
    }
    // Also not the document itself, whichever page would get its name
    let input = write(&directory, "out-page2.svg", two_pages());
    let output = Output::to_file(Format::Svg, directory.path().join("out.svg"));
    let error = process(Input::file(&input), output, &Context::new()).expect_err("test: same");
    assert_eq!(error.kind(), ErrorKind::Options);
    assert!(error.to_string().contains("out-page2.svg"), "{error}");
    assert_eq!(names(&directory), ["out-page2.svg", "out.pdf"]);

    // nor the configuration file or a catalog
    let configuration = write(&directory, "fop.xconf", "<fop/>");
    let catalog = write(&directory, "catalog.xml", "<catalog/>");
    let context = Context::new()
        .with_configuration_file(&configuration)
        .with_catalog(&catalog);
    for file in [configuration, catalog] {
        let output = Output::to_file(Format::Pdf, &file);
        let error = process(Input::text(two_pages()), output, &context).expect_err("test: same");
        assert_eq!(error.kind(), ErrorKind::Options);
    }

    let input = write(&directory, "in.fo", two_pages());
    let output = Output::to_file(Format::Pdf, &input);
    let error = process(Input::file(&input), output, &Context::new()).expect_err("test: same");
    assert_eq!(error.kind(), ErrorKind::Options);
    assert_eq!(
        std::fs::read(&input).expect("test: file"),
        two_pages().as_bytes()
    );
}

/// The flow after these declarations
fn with_declarations(declarations: &str) -> String {
    let declarations =
        format!("<fo:declarations>{declarations}</fo:declarations><fo:page-sequence ");
    document("<fo:block>Hello</fo:block>").replacen("<fo:page-sequence ", &declarations, 1)
}

/// What is said about metadata, and whether the file has the title
fn metadata(declarations: &str) -> (Vec<(String, Option<String>)>, bool) {
    let fo = with_declarations(declarations);
    let options = PdfOptions {
        compress: Some(false),
        ..PdfOptions::default()
    };
    let (pdf, report) = convert(Input::text(&fo), options, &Context::new()).expect("test: PDF");
    let events = report.events.iter();
    let events = events.map(|event| (event.id.to_string(), Some(event.message.clone())));
    (events.collect(), contains(&pdf, "/Title (Plan)"))
}

const DESCRIPTION: &str = "<rdf:Description rdf:about=\"\" \
     xmlns:dc=\"http://purl.org/dc/elements/1.1/\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\
     <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Plan</rdf:li></rdf:Alt></dc:title>";
const RDF: &str = "xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"";

/// What of the metadata does not reach the file is an event, which a program sees and
/// `abort_on` can stop at. `x:xmpmeta` around the metadata is optional (ISO 16684-1).
#[test]
fn metadata_that_are_left_out_are_reported() {
    let rdf = format!("<rdf:RDF {RDF}>{DESCRIPTION}</rdf:Description></rdf:RDF>");
    assert_eq!(metadata(&rdf), (Vec::new(), true));
    let wrapped = format!("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">{rdf}</x:xmpmeta>");
    assert_eq!(metadata(&wrapped), (Vec::new(), true));

    let wrong = wrapped.replace("adobe:ns:meta/", "urn:other");
    let (events, has_title) = metadata(&wrong);
    // The title of the file is not a part of the metadata stream.
    assert!(has_title);
    let [(id, Some(message))] = &events[..] else {
        panic!("{events:?}");
    };
    assert_eq!(id, "render.metadata-left-out");
    assert!(message.contains("neither x:xmpmeta (adobe:ns:meta/) nor rdf:RDF"));

    let date = "<xmp:CreateDate>yesterday</xmp:CreateDate></rdf:Description>";
    let (events, has_title) = metadata(&rdf.replace("</rdf:Description>", date));
    assert!(has_title);
    let expected = "the creation date in the XMP metadata is ignored: \"yesterday\" is not a date \
                    such as 2026-02-20T12:00:00Z";
    let expected = (
        "render.pdf-entry-ignored".to_string(),
        Some(expected.to_string()),
    );
    assert_eq!(events, [expected]);
}

/// ISO 32000-1, 7.6.3.3: 32 bytes of a password count in the algorithms before AES-256. If
/// both passwords are the same, the first one is taken for that of the owner (7.6.3.4).
#[test]
fn passwords_that_do_not_count_as_a_whole_are_reported() {
    let fo = document("<fo:block>Hello</fo:block>");
    let run = |owner: &str, user: &str, algorithm| {
        let options = PdfOptions {
            encryption: EncryptionOptions {
                user_password: Some(user.into()),
                owner_password: Some(owner.into()),
                algorithm: Some(algorithm),
                permissions: fop_render::PdfPermissions {
                    allow_print: false,
                    ..Default::default()
                },
            },
            ..PdfOptions::default()
        };
        let (_, report) = convert(Input::text(&fo), options, &Context::new()).expect("test: PDF");
        let events = report.events.iter();
        let events = events.map(|event| {
            let password = event.param("password").unwrap_or_default();
            format!("{} {password}", event.id)
        });
        events.collect::<Vec<_>>()
    };
    use fop_render::EncryptionAlgorithm::{Aes128, Aes256};
    let long = "a".repeat(33);
    assert_eq!(run(&long, "u", Aes256), [""; 0]);
    assert_eq!(run(&long[..32], "u", Aes128), [""; 0]);
    let shortened = "options.password-shortened owner";
    assert_eq!(run(&long, "u", Aes128), [shortened]);
    let useless = "options.useless-restrictions ";
    assert_eq!(run("same", "same", Aes256), [useless]);
    // The same 32 bytes
    assert_eq!(run(&long, &long[..32], Aes128), [shortened, useless]);
}
