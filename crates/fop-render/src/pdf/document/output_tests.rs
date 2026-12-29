//! Tests of the bytes that [`DocumentStream`] writes

use fop_types::Length;

use super::by_hand::{ByHand, PdfPage};
use super::object::{decode_text_string, PdfDict, PdfValue};
use super::parse::SyntaxReader;
use super::*;
use crate::pdf::image::ImageXObject;
use crate::pdf::security::EncryptionAlgorithm;
use crate::pdf::security::PdfPermissions;
use crate::pdf::validator::{PdfValidator, ValidationResult};

const ALGORITHMS: [EncryptionAlgorithm; 3] = [
    EncryptionAlgorithm::Rc4128,
    EncryptionAlgorithm::Aes128,
    EncryptionAlgorithm::Aes256,
];

fn page(text: &str) -> PdfPage {
    let mut page = PdfPage::new(Length::from_pt(400.0), Length::from_pt(300.0));
    let pt = Length::from_pt;
    page.add_text(text, pt(72.0), pt(200.0), pt(12.0));
    page
}

fn bytes(document: &ByHand) -> Vec<u8> {
    let data = document.to_bytes().expect("test: writable");
    let result = PdfValidator::new().validate_pdf(&data);
    assert!(!result.has_errors(), "{result:?}");
    data
}

fn contains(data: &[u8], needle: &[u8]) -> bool {
    data.windows(needle.len()).any(|window| window == needle)
}

/// The dictionary that the reference with a key in the trailer leads to
fn trailer_dict(data: &[u8], key: &str) -> PdfDict {
    let text = String::from_utf8_lossy(data);
    let tail = &text[text.rfind("trailer").expect("test: trailer")..];
    let reference = tail.split(&format!("/{key} ")).nth(1).expect("test: key");
    let number = reference.split(' ').next().expect("test: number");
    let start = data
        .windows(number.len() + 7)
        .position(|w| w == format!("\n{number} 0 obj").as_bytes())
        .expect("test: object");
    let mut reader = SyntaxReader::new(data, start);
    reader.object_header().expect("test: header");
    let value = reader.value().expect("test: value");
    value.as_dict().expect("test: dictionary").clone()
}

fn info_text(info: &PdfDict, key: &str) -> String {
    let bytes = info.get(key).and_then(PdfValue::as_bytes);
    decode_text_string(bytes.unwrap_or_else(|| panic!("test: /{key}")))
}

fn file_id(data: &[u8]) -> String {
    let text = String::from_utf8_lossy(data);
    let start = text.find("/ID [<").expect("test: /ID") + 6;
    text[start..start + 32].to_string()
}

/// A document that has text in every place where a PDF can have it
fn secret_document() -> (ByHand, Vec<&'static [u8]>) {
    let mut document = ByHand::new();
    document.info.title = Some("SECRETTITLE".to_string());
    document.info.author = Some("SECRETAUTHOR".to_string());
    document.info.subject = Some("SECRETSUBJECT".to_string());
    document.info.keywords = Some("SECRETKEYWORDS".to_string());
    document.info.lang = Some("en".to_string());
    // The name of a place is in the file only if a program outside of it can ask for it.
    let name = "SECRETDEST".to_string();
    let place = Destination {
        page_index: 0,
        left: 1.0,
        top: 1.0,
    };
    document.destinations.insert(name.clone(), place);
    document.named_destinations.push(name);
    let mut first = page("SECRETTEXT");
    let pt = Length::from_pt;
    for destination in [LinkDestination::External(
        "https://example.com/SECRETURI".to_string(),
        WindowUse::AsUsual,
    )] {
        first.add_link_annotation(pt(1.0), pt(1.0), pt(9.0), pt(9.0), destination);
    }
    document.images.push(ImageXObject {
        width: 4,
        height: 3,
        color_space: "DeviceGray".to_string(),
        bits_per_component: 8,
        filter: "DCTDecode".to_string(),
        data: b"\xFF\xD8SECRETIMAGE".to_vec(),
        ..ImageXObject::default()
    });
    first.content.extend_from_slice(b"q /Im0 Do Q\n");
    document.add_page(first);
    document.set_outline(PdfOutline {
        items: vec![PdfOutlineItem {
            title: "SECRETBOOKMARK".to_string(),
            page_index: Some(0),
            children: vec![],
            ..Default::default()
        }],
    });
    document.set_xmp_metadata(
        "<x:xmpmeta><rdf:RDF><rdf:Description><dc:rights>SECRETRIGHTS</dc:rights>\
         </rdf:Description></rdf:RDF></x:xmpmeta>"
            .to_string(),
    );
    let secrets: Vec<&'static [u8]> = vec![
        b"SECRETTITLE",
        b"SECRETAUTHOR",
        b"SECRETSUBJECT",
        b"SECRETKEYWORDS",
        b"SECRETTEXT",
        b"SECRETURI",
        b"SECRETDEST",
        b"SECRETIMAGE",
        b"SECRETBOOKMARK",
        b"SECRETRIGHTS",
    ];
    (document, secrets)
}

