use super::*;
use crate::pdf::document::by_hand::{ByHand, PdfPage};
use crate::pdf::document::{LinkDestination, PdfOutline, PdfOutlineItem, WindowUse};
use crate::pdf::security::{EncryptionAlgorithm, PdfPermissions, PdfSecurity};
use fop_types::Length;

/// Assemble a file from the bodies of its objects, with a correct table
fn assemble(objects: &[&str], trailer: &str) -> Vec<u8> {
    let mut data = b"%PDF-1.4\n".to_vec();
    let mut table = format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    for (index, body) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", data.len()));
        data.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
    }
    let start = data.len();
    data.extend_from_slice(table.as_bytes());
    data.extend_from_slice(
        format!(
            "trailer\n<< /Size {} {trailer} >>\nstartxref\n{start}\n%%EOF\n",
            objects.len() + 1
        )
        .as_bytes(),
    );
    data
}

const CATALOG: &str = "<< /Type /Catalog /Pages 2 0 R >>";
const PAGES: &str = "<< /Type /Pages /Kids [3 0 R] /Count 1 >>";
const PAGE: &str = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
                    /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>";
const FONT: &str = "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>";

fn stream(content: &str) -> String {
    format!(
        "<< /Length {} >>\nstream\n{content}\nendstream",
        content.len()
    )
}

fn with_content(content: &str) -> Vec<u8> {
    assemble(
        &[CATALOG, PAGES, PAGE, FONT, &stream(content)],
        "/Root 1 0 R",
    )
}

fn minimal() -> Vec<u8> {
    with_content("BT\n/F1 12 Tf\n100 700 Td\n(Hello World) Tj\nET")
}

fn validate(data: &[u8]) -> ValidationResult {
    PdfValidator::new_strict().validate_pdf(data)
}

#[track_caller]
fn assert_issue(result: &ValidationResult, expected: &str) {
    let issues = result.issues();
    assert!(
        issues.iter().any(|issue| issue.contains(expected)),
        "{expected:?} is not in {issues:#?}"
    );
}

#[test]
fn results() {
    let messages = vec!["a".to_string(), "b".to_string()];
    for (result, ok) in [
        (ValidationResult::Valid, true),
        (ValidationResult::Warning(messages.clone()), true),
        (ValidationResult::Error(messages.clone()), false),
    ] {
        assert_eq!((result.is_ok(), result.has_errors()), (ok, !ok));
        let expected = if result == ValidationResult::Valid {
            Vec::new()
        } else {
            messages.clone()
        };
        assert_eq!(result.issues(), expected);
    }
}

/// `/Info` (table 15), `/ID` of a file that is not encrypted (table 15) and `/Outlines`
/// (table 28) are optional, so a file without them is valid in strict mode, too.
#[test]
fn a_minimal_file_is_valid() {
    assert_eq!(validate(&minimal()), ValidationResult::Valid);
}

#[test]
fn versions_in_the_header() {
    for version in ["1.0", "1.4", "1.7", "2.0"] {
        let mut data = minimal();
        data[5..8].copy_from_slice(version.as_bytes());
        assert_eq!(validate(&data), ValidationResult::Valid, "{version}");
    }
    for version in ["1.8", "3.0", "1,4"] {
        let mut data = minimal();
        data[5..8].copy_from_slice(version.as_bytes());
        assert_issue(&validate(&data), "is not a version of PDF");
    }
    assert_issue(&validate(b"JUNK\n%%EOF\n"), "does not begin with %PDF-");
    assert_issue(&validate(b""), "does not begin with %PDF-");
}

#[test]
fn the_end_of_the_file() {
    let data = minimal();
    let mut padded = data.clone();
    padded.extend_from_slice(b"\r\n \n");
    assert_eq!(validate(&padded), ValidationResult::Valid);
    for length in [data.len() - 7, data.len() / 2, 9] {
        assert_issue(&validate(&data[..length]), "does not end with %%EOF");
    }
    assert_issue(&validate(b"%PDF-1.4\n%%EOF"), "startxref is missing");
}

