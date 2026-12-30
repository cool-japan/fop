//! Integration tests for FOP CLI

#![allow(deprecated)]

use assert_cmd::Command;
use predicates::prelude::*;
use std::fs;
use tempfile::TempDir;

const SIMPLE_FO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
                          page-width="210mm"
                          page-height="297mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Test</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;

#[test]
fn test_help_command() {
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg("--help");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Apache FOP"))
        .stdout(predicate::str::contains("Usage:"));
}

#[test]
fn test_version_command() {
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg("--version");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Apache FOP"))
        .stdout(predicate::str::contains("Version:"));
}

#[test]
fn test_basic_conversion() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    let output_path = temp_dir.path().join("output.pdf");

    // Write test FO file
    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");

    // Run conversion
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg(&input_path).arg(&output_path);

    cmd.assert().success();

    // Check output file exists
    assert!(output_path.exists());

    // Check output file has content
    let metadata = fs::metadata(&output_path).expect("test: should succeed");
    assert!(metadata.len() > 0);
}

#[test]
fn test_validation_only() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");

    // Write test FO file
    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");

    // Run validation
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg(&input_path).arg("--validate-only");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("valid"));
}

#[test]
fn test_stats_option() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    let output_path = temp_dir.path().join("output.pdf");

    // Write test FO file
    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");

    // Run conversion with stats
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg(&input_path).arg(&output_path).arg("--stats");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains("Statistics"))
        .stdout(predicate::str::contains("Parsing"))
        .stdout(predicate::str::contains("Layout"))
        .stdout(predicate::str::contains("Rendering"));
}

#[test]
fn test_missing_input_file() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let output_path = temp_dir.path().join("output.pdf");

    // Try to convert non-existent file
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg("nonexistent.fo").arg(&output_path);

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("does not exist"));
}

#[test]
fn test_missing_output_file() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");

    // Write test FO file
    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");

    // Try to convert without output file (and not validation-only)
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg(&input_path);

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("required"));
}

#[test]
fn test_quiet_mode() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    let output_path = temp_dir.path().join("output.pdf");

    // Write test FO file
    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");

    // Run conversion in quiet mode
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg(&input_path).arg(&output_path).arg("--quiet");

    cmd.assert().success();

    // Output should be minimal in quiet mode
    let output = cmd.output().expect("test: should succeed");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(!stdout.contains("Apache FOP"));
}

#[test]
fn test_invalid_pdf_version() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    let output_path = temp_dir.path().join("output.pdf");

    // Write test FO file
    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");

    // Try invalid PDF version
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg(&input_path)
        .arg(&output_path)
        .arg("--pdf-version")
        .arg("99.9");

    cmd.assert()
        .failure()
        .stderr(predicate::str::contains("Invalid PDF version"));
}

/// The standard output is what was asked for and nothing else.
#[test]
fn test_status_lines_are_not_in_the_output() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");
    let run = |args: &[&str]| {
        let output = Command::cargo_bin("fop")
            .expect("test: should succeed")
            .current_dir(temp_dir.path())
            .arg("input.fo")
            .args(args)
            .output()
            .expect("test: should succeed");
        assert!(output.status.success());
        output.stdout
    };

    let pdf = run(&["-"]);
    assert!(pdf.starts_with(b"%PDF-") && pdf.trim_ascii_end().ends_with(b"%%EOF"));

    let json = run(&[
        "output.pdf",
        "--quiet",
        "--stats",
        "--output-format",
        "json",
    ]);
    let json: serde_json::Value = serde_json::from_slice(&json).expect("test: JSON");
    assert!(json.get("rendering").is_some());
}