/// ISO 32000-1, 7.6.1: encryption applies to all strings and streams
#[test]
fn encryption_leaves_no_plaintext() {
    let (mut document, secrets) = secret_document();
    // Compression would hide a stream that was not encrypted.
    document.compress = false;
    let plain = bytes(&document);
    for secret in &secrets {
        assert!(
            contains(&plain, secret),
            "{}",
            String::from_utf8_lossy(secret)
        );
    }
    for algorithm in ALGORITHMS {
        let security =
            PdfSecurity::with_algorithm("owner", "user", PdfPermissions::default(), algorithm);
        document.encrypt(security).expect("test: no PDF/A");
        let data = bytes(&document);
        for secret in secrets
            .iter()
            .chain(&[&b"SECRET"[..], b"xmpmeta", b"COOLJAPAN"])
        {
            assert!(
                !contains(&data, secret),
                "{algorithm:?}: {}",
                String::from_utf8_lossy(secret)
            );
            let hex: String = secret.iter().map(|b| format!("{b:02X}")).collect();
            assert!(!contains(&data, hex.as_bytes()), "{algorithm:?}: {hex}");
        }
        for password in ["owner", "user"] {
            let result = PdfValidator::new()
                .with_password(password)
                .validate_pdf(&data);
            assert!(!result.has_errors(), "{algorithm:?}: {result:?}");
        }
    }
}

/// The dictionary computed in advance encrypts just the same
#[test]
fn encryption_with_a_computed_dictionary() {
    let (mut document, secrets) = secret_document();
    document.compress = false;
    let security = PdfSecurity::new_aes128("owner", "user", PdfPermissions::default());
    let dict = security.compute_encryption_dict(b"0123456789abcdef");
    document
        .set_encryption(dict.expect("test: valid"), b"0123456789abcdef".to_vec())
        .expect("test: no PDF/A");
    let data = bytes(&document);
    assert!(secrets.iter().all(|secret| !contains(&data, secret)));
    let result = PdfValidator::new()
        .with_password("user")
        .validate_pdf(&data);
    assert!(!result.has_errors(), "{result:?}");
    document.file_id = None;
    assert!(document.to_bytes().is_err(), "the key depends on /ID");
}

/// Two documents with the same passwords, permissions and number of pages had the same
/// `/ID`, and with it the same RC4 key stream.
#[test]
fn documents_with_the_same_password_have_different_keys() {
    for algorithm in ALGORITHMS {
        let [a, b] = ["AAAAAAAA", "BBBBBBBB"].map(|text| {
            let mut document = ByHand::new();
            document.add_page(page(text));
            let security =
                PdfSecurity::with_algorithm("o", "u", PdfPermissions::default(), algorithm);
            document.encrypt(security).expect("test: no PDF/A");
            bytes(&document)
        });
        assert_ne!(file_id(&a), file_id(&b));
        let user = |data: &[u8]| trailer_dict(data, "Encrypt").get("U").cloned();
        assert_ne!(user(&a), user(&b), "{algorithm:?}");
    }
}