/// This file was the example of a valid one in earlier tests of this module. The offsets
/// of objects 4 and 5 are wrong (ISO 32000-1, 7.5.4), and so is the `/Length` of the
/// stream (7.3.8.2).
#[test]
fn a_file_with_wrong_offsets_is_broken() {
    let data = b"%PDF-1.4\n\
        1 0 obj\n\
        << /Type /Catalog /Pages 2 0 R >>\n\
        endobj\n\
        2 0 obj\n\
        << /Type /Pages /Kids [3 0 R] /Count 1 >>\n\
        endobj\n\
        3 0 obj\n\
        << /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>\n\
        endobj\n\
        4 0 obj\n\
        << /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>\n\
        endobj\n\
        5 0 obj\n\
        << /Length 44 >>\n\
        stream\n\
        BT\n/F1 12 Tf\n100 700 Td\n(Hello World) Tj\nET\n\
        endstream\n\
        endobj\n\
        xref\n\
        0 6\n\
        0000000000 65535 f \n\
        0000000009 00000 n \n\
        0000000058 00000 n \n\
        0000000115 00000 n \n\
        0000000261 00000 n \n\
        0000000339 00000 n \n\
        trailer\n\
        << /Size 6 /Root 1 0 R >>\n\
        startxref\n\
        404\n\
        %%EOF\n";
    let result = PdfValidator::new().validate_pdf(data);
    for offset in ["object 4 at offset 261", "object 5 at offset 339"] {
        assert_issue(&result, offset);
    }
}

#[test]
fn objects_that_are_not_where_the_table_says() {
    let text = String::from_utf8(minimal()).expect("test: ASCII");
    let shifted = text.replacen("0000000009 00000 n", "0000000010 00000 n", 1);
    assert_issue(&validate(shifted.as_bytes()), "object 1 at offset 10");
    let offset_2 = text.find("2 0 obj").expect("test: object");
    let swapped = text.replacen("0000000009", &format!("{offset_2:010}"), 1);
    assert_issue(&validate(swapped.as_bytes()), "but object 2 0 is there");
    let short = text.replacen(" 00000 n \n", " 00000 n\n", 1);
    assert_issue(&validate(short.as_bytes()), "20 bytes long");
}

#[test]
fn streams_whose_length_is_wrong() {
    let text = String::from_utf8(minimal()).expect("test: ASCII");
    for (length, message) in [("9", "does not follow there"), ("99999", "beyond the end")] {
        let changed = text.replacen("/Length 43", &format!("/Length {length}"), 1);
        assert_ne!(changed, text);
        // The table moves with the length of the number.
        let start = changed.find("xref\n").expect("test: table");
        let end = changed.rfind("startxref\n").expect("test: startxref");
        let changed = format!("{}startxref\n{start}\n%%EOF\n", &changed[..end]);
        assert_issue(&validate(changed.as_bytes()), message);
    }
}

#[test]
fn trailers() {
    let objects = [CATALOG, PAGES, PAGE, FONT, "null"];
    assert_issue(&validate(&assemble(&objects, "")), "/Root of the trailer");
    assert_issue(
        &validate(&assemble(&objects, "/Root 4 0 R")),
        "not of the type /Catalog",
    );
    // ISO 32000-1, table 15: /Info "shall be an indirect reference".
    assert_issue(
        &validate(&assemble(&objects, "/Root 1 0 R /Info << /Title (T) >>")),
        "/Info of the trailer",
    );
    let small = assemble(&objects, "/Root 1 0 R");
    let small = String::from_utf8(small).expect("test: ASCII");
    let small = small.replacen("/Size 6", "/Size 4", 1);
    assert_issue(&validate(small.as_bytes()), "/Size is 4");
}

