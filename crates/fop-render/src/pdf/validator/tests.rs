use super::*;
use crate::pdf::document::{LinkDestination, PdfDocument, PdfOutline, PdfOutlineItem, PdfPage};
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
    let message = "there is a reference to object 77, which does not exist".to_string();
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
    let mut document = PdfDocument::new();
    document.info.title = Some("Títle 日本".to_string());
    let mut page = page_with_text("Text");
    let pt = Length::from_pt;
    page.add_link_annotation(
        pt(1.0),
        pt(1.0),
        pt(9.0),
        pt(9.0),
        LinkDestination::External("https://example.com/ü".to_string()),
    );
    document.add_page(page);
    document.add_page(page_with_text("More"));
    let item = |title: &str, page, children| PdfOutlineItem {
        title: title.to_string(),
        page_index: Some(page),
        external_destination: None,
        children,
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
    let mut document = PdfDocument::new();
    let mut page = page_with_text("Text");
    let destination = LinkDestination::Internal("nowhere".to_string());
    let pt = Length::from_pt;
    page.add_link_annotation(pt(1.0), pt(1.0), pt(9.0), pt(9.0), destination);
    document.add_page(page);
    let data = document.to_bytes().expect("test: writable");
    let result = PdfValidator::new().validate_pdf(&data);
    assert!(matches!(result, ValidationResult::Warning(_)));
    assert_issue(&result, "\"nowhere\", a destination that does not exist");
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
    let mut document = PdfDocument::new();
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