/// ISO 32000-1, table 15: the file identifier is recommended for every file.
#[test]
fn every_file_has_an_identifier_of_its_content() {
    let make = |text: &str| {
        let mut document = ByHand::new();
        document.info.creation_date = Some("D:20260101000000Z".to_string());
        document.add_page(page(text));
        bytes(&document)
    };
    assert_eq!(make("same"), make("same"), "output can be reproduced");
    assert_ne!(file_id(&make("one")), file_id(&make("two")));
}

/// ISO 32000-1, table 25 (AESV2 since PDF 1.6) and ISO 32000-2, table 20; Adobe
/// Supplement to ISO 32000, ExtensionLevel 8, for AESV3 with `/R 6` in PDF 1.7
#[test]
fn the_version_fits_the_encryption() {
    let header = |version: &str, algorithm: Option<EncryptionAlgorithm>| {
        let mut document = ByHand::new();
        document.version = version.to_string();
        document.add_page(page("a"));
        if let Some(algorithm) = algorithm {
            document
                .encrypt(PdfSecurity::with_algorithm(
                    "o",
                    "u",
                    PdfPermissions::default(),
                    algorithm,
                ))
                .expect("test: no PDF/A");
        }
        let data = bytes(&document);
        let version = String::from_utf8_lossy(&data[5..8]).into_owned();
        (version, contains(&data, b"/ExtensionLevel 8"))
    };
    for (version, algorithm, expected) in [
        ("1.4", None, ("1.4", false)),
        ("1.7", None, ("1.7", false)),
        ("1.4", Some(EncryptionAlgorithm::Rc4128), ("1.4", false)),
        ("1.4", Some(EncryptionAlgorithm::Aes128), ("1.6", false)),
        ("1.7", Some(EncryptionAlgorithm::Aes128), ("1.7", false)),
        ("1.4", Some(EncryptionAlgorithm::Aes256), ("1.7", true)),
        ("2.0", Some(EncryptionAlgorithm::Aes256), ("2.0", false)),
    ] {
        let expected = (expected.0.to_string(), expected.1);
        assert_eq!(header(version, algorithm), expected);
    }
    let mut document = ByHand::new();
    document.version = "9.9".to_string();
    assert!(document.to_bytes().is_err());
}

#[test]
fn streams_are_compressed_unless_that_is_switched_off() {
    let mut document = ByHand::new();
    document.add_page(page(&"Text that repeats. ".repeat(40)));
    let compressed = bytes(&document);
    assert!(contains(&compressed, b"/Filter /FlateDecode"));
    assert!(!contains(&compressed, b"Text that repeats."));
    // The packet stays readable for software that does not know PDF.
    assert!(contains(&compressed, b"<x:xmpmeta"));
    document.compress = false;
    let plain = bytes(&document);
    assert!(!contains(&plain, b"/FlateDecode"));
    assert!(contains(&plain, b"Text that repeats."));
    assert!(compressed.len() + 500 < plain.len());
}

/// ISO 32000-1, 7.9.2.2: PDFDocEncoding or UTF-16BE with a byte order mark
#[test]
fn text_strings_are_encoded() {
    let mut document = ByHand::new();
    document.info.title = Some("Résumé (draft) \\ 1".to_string());
    document.info.author = Some("山田 😀".to_string());
    document.info.keywords = Some("a, b".to_string());
    document.info.creation_date = Some("D:20260220120000+09'00'".to_string());
    document.info.modification_date = Some("D:20260221".to_string());
    document.add_page(page("a"));
    document.set_outline(PdfOutline {
        items: vec![PdfOutlineItem {
            title: "Übersicht (1) 日本".to_string(),
            page_index: Some(0),
            children: vec![],
            ..Default::default()
        }],
    });
    let data = bytes(&document);
    let info = trailer_dict(&data, "Info");
    for (key, expected) in [
        ("Title", "Résumé (draft) \\ 1"),
        ("Author", "山田 😀"),
        ("Keywords", "a, b"),
        ("Creator", super::info::PRODUCER),
        ("Producer", super::info::PRODUCER),
        ("CreationDate", "D:20260220120000+09'00'"),
        ("ModDate", "D:20260221"),
    ] {
        assert_eq!(info_text(&info, key), expected);
    }
    let title = info.get("Title").and_then(PdfValue::as_bytes);
    assert!(title.is_some_and(|t| t.starts_with(b"R\xE9sum")));
    let bookmark: String = std::iter::once(0xFEFF)
        .chain("Übersicht (1) 日本".encode_utf16())
        .map(|unit| format!("{unit:04X}"))
        .collect();
    assert!(contains(&data, format!("/Title <{bookmark}>").as_bytes()));

    let text = String::from_utf8_lossy(&data);
    assert!(text.contains("<xmp:CreateDate>2026-02-20T12:00:00+09:00</xmp:CreateDate>"));
    assert!(text.contains("<xmp:ModifyDate>2026-02-21</xmp:ModifyDate>"));
    assert!(text.contains("<pdf:Keywords>a, b</pdf:Keywords>"));
    assert!(text.contains("Résumé (draft) \\ 1</rdf:li>"));
}