#[test]
fn page_trees() {
    let content = stream("");
    for (pages, page, message) in [
        (
            "<< /Type /Pages /Kids [3 0 R] /Count 2 >>",
            PAGE,
            "/Count of object 2",
        ),
        (
            "<< /Type /Pages /Kids [3 0 R 3 0 R] /Count 2 >>",
            PAGE,
            "occurs twice",
        ),
        (
            "<< /Type /Pages /Kids [2 0 R] /Count 1 >>",
            PAGE,
            "occurs twice",
        ),
        ("<< /Type /Pages /Count 1 >>", PAGE, "no /Kids"),
        (
            PAGES,
            "<< /Type /Page /Parent 1 0 R /MediaBox [0 0 1 1] /Resources << >> >>",
            "/Parent of object 3",
        ),
        (
            PAGES,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 0 9] /Resources << >> >>",
            "no /MediaBox with an area",
        ),
        (
            PAGES,
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] >>",
            "no /Resources",
        ),
        (PAGES, "<< /Parent 2 0 R >>", "neither the type"),
    ] {
        let data = assemble(&[CATALOG, pages, page, FONT, &content], "/Root 1 0 R");
        assert_issue(&validate(&data), message);
    }
    let inherited = assemble(
        &[
            CATALOG,
            "<< /Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 1 1] \
             /Resources << /Font << /F1 4 0 R >> >> >>",
            "<< /Type /Page /Parent 2 0 R /Contents [5 0 R 5 0 R] >>",
            FONT,
            &stream("BT /F1 1 Tf ET"),
        ],
        "/Root 1 0 R",
    );
    assert_eq!(validate(&inherited), ValidationResult::Valid);
}

#[test]
fn contents() {
    for (content, message) in [
        ("BT /F9 12 Tf (a) Tj ET", "/F9 of the category /Font"),
        ("/Im0 Do", "/Im0 of the category /XObject"),
        ("q q Q", "1 q without Q"),
        ("Q", "Q without q"),
        ("BT", "BT without ET"),
        ("(a) Tj", "text outside a text object"),
        ("1 2 3 foo", "the operator foo does not exist"),
        ("1 2 re", "re has 2 operands instead of 4"),
        ("NaN 0 m", "the operator NaN does not exist"),
        ("/a 0 m", "an operand of m is not a number"),
        ("BT (open Tj ET", "not closed"),
        ("1 2", "no operator"),
    ] {
        assert_issue(&validate(&with_content(content)), message);
    }
    let valid = "q 1 0 0 1 0 0 cm 0 0 10 10 re W n /DeviceRGB cs 1 0 0 scn Q \
                 /Span << /Lang (en) >> BDC EMC BX 1 foo EX";
    assert_eq!(validate(&with_content(valid)), ValidationResult::Valid);
}

#[test]
fn compressed_data_that_is_damaged() {
    let objects = [
        CATALOG,
        PAGES,
        PAGE,
        FONT,
        "<< /Length 6 /Filter /FlateDecode >>\nstream\nabcdef\nendstream",
    ];
    assert_issue(
        &validate(&assemble(&objects, "/Root 1 0 R")),
        "the stream of object 5: the compressed data is damaged",
    );
}

/// A reference to an object that does not exist means null (ISO 32000-1, 7.3.10); that
/// is allowed, so it is a warning and an error in strict mode only.
#[test]
fn warnings_are_errors_in_strict_mode() {
    let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm 77 0 R >>";
    let data = assemble(&[catalog, PAGES, PAGE, FONT, &stream("")], "/Root 1 0 R");
    let message = "there is a reference to object 77 0, which does not exist".to_string();
    assert_eq!(
        PdfValidator::new().validate_pdf(&data),
        ValidationResult::Warning(vec![message.clone()])
    );
    assert_eq!(validate(&data), ValidationResult::Error(vec![message]));
}

fn page_with_text(text: &str) -> PdfPage {
    let mut page = PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0));
    let pt = Length::from_pt;
    page.add_text(text, pt(72.0), pt(700.0), pt(12.0));
    page
}

#[test]
fn what_this_crate_writes_is_valid() {
    let mut document = ByHand::new();
    document.info.title = Some("Títle 日本".to_string());
    let mut page = page_with_text("Text");
    let pt = Length::from_pt;
    page.add_link_annotation(
        pt(1.0),
        pt(1.0),
        pt(9.0),
        pt(9.0),
        LinkDestination::External("https://example.com/ü".to_string(), WindowUse::AsUsual),
    );
    document.add_page(page);
    document.add_page(page_with_text("More"));
    let item = |title: &str, page, children| PdfOutlineItem {
        title: title.to_string(),
        page_index: Some(page),
        children,
        ..Default::default()
    };
    document.set_outline(PdfOutline {
        items: vec![
            item(
                "One",
                0,
                vec![item("One (a)", 1, vec![]), item("b", 1, vec![])],
            ),
            item("Two", 1, vec![item("c", 0, vec![])]),
        ],
    });
    for compress in [true, false] {
        document.compress = compress;
        let data = document.to_bytes().expect("test: writable");
        assert_eq!(validate(&data), ValidationResult::Valid);
    }
    for algorithm in [
        EncryptionAlgorithm::Rc4128,
        EncryptionAlgorithm::Aes128,
        EncryptionAlgorithm::Aes256,
    ] {
        let security =
            PdfSecurity::with_algorithm("owner", "user", PdfPermissions::default(), algorithm);
        document.encrypt(security).expect("test: no PDF/A");
        let data = document.to_bytes().expect("test: writable");
        // The structure can be checked without the password.
        assert_eq!(validate(&data), ValidationResult::Valid);
        for password in ["owner", "user"] {
            let validator = PdfValidator::new_strict().with_password(password);
            assert_eq!(validator.validate_pdf(&data), ValidationResult::Valid);
        }
        let validator = PdfValidator::new().with_password("wrong");
        assert_issue(&validator.validate_pdf(&data), "does not open the file");
    }
}