#[test]
fn test_json_output_format() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    let output_path = temp_dir.path().join("output.pdf");

    // Write test FO file
    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");

    // Run conversion with JSON stats
    let mut cmd = Command::cargo_bin("fop").expect("test: should succeed");
    cmd.arg(&input_path)
        .arg(&output_path)
        .arg("--stats")
        .arg("--output-format")
        .arg("json");

    cmd.assert()
        .success()
        .stdout(predicate::str::contains(r#""parsing""#))
        .stdout(predicate::str::contains(r#""layout""#))
        .stdout(predicate::str::contains(r#""rendering""#));
}

#[test]
fn test_render_verify_flag_succeeds_for_valid_pdf() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    let output_path = temp_dir.path().join("test_render_verify.pdf");

    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");

    Command::cargo_bin("fop")
        .expect("test: should succeed")
        .arg(&input_path)
        .arg(&output_path)
        .arg("--render-verify")
        .assert()
        .success();

    // Clean up output file
    let _ = fs::remove_file(&output_path);
}

#[test]
fn test_render_verify_flag_no_op_for_non_pdf_output() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    let output_path = temp_dir.path().join("test_render_verify_noop.svg");

    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");

    // --render-verify with SVG output should be a silent no-op (success, no error)
    Command::cargo_bin("fop")
        .expect("test: should succeed")
        .arg(&input_path)
        .arg(&output_path)
        .arg("--render-verify")
        .assert()
        .success();

    // Clean up output file
    let _ = fs::remove_file(&output_path);
}

/// A document whose bookmark, link, metadata and text all hold the word "secret".
const PRIVATE_FO: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xml:lang="en">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:declarations><x:xmpmeta xmlns:x="adobe:ns:meta/">
    <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
      <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>secret title</dc:title></rdf:Description>
    </rdf:RDF>
  </x:xmpmeta></fo:declarations>
  <fo:bookmark-tree>
    <fo:bookmark internal-destination="end"><fo:bookmark-title>secret bookmark</fo:bookmark-title></fo:bookmark>
  </fo:bookmark-tree>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>secret text</fo:block>
      <fo:block><fo:basic-link external-destination="url('https://secret.example/')">link</fo:basic-link></fo:block>
      <fo:block id="end" break-before="page">end</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;

/// Runs `fop` on [`PRIVATE_FO`] and returns the PDF as text.
fn convert_private(args: &[&str]) -> String {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    let output_path = temp_dir.path().join("output.pdf");
    fs::write(&input_path, PRIVATE_FO).expect("test: should succeed");
    Command::cargo_bin("fop")
        .expect("test: should succeed")
        .arg(&input_path)
        .arg(&output_path)
        .args(args)
        .assert()
        .success();
    let pdf = fs::read(&output_path).expect("test: should succeed");
    String::from_utf8_lossy(&pdf).into_owned()
}

#[test]
fn test_pdf_has_bookmarks_language_and_metadata() {
    for args in [&[][..], &["--jobs", "2"][..]] {
        let pdf = convert_private(args);
        for part in [
            "/Title (secret bookmark)",
            "/Title (secret title)",
            "<dc:title>secret title</dc:title>",
            "/Lang (en)",
            "/URI (https://secret.example/)",
        ] {
            assert!(pdf.contains(part), "no {part} with {args:?} in {pdf}");
        }
    }
}

#[test]
fn test_encrypted_pdf_shows_nothing_of_the_document() {
    for (algorithm, version, filter) in [
        ("rc4", "%PDF-1.4", "/V 2\n/R 3\n/Length 128"),
        ("aes256", "%PDF-1.7", "/V 5\n/R 6\n/Length 256"),
    ] {
        let args = [
            "--owner-password",
            "owner",
            "--user-password",
            "user",
            "--noprint",
            "--render-verify",
            "--encryption",
            algorithm,
        ];
        let pdf = convert_private(&args);
        assert!(pdf.starts_with(version), "{algorithm}");
        assert!(pdf.contains(filter), "{algorithm}");
        assert!(pdf.contains("/Encrypt"), "{algorithm}");
        assert!(!pdf.contains("secret"), "{algorithm}: {pdf}");

        // The same command twice gives different files: the keys are random.
        assert_ne!(pdf, convert_private(&args), "{algorithm}");
    }
}

#[test]
fn test_encryption_algorithm_without_password_warns() {
    let temp_dir = TempDir::new().expect("test: should succeed");
    let input_path = temp_dir.path().join("input.fo");
    let output_path = temp_dir.path().join("output.pdf");
    fs::write(&input_path, SIMPLE_FO).expect("test: should succeed");
    Command::cargo_bin("fop")
        .expect("test: should succeed")
        .arg(&input_path)
        .arg(&output_path)
        .args(["--encryption", "aes256"])
        .assert()
        .success()
        .stderr(predicate::str::contains("the PDF is not encrypted"));
}