#[test]
fn info_takes_what_it_lacks_from_the_packet() {
    let mut document = ByHand::new();
    document.info.title = Some("Info".to_string());
    document.set_xmp_metadata(
        "<x:xmpmeta><rdf:RDF><rdf:Description><dc:title>Packet &amp; co</dc:title>\
         <dc:creator>Ann</dc:creator><pdf:Keywords>k</pdf:Keywords>\
         <xmp:CreateDate>2020-01-02T03:04:05Z</xmp:CreateDate>\
         </rdf:Description></rdf:RDF></x:xmpmeta>"
            .to_string(),
    );
    let data = bytes(&document);
    let info = trailer_dict(&data, "Info");
    assert_eq!(info_text(&info, "Title"), "Info");
    assert_eq!(info_text(&info, "Author"), "Ann");
    assert_eq!(info_text(&info, "Keywords"), "k");
    assert_eq!(info_text(&info, "CreationDate"), "D:20200102030405Z");
    assert!(!contains(&data, b"Packet"), "one title in the whole file");
}

#[test]
fn malformed_information_is_an_error() {
    let mut document = ByHand::new();
    document.info.creation_date = Some("2026-01-01".to_string());
    let error = document.to_bytes().expect_err("test: not a PDF date");
    assert!(error.to_string().contains("2026-01-01"));
    let mut document = ByHand::new();
    document.set_xmp_metadata("<x:xmpmeta><a & b</x:xmpmeta>".to_string());
    let error = document.to_bytes().expect_err("test: not XML");
    assert!(error.to_string().contains("not well-formed"));
}

/// XSL-FO 1.1, 6.4.3: declarations may hold elements of other namespaces, so one that only
/// has the name of an XMP packet does not make the document wrong.
#[test]
fn metadata_that_is_not_xmp_is_left_out() {
    let mut document = ByHand::new();
    document.info.title = Some("Title".to_string());
    document.set_xmp_metadata("<x:xmpmeta xmlns:x=\"urn:other\">FOREIGN</x:xmpmeta>".to_string());
    let data = bytes(&document);
    assert!(!contains(&data, b"FOREIGN") && !contains(&data, b"urn:other"));
    assert!(contains(&data, b"\">Title</rdf:li>"));
}

#[test]
fn only_language_tags_become_the_language() {
    for (lang, written) in [("de-CH", true), ("en) /X (", false), ("", false)] {
        let mut document = ByHand::new();
        document.info.lang = Some(lang.to_string());
        assert_eq!(contains(&bytes(&document), b"/Lang"), written, "{lang}");
    }
}

/// ISO 32000-1, table 206: `/URI` is encoded in 7-bit ASCII
#[test]
fn addresses_are_ascii() {
    let mut document = ByHand::new();
    let mut first = page("a");
    let pt = Length::from_pt;
    let uri = "https://example.com/(é) x\\y";
    let destination = LinkDestination::External(uri.to_string(), WindowUse::AsUsual);
    first.add_link_annotation(pt(1.0), pt(1.0), pt(9.0), pt(9.0), destination);
    document.add_page(first);
    let data = bytes(&document);
    assert!(contains(
        &data,
        br"/URI (https://example.com/\(%C3%A9\)%20x\\y)"
    ));
    assert!(contains(&data, b"/F 4\n"), "links are printed");
}