#[test]
fn links_to_nowhere() {
    let link = "<< /Type /Annot /Subtype /Link /Rect [1 1 9 9] /F 4 /Dest (nowhere) >>";
    let page = PAGE.replace("/Contents", "/Annots [6 0 R] /Contents");
    let objects = [CATALOG, PAGES, &page, FONT, &stream(""), link];
    let data = assemble(&objects, "/Root 1 0 R");
    let result = PdfValidator::new().validate_pdf(&data);
    assert!(matches!(result, ValidationResult::Warning(_)));
    assert_issue(&result, "\"nowhere\", a destination that does not exist");

    // Without a destination, a link is allowed but does nothing (table 173).
    let link = "<< /Type /Annot /Subtype /Link /Rect [1 1 9 9] /F 4 >>";
    let objects = [CATALOG, PAGES, &page, FONT, &stream(""), link];
    let data = assemble(&objects, "/Root 1 0 R");
    let result = PdfValidator::new().validate_pdf(&data);
    assert!(matches!(result, ValidationResult::Warning(_)));
    assert_issue(&result, "has no destination");
}

/// The writer leaves such links out. Those beside them stay in their order.
#[test]
fn links_to_nowhere_are_not_written() {
    let mut document = ByHand::new();
    let mut page = page_with_text("Text");
    let pt = Length::from_pt;
    let external = |uri: &str| LinkDestination::External(uri.to_string(), WindowUse::AsUsual);
    for destination in [
        external("https://a.example/"),
        LinkDestination::Internal("nowhere".to_string()),
        external("https://b.example/"),
    ] {
        page.add_link_annotation(pt(1.0), pt(1.0), pt(9.0), pt(9.0), destination);
    }
    document.add_page(page);
    let data = document.to_bytes().expect("test: writable");
    let result = PdfValidator::new_strict().validate_pdf(&data);
    assert_eq!(result, ValidationResult::Valid);
    let text = String::from_utf8_lossy(&data);
    assert_eq!(text.matches("/Subtype /Link").count(), 2);
    let array = text
        .split("/Annots ")
        .nth(1)
        .and_then(|t| t.split(" 0 R").next());
    let array = array.expect("test: a reference");
    let array = text.split(&format!("\n{array} 0 obj\n")).nth(1);
    let array = array.and_then(|t| t.split("\nendobj").next());
    let numbers = array.expect("test: an array").trim_matches(['[', ']']);
    let numbers = numbers
        .split(" 0 R")
        .map(str::trim)
        .filter(|n| !n.is_empty());
    let targets = numbers.map(|number| {
        let object = text.split(&format!("\n{number} 0 obj\n")).nth(1);
        object.and_then(|t| t.split("/URI (").nth(1)?.split(')').next())
    });
    let expected = ["https://a.example/", "https://b.example/"].map(Some);
    assert_eq!(targets.collect::<Vec<_>>(), expected);
}

