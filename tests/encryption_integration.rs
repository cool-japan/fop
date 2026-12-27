//! Encrypted output, from XSL-FO on, as other software sees it.
//!
//! The checks with poppler (`pdftotext`, `pdfinfo`) are left out where it is not
//! installed.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
use fop_render::pdf::security::EncryptionAlgorithm;
use fop_render::{PdfDocument, PdfPermissions, PdfRenderer, PdfSecurity};
use fop_render::{PdfValidator, ValidationResult};

/// Bookmarks, links, XMP metadata, a language and text on two pages
const DOCUMENT: &str = r##"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xml:lang="en">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A" page-width="300pt" page-height="400pt">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:declarations><x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF
    xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about=""
    xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Hidden Title</dc:title>
    </rdf:Description></rdf:RDF></x:xmpmeta></fo:declarations>
  <fo:bookmark-tree><fo:bookmark internal-destination="two">
    <fo:bookmark-title>Hidden Bookmark</fo:bookmark-title></fo:bookmark></fo:bookmark-tree>
  <fo:page-sequence master-reference="A">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Hidden Text</fo:block>
      <fo:block><fo:basic-link external-destination="https://example.com/HiddenLink"
        >link</fo:basic-link></fo:block>
      <fo:block id="two" break-before="page">Hidden Second Page</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"##;

const ALGORITHMS: [EncryptionAlgorithm; 3] = [
    EncryptionAlgorithm::Rc4128,
    EncryptionAlgorithm::Aes128,
    EncryptionAlgorithm::Aes256,
];

fn document() -> PdfDocument {
    let arena = FoTreeBuilder::new()
        .parse(DOCUMENT.as_bytes())
        .expect("test: parse");
    let area_tree = LayoutEngine::new().layout(&arena).expect("test: layout");
    let mut document = PdfRenderer::new()
        .render_with_fo(&area_tree, &arena)
        .expect("test: render");
    document.info.author = Some("Hidden Author 山田".to_string());
    // Compression would hide a stream that was not encrypted.
    document.compress = false;
    document
}

fn encrypted(
    owner: &str,
    user: &str,
    permissions: PdfPermissions,
    algorithm: EncryptionAlgorithm,
) -> Vec<u8> {
    let mut document = document();
    document
        .encrypt(PdfSecurity::with_algorithm(
            owner,
            user,
            permissions,
            algorithm,
        ))
        .expect("test: encryption is possible");
    document.to_bytes().expect("test: write")
}

fn contains(data: &[u8], text: &str) -> bool {
    data.windows(text.len()).any(|w| w == text.as_bytes())
}

struct File(PathBuf);

impl File {
    fn new(name: &str, data: &[u8]) -> Self {
        let name = format!("fop-encryption-{}-{name}.pdf", std::process::id());
        let path = std::env::temp_dir().join(name);
        std::fs::write(&path, data).expect("test: write file");
        Self(path)
    }
}