#[test]
fn pages_have_only_the_resources_they_use() {
    let mut document = ByHand::new();
    document.opacities = vec![0.25, 0.5];
    let mut first = PdfPage::new(Length::from_pt(10.0), Length::from_pt(10.0));
    first.content = b"q /GS1 gs 0 0 5 5 re f Q".to_vec();
    document.add_page(first);
    document.add_page(page("text"));
    let data = bytes(&document);
    let text = String::from_utf8_lossy(&data);
    let resources: Vec<&str> = text.split("/Resources ").skip(1).collect();
    assert!(resources[0].starts_with("<<\n/ExtGState <<\n/GS1 "));
    let (own, _) = resources[0].split_once(">>\n>>").expect("test: end");
    assert!(!own.contains("/Font") && !own.contains("/GS0"), "{own}");
    assert!(resources[1].starts_with("<<\n/Font <<\n/F1 "));
}

/// ISO 19005-1, 6.3.4: "The font programs for all fonts used within a conforming file
/// shall be embedded within that file"; 6.4 forbids transparency; 6.2.3.3 requires that
/// device colours fit the output intent.
#[test]
fn pdfa_lists_everything_that_does_not_conform() {
    let mut document = ByHand::new();
    document
        .set_compliance(PdfCompliance::PdfA1b)
        .expect("test: supported");
    document.opacities.push(0.5);
    document.add_page(page("text"));
    let mut second = page("text");
    second
        .content
        .extend_from_slice(b"q /GS0 gs 0 0 0 1 k 0 0 5 5 re f Q");
    document.add_page(second);
    let obstacles = document.to_bytes().expect_err("test: does not conform");
    // This is known before the first page is written.
    document.set_xmp_metadata(
        "<x:xmpmeta><rdf:RDF><rdf:Description xmlns:a=\"urn:a\"><a:b>1</a:b>\
         </rdf:Description></rdf:RDF></x:xmpmeta>"
            .to_string(),
    );
    let packet = document.to_bytes().expect_err("test: does not conform");
    let error = format!("{obstacles}\n{packet}");
    assert!(obstacles.to_string().contains("the file is not complete"));
    assert!(packet.to_string().contains("nothing was written"));
    for expected in [
        "Helvetica is used on pages 1, 2 but not embedded",
        "transparency is used on page 2",
        "page 2 uses DeviceCMYK",
        "outside the predefined schemas, which would need an extension schema: a:b",
    ] {
        assert!(error.contains(expected), "{expected:?} is not in {error}");
    }
}

/// PDF Reference 1.4, table C.1, which ISO 19005-1, 6.1.12, makes binding: strings have
/// at most 65535 bytes, and real numbers are at most 32767.
#[test]
fn pdfa_has_limits() {
    let mut document = ByHand::new();
    document
        .set_compliance(PdfCompliance::PdfA1b)
        .expect("test: supported");
    let mut drawing = PdfPage::new(Length::from_pt(100.0), Length::from_pt(100.0));
    drawing.content = b"0 0 40000 1 re f".to_vec();
    let pt = Length::from_pt;
    let uri = format!("https://example.com/{}", "x".repeat(65_535));
    let destination = LinkDestination::External(uri, WindowUse::AsUsual);
    drawing.add_link_annotation(pt(1.0), pt(1.0), pt(9.0), pt(9.0), destination);
    document.add_page(drawing);
    let page = document.to_bytes().expect_err("test: beyond the limits");
    // Two bytes for each character
    document.info.title = Some("\u{65E5}".repeat(33_000));
    let title = document.to_bytes().expect_err("test: beyond the limits");
    let error = format!("{page}\n{title}");
    for expected in [
        "page 1 has the number 40000",
        "a link on page 1 is longer than 65535 bytes",
        "/Title of the document information is longer than 65535 bytes",
    ] {
        assert!(error.contains(expected), "{expected:?} is not in {error}");
    }
}