/// Files with a cross-reference stream and an object stream (ISO 32000-1, 7.5.7 and
/// 7.5.8), as other software writes them
#[test]
fn cross_reference_and_object_streams() {
    let members = [(1, CATALOG), (2, PAGES), (3, PAGE), (4, FONT)];
    let mut header = String::new();
    let mut bodies = String::new();
    for (number, body) in members {
        header.push_str(&format!("{number} {} ", bodies.len()));
        bodies.push_str(body);
        bodies.push(' ');
    }
    let compress = |data: &[u8]| oxiarc_deflate::zlib_compress(data, 6).expect("test: compress");
    let packed = compress(format!("{header}{bodies}").as_bytes());

    let mut data = b"%PDF-1.5\n".to_vec();
    let content_offset = data.len();
    data.extend_from_slice(format!("5 0 obj\n{}\nendobj\n", stream("q Q")).as_bytes());
    let container_offset = data.len();
    data.extend_from_slice(
        format!(
            "6 0 obj\n<< /Type /ObjStm /N 4 /First {} /Filter /FlateDecode /Length {} >>\nstream\n",
            header.len(),
            packed.len()
        )
        .as_bytes(),
    );
    data.extend_from_slice(&packed);
    data.extend_from_slice(b"\nendstream\nendobj\n");
    let start = data.len();

    let mut rows: Vec<[u8; 4]> = vec![[0, 0, 0, 0]];
    rows.extend((0..4).map(|index| [2, 0, 6, index]));
    for offset in [content_offset, container_offset, start] {
        let [high, low] = (offset as u16).to_be_bytes();
        rows.push([1, high, low, 0]);
    }
    // The PNG predictor "up", as most software uses it here
    let mut above = [0u8; 4];
    let mut predicted = Vec::new();
    for row in &rows {
        predicted.push(2);
        predicted.extend((0..4).map(|i| row[i].wrapping_sub(above[i])));
        above = *row;
    }
    let table = compress(&predicted);
    data.extend_from_slice(
        format!(
            "7 0 obj\n<< /Type /XRef /Size 8 /W [1 2 1] /Root 1 0 R /Filter /FlateDecode \
             /DecodeParms << /Predictor 12 /Columns 4 >> /Length {} >>\nstream\n",
            table.len()
        )
        .as_bytes(),
    );
    data.extend_from_slice(&table);
    data.extend_from_slice(b"\nendstream\nendobj\n");
    data.extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
    assert_eq!(validate(&data), ValidationResult::Valid);

    let broken = data.len() - table.len() / 2 - 60;
    data[broken] ^= 0xFF;
    assert!(validate(&data).has_errors());
}

/// Damaged files must give a result, not a panic or an endless loop.
#[test]
fn damage_never_stops_the_validator() {
    let mut document = ByHand::new();
    document.info.creation_date = Some("D:20260101".to_string());
    document.add_page(page_with_text("Text"));
    for compress in [true, false] {
        document.compress = compress;
        let data = document.to_bytes().expect("test: writable");
        for position in 0..data.len() {
            for value in [b'0', b'9', b'<', b' ', 0xFF] {
                let mut damaged = data.clone();
                damaged[position] = value;
                let _ = PdfValidator::new().validate_pdf(&damaged);
            }
        }
        for length in 0..data.len() {
            assert!(
                PdfValidator::new()
                    .validate_pdf(&data[..length])
                    .has_errors()
                    || length + 1 == data.len()
            );
        }
    }
}

/// An object that is a reference to itself used to be followed until the stack was used up.
#[test]
fn references_in_a_circle() {
    let objects = [CATALOG, PAGES, PAGE, FONT, "5 0 R"];
    assert_issue(
        &validate(&assemble(&objects, "/Root 1 0 R")),
        "/Contents does not refer to a stream",
    );
    let objects = [CATALOG, PAGES, PAGE, FONT, "6 0 R", "5 0 R"];
    assert_issue(
        &validate(&assemble(&objects, "/Root 1 0 R")),
        "/Contents does not refer to a stream",
    );
}

/// Each node of this name tree has itself as a child twice, so a search without a memory
/// would take 2^100 steps.
#[test]
fn a_name_tree_in_a_circle() {
    let catalog = "<< /Type /Catalog /Pages 2 0 R /Names << /Dests 6 0 R >> >>";
    let page = "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 1 1] /Resources << >> \
                /Annots [<< /Subtype /Link /Rect [0 0 1 1] /Dest (nowhere) >>] >>";
    let tree = "<< /Kids [6 0 R 6 0 R] >>";
    let data = assemble(&[catalog, PAGES, page, FONT, "null", tree], "/Root 1 0 R");
    assert_issue(&validate(&data), "\"nowhere\", a destination");
}