impl Drop for File {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Output of a program of poppler, `Err` with its messages when it fails and `None` when
/// it is not installed
fn poppler(program: &str, options: &[&str], file: &Path) -> Option<Result<String, String>> {
    let mut command = Command::new(program);
    command.args(options).arg(file);
    if program == "pdftotext" {
        command.arg("-");
    }
    let output = match command.output() {
        Ok(output) => output,
        Err(error) if error.kind() == ErrorKind::NotFound => {
            eprintln!("skipped: {program} is not installed");
            return None;
        }
        Err(error) => panic!("{program}: {error}"),
    };
    let messages = String::from_utf8_lossy(&output.stderr).into_owned();
    Some(if output.status.success() {
        assert_eq!(messages, "", "{program} complains about the file");
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    } else {
        Err(messages)
    })
}

#[test]
fn no_plaintext_is_left() {
    let plain = document().to_bytes().expect("test: write");
    let known = [
        "Hidden Title",
        "Hidden Bookmark",
        "Hidden",
        "HiddenLink",
        "xmpmeta",
    ];
    for text in known {
        assert!(contains(&plain, text), "{text}");
    }
    assert!(!contains(&plain, "/Encrypt"));
    for algorithm in ALGORITHMS {
        let data = encrypted("own", "usr", PdfPermissions::default(), algorithm);
        assert!(contains(&data, "/Encrypt"));
        for text in known {
            assert!(!contains(&data, text), "{algorithm:?}: {text}");
        }
        for password in ["own", "usr"] {
            let validator = PdfValidator::new_strict().with_password(password);
            assert_eq!(validator.validate_pdf(&data), ValidationResult::Valid);
        }
    }
}

#[test]
fn the_right_password_opens_the_file_and_no_other() {
    for algorithm in ALGORITHMS {
        let data = encrypted("own", "usr", PdfPermissions::default(), algorithm);
        let file = File::new(&format!("passwords-{algorithm:?}"), &data);
        for options in [["-upw", "usr"], ["-opw", "own"]] {
            let Some(text) = poppler("pdftotext", &options, &file.0) else {
                return;
            };
            let text = text.unwrap_or_else(|e| panic!("{algorithm:?} {options:?}: {e}"));
            assert!(text.contains("Hidden Text"), "{algorithm:?}: {text}");
            assert!(text.contains("Hidden Second Page"), "{algorithm:?}: {text}");
        }
        for options in [&[][..], &["-upw", "wrong"], &["-opw", "usr"], &["-upw", ""]] {
            if let Some(result) = poppler("pdftotext", options, &file.0) {
                let error = result.expect_err("the password must be required");
                assert!(
                    error.contains("Incorrect password"),
                    "{algorithm:?} {options:?}: {error}"
                );
            }
        }
        if let Some(info) = poppler("pdfinfo", &["-upw", "usr"], &file.0) {
            let info = info.expect("the password is right");
            for line in ["Hidden Title", "Hidden Author 山田"] {
                assert!(info.contains(line), "{algorithm:?}: {info}");
            }
        }
    }
}

/// Without an owner password, poppler and others accepted an empty one, so the user
/// password was not required.
#[test]
fn a_user_password_alone_is_required() {
    let restricted = PdfPermissions {
        allow_print: false,
        ..PdfPermissions::default()
    };
    for algorithm in ALGORITHMS {
        for permissions in [PdfPermissions::default(), restricted] {
            let data = encrypted("", "usr", permissions, algorithm);
            let file = File::new(
                &format!("user-{algorithm:?}-{}", permissions.allow_print),
                &data,
            );
            for options in [&[][..], &["-opw", ""], &["-upw", ""], &["-opw", "own"]] {
                match poppler("pdftotext", options, &file.0) {
                    Some(result) => assert!(result.is_err(), "{algorithm:?} {options:?}"),
                    None => return,
                }
            }
            if let Some(text) = poppler("pdftotext", &["-upw", "usr"], &file.0) {
                assert!(text.expect("the password is right").contains("Hidden Text"));
            }
        }
    }
}

#[test]
fn restrictions_hold_for_those_without_the_owner_password() {
    let permissions = PdfPermissions {
        allow_print: false,
        allow_copy: false,
        allow_annotations: false,
        ..PdfPermissions::default()
    };
    for algorithm in ALGORITHMS {
        for owner in ["own", ""] {
            let data = encrypted(owner, "", permissions, algorithm);
            let file = File::new(&format!("restricted-{algorithm:?}-{owner}"), &data);
            let Some(info) = poppler("pdfinfo", &[], &file.0) else {
                return;
            };
            let info = info.expect("no password is needed");
            let cipher = match algorithm {
                EncryptionAlgorithm::Rc4128 => "RC4",
                EncryptionAlgorithm::Aes128 => "AES",
                EncryptionAlgorithm::Aes256 => "AES-256",
            };
            let expected =
                format!("yes (print:no copy:no change:yes addNotes:no algorithm:{cipher})");
            assert!(info.contains(&expected), "{owner:?}: {info}");
        }
    }
}

#[test]
fn passwords_outside_ascii() {
    for (password, algorithm) in [
        ("schlüssel", EncryptionAlgorithm::Rc4128),
        ("schlüssel", EncryptionAlgorithm::Aes128),
        ("schlüssel", EncryptionAlgorithm::Aes256),
        ("パスワード", EncryptionAlgorithm::Aes256),
    ] {
        let data = encrypted("own", password, PdfPermissions::default(), algorithm);
        let validator = PdfValidator::new_strict().with_password(password);
        assert_eq!(validator.validate_pdf(&data), ValidationResult::Valid);
        // pdftotext hands over the bytes of its argument, which suits only UTF-8.
        if algorithm == EncryptionAlgorithm::Aes256 {
            let file = File::new(&format!("unicode-{}", password.len()), &data);
            if let Some(text) = poppler("pdftotext", &["-upw", password], &file.0) {
                assert!(text.expect("the password is right").contains("Hidden Text"));
            }
        }
    }
}