/// PDF Reference 1.4, table C.1: an array has at most 8191 elements, and a dictionary at most
/// 4095 entries. Nodes of the page tree get around the first one.
#[test]
fn pdfa_with_many_pages_and_images() {
    let mut document = ByHand::new();
    document
        .set_compliance(PdfCompliance::PdfA1b)
        .expect("test: supported");
    let empty = || PdfPage::new(Length::from_pt(10.0), Length::from_pt(10.0));
    (0..8193).for_each(|_| document.add_page(empty()));
    let data = bytes(&document);
    let validator = PdfValidator::new_strict().with_pdfa(PdfALevel::A1b);
    assert_eq!(validator.validate_pdf(&data), ValidationResult::Valid);
    let text = String::from_utf8_lossy(&data);
    let nodes: Vec<&str> = text.split("/Type /Pages\n").skip(1).collect();
    let count = |node: &str| {
        let (_, rest) = node.split_once("/Count ").expect("test: a node");
        let (count, _) = rest.split_once('\n').expect("test: a line");
        count.parse::<usize>().expect("test: a number")
    };
    let counts: Vec<usize> = nodes.iter().map(|node| count(node)).collect();
    assert_eq!(counts, [4000, 193, 8193]);
    // The other levels have no such limit.
    document
        .set_compliance(PdfCompliance::PdfA2b)
        .expect("test: supported");
    let data = bytes(&document);
    assert_eq!(
        String::from_utf8_lossy(&data)
            .matches("/Type /Pages\n")
            .count(),
        1
    );

    let mut crowded = empty();
    for image in 0..4096 {
        let paint = format!("/Im{image} Do\n");
        crowded.content.extend_from_slice(paint.as_bytes());
    }
    let mut document = ByHand::new();
    document
        .set_compliance(PdfCompliance::PdfA1b)
        .expect("test: supported");
    document.add_page(crowded);
    let error = document.to_bytes().expect_err("test: beyond the limit");
    let expected = "page 1 has 4096 images; the limit is 4095 (6.1.12)";
    assert!(error.to_string().contains(expected), "{error}");
}