/// The size of a row and of the samples is a product of numbers from the file, which
/// neither has to fit an integer nor the memory.
#[test]
fn numbers_whose_product_is_too_large() {
    let empty = oxiarc_deflate::zlib_compress(b"", 6).expect("test: compress");
    let one = oxiarc_deflate::zlib_compress(b"abc", 6).expect("test: compress");
    let (too_long, cut) = ("a row of the predictor is too long", "the last row");
    for (packed, messages) in [
        (&empty, [Some(too_long), None]),
        (&one, [Some(too_long), Some(cut)]),
    ] {
        for (colors, message) in ["16777216", "4096"].into_iter().zip(messages) {
            let head = format!(
                "<< /Length {} /Filter /FlateDecode /DecodeParms << /Predictor 12 \
                 /Colors {colors} /BitsPerComponent 16777216 /Columns 16777216 >> >>\nstream\n",
                packed.len()
            );
            let mut data = b"%PDF-1.4\n".to_vec();
            let mut table = "xref\n0 6\n0000000000 65535 f \n".to_string();
            for (index, body) in [CATALOG, PAGES, PAGE, FONT].iter().enumerate() {
                table.push_str(&format!("{:010} 00000 n \n", data.len()));
                data.extend_from_slice(format!("{} 0 obj\n{body}\nendobj\n", index + 1).as_bytes());
            }
            table.push_str(&format!("{:010} 00000 n \n", data.len()));
            data.extend_from_slice(format!("5 0 obj\n{head}").as_bytes());
            data.extend_from_slice(packed);
            data.extend_from_slice(b"\nendstream\nendobj\n");
            let start = data.len();
            data.extend_from_slice(table.as_bytes());
            data.extend_from_slice(
                format!("trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n")
                    .as_bytes(),
            );
            match message {
                Some(message) => assert_issue(&validate(&data), message),
                // No row at all is complete.
                None => assert_eq!(validate(&data), ValidationResult::Valid),
            }
        }
    }
    let image = "<< /Subtype /Image /Width 4294967296 /Height 4294967296 /ColorSpace /DeviceRGB \
                 /BitsPerComponent 9223372036854775807 /Length 1 >>\nstream\nx\nendstream";
    let data = assemble(
        &[CATALOG, PAGES, PAGE, FONT, &stream(""), image],
        "/Root 1 0 R",
    );
    assert_issue(
        &validate(&data),
        "image 6 has /BitsPerComponent 9223372036854775807",
    );
}

