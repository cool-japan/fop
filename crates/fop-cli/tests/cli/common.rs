//! A private working directory and a way to run the program in it.

use assert_cmd::cargo::cargo_bin_cmd;
use std::fs;
use std::path::PathBuf;
use tempfile::TempDir;

/// One page that reads "Hello from page one".
pub const ONE_PAGE: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A" page-width="300pt" page-height="400pt">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A">
    <fo:flow flow-name="xsl-region-body">
      <fo:block>Hello from page one</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#;

/// `ONE_PAGE` with a red area instead of text. Text would be in Times, which is not
/// embedded, and PDF/A does not allow that (ISO 19005-1, 6.3.4).
pub fn drawing() -> String {
    ONE_PAGE.replace(
        "<fo:block>Hello from page one</fo:block>",
        r#"<fo:block background-color="red" space-before="10pt" padding="20pt"/>"#,
    )
}

/// A stylesheet that makes `ONE_PAGE` with `text` in place of its text
pub fn stylesheet(text: &str) -> String {
    let page = ONE_PAGE.replace("Hello from page one", text);
    let root = page.split_once("?>").map_or("", |(_, root)| root);
    format!(
        "<xsl:stylesheet version='1.0' xmlns:xsl='http://www.w3.org/1999/XSL/Transform'>\
         <xsl:param name='a'/><xsl:param name='b'/>\
         <xsl:template match='/'>{root}</xsl:template></xsl:stylesheet>"
    )
}

/// `ONE_PAGE` with a second page that reads "Second page".
pub fn two_pages() -> String {
    ONE_PAGE.replace(
        "</fo:flow>",
        r#"<fo:block id="two" break-before="page">Second page</fo:block></fo:flow>"#,
    )
}

/// 2026-01-02 03:04:05 UTC
pub const SOURCE_DATE_EPOCH: &str = "1767323045";

pub struct Run {
    pub code: Option<i32>,
    pub stdout: Vec<u8>,
    pub stderr: String,
}

impl Run {
    #[track_caller]
    pub fn expect_code(self, code: i32) -> Self {
        assert_eq!(self.code, Some(code), "stderr: {}", self.stderr);
        self
    }

    #[track_caller]
    pub fn expect_stderr(self, text: &str) -> Self {
        assert!(
            self.stderr.contains(text),
            "'{text}' is not in stderr: {}",
            self.stderr
        );
        self
    }

    pub fn stdout_text(&self) -> &str {
        std::str::from_utf8(&self.stdout).expect("stdout must be UTF-8")
    }

    /// stdout must be exactly one JSON value.
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.stdout).expect("stdout must be JSON and nothing else")
    }
}

pub struct Dir(TempDir);

impl Dir {
    /// A directory with `input.fo` (one page), `two.fo` (two pages) and
    /// `bad.fo` (not well-formed).
    pub fn new() -> Self {
        let dir = Self(TempDir::new().expect("test: temp dir"));
        dir.write("input.fo", ONE_PAGE);
        dir.write("two.fo", two_pages());
        dir.write("bad.fo", "<fo:root xmlns:fo=");
        dir
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.0.path().join(name)
    }

    pub fn write(&self, name: &str, content: impl AsRef<[u8]>) {
        fs::write(self.path(name), content).expect("test: write file");
    }

    pub fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.path(name)).unwrap_or_else(|e| panic!("{name}: {e}"))
    }

    pub fn exists(&self, name: &str) -> bool {
        self.path(name).exists()
    }

    /// Names of all files, sorted, including hidden ones.
    pub fn files(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.0.path())
            .expect("test: read dir")
            .map(|e| {
                let name = e.expect("test: dir entry").file_name();
                name.to_string_lossy().into_owned()
            })
            .collect();
        names.sort();
        names
    }

    pub fn fop(&self, args: &[&str]) -> Run {
        self.fop_with_stdin(args, "")
    }

    pub fn fop_with_stdin(&self, args: &[&str], stdin: &str) -> Run {
        self.run(args, stdin, None)
    }

    pub fn fop_with_rust_log(&self, args: &[&str], rust_log: &str) -> Run {
        self.run(args, "", Some(rust_log))
    }

    fn run(&self, args: &[&str], stdin: &str, rust_log: Option<&str>) -> Run {
        let mut command = cargo_bin_cmd!("fop");
        command.env_remove("RUST_LOG");
        // The date and the file ID of a PDF would differ between two runs.
        command.env("SOURCE_DATE_EPOCH", SOURCE_DATE_EPOCH);
        if let Some(rust_log) = rust_log {
            command.env("RUST_LOG", rust_log);
        }
        let output = command
            .args(args)
            .current_dir(self.0.path())
            .write_stdin(stdin)
            .output()
            .expect("test: run fop");
        Run {
            code: output.status.code(),
            stdout: output.stdout,
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }
}

/// Text of every page of a PDF.
pub fn pdf_text(pdf: &[u8]) -> Vec<String> {
    let reader = fop_pdf_renderer::PdfRenderer::from_bytes(pdf).expect("the PDF must be readable");
    (0..reader.page_count())
        .map(|page| {
            reader
                .extract_text(page)
                .expect("the text must be readable")
                .trim()
                .to_string()
        })
        .collect()
}

pub fn contains(data: &[u8], text: &str) -> bool {
    data.windows(text.len()).any(|w| w == text.as_bytes())
}

/// The bytes at the start of a file of each format.
pub const FORMATS: [(&str, &[u8]); 6] = [
    ("pdf", b"%PDF-1.4\n"),
    ("ps", b"%!PS-Adobe"),
    ("svg", b"<?xml"),
    ("txt", b""),
    ("png", b"\x89PNG\r\n\x1a\n"),
    ("jpeg", b"\xff\xd8\xff"),
];