#[test]
fn pdfa_without_obstacles_is_written() {
    let mut document = ByHand::new();
    document.info.title = Some("Drawing".to_string());
    document
        .set_compliance(PdfCompliance::PdfA1b)
        .expect("test: supported");
    // A graphics state that no page uses does not matter.
    document.opacities.push(0.5);
    let mut drawing = PdfPage::new(Length::from_pt(100.0), Length::from_pt(100.0));
    drawing.content = b"1 0 0 rg 10 10 50 50 re f".to_vec();
    document.add_page(drawing);
    let data = bytes(&document);
    let text = String::from_utf8_lossy(&data);
    assert!(text.starts_with("%PDF-1.4\n"));
    assert!(text.contains("/S /GTS_PDFA1"));
    assert!(text.contains("<pdfaid:part>1</pdfaid:part>"));
    assert!(text.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
    assert!(text.contains("/ID [<"), "ISO 19005-1, 6.1.3");
    let security = PdfSecurity::new_aes256("", "", PdfPermissions::default());
    assert!(document.encrypt(security).is_err());
    assert!(!text.contains("/Helvetica"), "a font that is not embedded");
}

#[test]
fn strict_validation_of_an_empty_document_warns() {
    let data = ByHand::new().to_bytes().expect("test: writable");
    assert_eq!(
        PdfValidator::new().validate_pdf(&data),
        ValidationResult::Warning(vec!["the document has no pages".to_string()])
    );
}

/// DejaVu Sans, `None` with a message where it is not installed
fn dejavu_sans() -> Option<Vec<u8>> {
    let candidates = ["truetype/dejavu", "TTF", "dejavu", "dejavu-sans-fonts"];
    let fonts = std::path::Path::new("/usr/share/fonts");
    let font = (candidates.iter())
        .find_map(|name| std::fs::read(fonts.join(name).join("DejaVuSans.ttf")).ok());
    if font.is_none() {
        eprintln!("skipped: DejaVu Sans is not installed");
    }
    font
}

/// ISO 19005-1, 6.3.4 to 6.3.6: text is possible in embedded subsets, which have a
/// `/CIDSet` and the widths of the font program.
#[test]
fn pdfa_with_an_embedded_font_is_written() {
    let Some(font) = dejavu_sans() else {
        return;
    };
    let mut document = ByHand::new();
    document.compress = false;
    document
        .set_compliance(PdfCompliance::PdfA1b)
        .expect("test: supported");
    let index = document.font_manager.embed_font(font).expect("test: font");
    let mut first = PdfPage::new(Length::from_pt(400.0), Length::from_pt(300.0));
    let pt = Length::from_pt;
    // Ü is made of two components, which the subset has as glyphs 4 and 5.
    let fonts = &mut document.font_manager;
    first.add_text_with_font("AbÜ", (pt(72.0), pt(200.0)), pt(12.0), index, fonts);
    document.add_page(first);
    let data = bytes(&document);
    let result = PdfValidator::new_strict().validate_pdf(&data);
    assert_eq!(result, ValidationResult::Valid);
    // Glyphs 0 to 5
    assert!(contains(&data, b"/Length 1\n>>\nstream\n\xFC\nendstream"));
    assert!(contains(&data, b"/CIDSet "));

    // A standard font on the same page is still an obstacle, and named once.
    let times = fop_types::font_metrics::StandardFont::TimesRoman;
    let index = document.font_manager.standard_font(times);
    let mut first = document.pages.remove(0);
    let fonts = &mut document.font_manager;
    first.add_text_with_font("x", (pt(9.0), pt(9.0)), pt(9.0), index, fonts);
    document.add_page(first);
    let error = document.to_bytes().expect_err("test: not embedded");
    let error = error.to_string();
    assert_eq!(error.matches("\n  - ").count(), 1, "{error}");
    assert!(error.contains("Times-Roman is used on page 1 but not embedded"));
}

/// Font file, ToUnicode map and content are compressed and encrypted like everything
/// else, and the text comes back through them.
#[test]
fn embedded_fonts() {
    const TEXT: &str = "Grüße αβγ";
    let Some(font) = dejavu_sans() else {
        return;
    };
    let mut document = ByHand::new();
    let index = document.font_manager.embed_font(font).expect("test: font");
    let mut first = PdfPage::new(Length::from_pt(400.0), Length::from_pt(300.0));
    let pt = Length::from_pt;
    let at = (pt(72.0), pt(200.0));
    first.add_text_with_font(TEXT, at, pt(12.0), index, &mut document.font_manager);
    document.add_page(first);

    let small = bytes(&document);
    document.compress = false;
    let large = bytes(&document);
    // Only the packet stays uncompressed.
    let streams = |data: &[u8], entry: &str| String::from_utf8_lossy(data).matches(entry).count();
    let all = streams(&small, "\nendstream");
    assert_eq!(streams(&small, "/Filter /FlateDecode"), all - 1);
    assert_eq!(streams(&large, "/Filter"), 0);
    assert!(contains(&large, b"beginbfchar") || contains(&large, b"beginbfrange"));
    assert!(!contains(&small, b"begincmap"));
    assert!(small.len() * 5 < large.len() * 4);
    for data in [&small, &large] {
        let reader = fop_pdf_renderer::PdfRenderer::from_bytes(data).expect("test: readable");
        assert_eq!(reader.extract_text(0).expect("test: text").trim(), TEXT);
    }

    for algorithm in ALGORITHMS {
        let security = PdfSecurity::with_algorithm("o", "u", PdfPermissions::default(), algorithm);
        document.encrypt(security).expect("test: no PDF/A");
        let data = bytes(&document);
        assert!(!contains(&data, b"begincmap"), "{algorithm:?}");
        // The validator decrypts the font file and reads it.
        let result = PdfValidator::new_strict()
            .with_password("u")
            .validate_pdf(&data);
        assert_eq!(result, ValidationResult::Valid, "{algorithm:?}");
    }
}