/// `/Length` may be a reference to an object in an object stream (ISO 32000-1, 7.5.7
/// excludes only the lengths of object streams themselves). Ghostscript writes such files,
/// encrypted ones too, where the length is not known before the password.
#[test]
fn a_length_in_an_object_stream() {
    let security = PdfSecurity::new("owner", "user", PdfPermissions::default());
    let encryption = security.compute_encryption_dict(b"id");
    let encryption = encryption.expect("test: valid");
    for encrypted in [false, true] {
        let seal = |data: &[u8], number| match encrypted {
            true => encryption.encrypt_data(data, number, 0).expect("test"),
            false => data.to_vec(),
        };
        let mut header = String::new();
        let mut bodies = String::new();
        for (number, body) in [(1, CATALOG), (2, PAGES), (3, PAGE), (4, FONT), (8, "3")] {
            header.push_str(&format!("{number} {} ", bodies.len()));
            bodies.push_str(body);
            bodies.push(' ');
        }
        let mut data = b"%PDF-1.5\n".to_vec();
        let mut offsets = vec![data.len()];
        data.extend_from_slice(b"5 0 obj\n<< /Length 8 0 R >>\nstream\n");
        data.extend_from_slice(&seal(b"q Q", 5));
        data.extend_from_slice(b"\nendstream\nendobj\n");
        offsets.push(data.len());
        let packed = seal(format!("{header}{bodies}").as_bytes(), 6);
        data.extend_from_slice(
            format!(
                "6 0 obj\n<< /Type /ObjStm /N 5 /First {} /Length {} >>\nstream\n",
                header.len(),
                packed.len()
            )
            .as_bytes(),
        );
        data.extend_from_slice(&packed);
        data.extend_from_slice(b"\nendstream\nendobj\n");
        offsets.push(data.len());
        let hex = |bytes: &[u8]| -> String { bytes.iter().map(|b| format!("{b:02x}")).collect() };
        data.extend_from_slice(
            format!(
                "7 0 obj\n<< /Filter /Standard /V 2 /R 3 /Length 128 /P {} /O <{}> /U <{}> >>\nendobj\n",
                encryption.p_value,
                hex(&encryption.o_value),
                hex(&encryption.u_value)
            )
            .as_bytes(),
        );
        let start = data.len();
        offsets.push(start);
        // Entries of objects 0 to 9; 7 is the encryption dictionary and 9 this stream.
        let mut table = vec![[0u8; 4]];
        table.extend((0..4).map(|index| [2, 0, 6, index]));
        let row = |offset: usize| {
            let [high, low] = (offset as u16).to_be_bytes();
            [1, high, low, 0]
        };
        table.extend(offsets[..3].iter().map(|offset| row(*offset)));
        table.push([2, 0, 6, 4]);
        table.push(row(start));
        let encrypt = if encrypted {
            format!("/Encrypt 7 0 R /ID [<{0}> <{0}>]", hex(b"id"))
        } else {
            String::new()
        };
        data.extend_from_slice(
            format!(
                "9 0 obj\n<< /Type /XRef /Size 10 /W [1 2 1] /Root 1 0 R {encrypt} /Length 40 >>\nstream\n"
            )
            .as_bytes(),
        );
        data.extend_from_slice(&table.concat());
        data.extend_from_slice(b"\nendstream\nendobj\n");
        data.extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());

        let open = |password: &str| {
            let validator = PdfValidator::new_strict().with_password(password);
            validator.validate_pdf(&data)
        };
        assert_eq!(open("user"), ValidationResult::Valid, "{encrypted}");
        if encrypted {
            assert_issue(&open("wrong"), "the password does not open the file");
            assert_issue(&validate(&data), "the contents are not checked");
        }
    }
}

/// The generation number is part of a reference (ISO 32000-1, 7.3.10).
#[test]
fn a_reference_with_another_generation() {
    let catalog = "<< /Type /Catalog /Pages 2 0 R /AcroForm 4 1 R >>";
    let data = assemble(&[catalog, PAGES, PAGE, FONT, &stream("")], "/Root 1 0 R");
    assert_issue(&validate(&data), "object 4 1, which does not exist");
}

/// ISO 32000-1, 7.6, allows more methods of encryption than this crate has. Files with
/// them are not wrong, but their contents cannot be checked.
#[test]
fn encryption_that_is_not_known() {
    let encrypt = "<< /Filter /Standard /V 1 /R 2 /P -4 /O <00> /U <00> >>";
    let objects = [CATALOG, PAGES, PAGE, FONT, &stream("garbage"), encrypt];
    let data = assemble(&objects, "/Root 1 0 R /Encrypt 6 0 R /ID [<00> <00>]");
    let result = PdfValidator::new().validate_pdf(&data);
    assert!(matches!(result, ValidationResult::Warning(_)), "{result:?}");
    assert_issue(&result, "/V 1 /R 2");
}

/// Table 28: a later version in the catalog takes the place of the one in the header.
#[test]
fn the_version_in_the_catalog() {
    let mut document = ByHand::new();
    document.version = "1.6".to_string();
    document.add_page(page_with_text("Text"));
    let security = PdfSecurity::new_aes128("o", "u", PdfPermissions::default());
    document.encrypt(security).expect("test: no PDF/A");
    let mut data = document.to_bytes().expect("test: writable");
    data[5..8].copy_from_slice(b"1.4");
    assert_issue(&validate(&data), "its encryption needs PDF 1.6");
    // Another catalog of the same length, so that the offsets stay right
    let find = |text: &[u8], start: usize| {
        let mut windows = data[start..].windows(text.len());
        start + windows.position(|w| w == text).expect("test: catalog")
    };
    let start = find(b"/Type /Catalog", 0);
    let end = find(b">>", start);
    let catalog = b"/Type/Catalog/Version/1.6/Pages 2 0 R";
    data[start..end].fill(b' ');
    data[start..start + catalog.len()].copy_from_slice(catalog);
    assert_eq!(validate(&data), ValidationResult::Valid);
}
