use super::*;
use crate::error::ErrorKind;
use clap::Parser;

fn job(args: &[&str]) -> CliResult<Job> {
    let cli = Cli::try_parse_from(std::iter::once(&"fop").chain(args))
        .expect("test: the grammar must accept the arguments");
    Job::new(cli)
}

#[track_caller]
fn accepted(args: &[&str]) -> Job {
    job(args).unwrap_or_else(|e| panic!("{args:?}: {}", e.message()))
}

#[track_caller]
fn refused(args: &[&str], text: &str) {
    let error = job(args).expect_err("must be refused");
    assert_eq!(error.kind, ErrorKind::Usage);
    assert!(
        error.message().contains(text),
        "{args:?}: '{}' does not contain '{text}'",
        error.message()
    );
}

fn output(job: &Job) -> (OutputFormat, Option<&str>) {
    let output = job.output.as_ref().expect("test: there is an output");
    (
        output.format,
        output.target.file().and_then(|path| path.to_str()),
    )
}

#[test]
fn format_from_file_name() {
    for (name, format) in [
        ("out.pdf", OutputFormat::Pdf),
        ("out.svg", OutputFormat::Svg),
        ("out.SVG", OutputFormat::Svg),
        ("out.txt", OutputFormat::Text),
        ("out.ps", OutputFormat::PostScript),
        ("out.png", OutputFormat::Png),
        ("out.jpg", OutputFormat::Jpeg),
        ("out.Jpeg", OutputFormat::Jpeg),
        // Java writes PDF for every positional output, whatever its name
        ("out.xyz", OutputFormat::Pdf),
        ("out", OutputFormat::Pdf),
    ] {
        assert_eq!(output(&accepted(&["in.fo", name])), (format, Some(name)));
    }
    refused(&["in.fo", "out.pcl"], "'pcl' is not supported");
    refused(&["in.fo", "out.TIFF"], "'tiff' is not supported");
}

#[test]
fn format_from_option_overrides_the_file_name() {
    for (option, format) in [
        ("--pdf", OutputFormat::Pdf),
        ("--ps", OutputFormat::PostScript),
        ("--svg", OutputFormat::Svg),
        ("--png", OutputFormat::Png),
        ("--jpeg", OutputFormat::Jpeg),
        ("--txt", OutputFormat::Text),
    ] {
        let job = accepted(&["--fo", "in.fo", option, "out.bin"]);
        assert_eq!(output(&job), (format, Some("out.bin")));
        // The input may as well be positional
        let job = accepted(&["in.fo", option, "out.bin"]);
        assert_eq!(output(&job), (format, Some("out.bin")));
    }
}

#[test]
fn format_from_mime_type() {
    for (mime, format) in [
        ("application/pdf", OutputFormat::Pdf),
        ("application/postscript", OutputFormat::PostScript),
        ("image/svg+xml", OutputFormat::Svg),
        ("image/png", OutputFormat::Png),
        ("IMAGE/JPEG", OutputFormat::Jpeg),
        ("text/plain", OutputFormat::Text),
    ] {
        let job = accepted(&["--fo", "in.fo", "--out", mime, "out.bin"]);
        assert_eq!(output(&job), (format, Some("out.bin")));
    }
    refused(
        &["in.fo", "--at", "application/rtf", "x"],
        "'application/rtf' is not supported",
    );
}

#[test]
fn a_positional_file_after_a_named_input_is_the_output() {
    let job = accepted(&["--fo", "in.fo", "out.svg"]);
    assert_eq!(job.input, Input::Fo(Location::File("in.fo".into())));
    assert_eq!(output(&job), (OutputFormat::Svg, Some("out.svg")));
}

#[test]
fn standard_streams() {
    let job = accepted(&["-", "-"]);
    assert_eq!(job.input, Input::Fo(Location::Standard));
    assert!(job.writes_to_stdout());
    for option in ["--pdf", "--ps", "--svg", "--png", "--jpeg", "--txt"] {
        assert!(accepted(&["--fo", "in.fo", option, "-"]).writes_to_stdout());
    }
    assert!(accepted(&["in.fo", "--out", "image/png", "-"]).writes_to_stdout());
    assert!(!accepted(&["-", "out.pdf"]).writes_to_stdout());
}

#[test]
fn input_and_output_are_required_and_unique() {
    refused(&[], "No input file");
    refused(&["in.fo"], "Output file is required");
    refused(
        &["--fo", "in.fo", "--pdf", "a.pdf", "--svg", "b.svg"],
        "a.pdf (PDF), b.svg (SVG)",
    );
    refused(&["in.fo", "a.pdf", "--svg", "b.svg"], "Only one output");
    refused(&["in.fo", "a.pdf", "--validate-only"], "writes no output");
    assert!(accepted(&["in.fo", "--validate-only"]).output.is_none());
}

#[test]
fn the_input_is_never_overwritten() {
    let dir = tempfile::tempdir().expect("test: temp dir");
    let path = dir.path().join("a.fo");
    std::fs::write(&path, "x").expect("test: write");
    let name = path.to_str().expect("test: UTF-8 path");
    refused(&[name, name], "overwrite the input");
    refused(
        &["--xml", "data.xml", "--xsl", name, "--pdf", name],
        "overwrite the input",
    );
}

#[test]
fn xslt() {
    let job = accepted(&[
        "--xml", "d.xml", "--xsl", "s.xsl", "--param", "a", "1", "--param", "b", "-pdf", "--pdf",
        "o.pdf",
    ]);
    let pair = |name: &str, value: &str| (name.to_string(), value.to_string());
    assert_eq!(
        job.input,
        Input::Xslt {
            xml: Location::File("d.xml".into()),
            stylesheet: "s.xsl".into(),
            parameters: vec![pair("a", "1"), pair("b", "-pdf")],
        }
    );
    refused(&["--xml", "d.xml", "--pdf", "o.pdf"], "--xsl");
    refused(&["in.fo", "--xsl", "s.xsl", "--pdf", "o.pdf"], "--xml");
    refused(&["in.fo", "o.pdf", "--param", "a", "1"], "--param");
}

#[test]
fn options_that_do_nothing_are_refused() {
    for args in [
        &["--config", "fop.xconf"][..],
        &["--noconfig"],
        &["--relaxed"],
        &["--catalog"],
        &["--cache", "x"],
        &["--flush"],
        &["--conserve"],
        &["--max-memory", "100"],
        &["--fail-fast"],
        &["--images-dir", "x"],
        &["--font-dir", "x"],
        &["--accessibility"],
        &["--pdfua"],
        &["--pcl", "x"],
        &["--pdf-version", "2.0"],
    ] {
        let mut all = vec!["in.fo", "out.pdf"];
        all.extend(args);
        refused(&all, "not supported yet");
        refused(&all, args[0]);
    }
}

#[test]
fn pdf_options() {
    let job = accepted(&[
        "in.fo",
        "out.pdf",
        "--title",
        "T",
        "--author",
        "A",
        "--subject",
        "S",
        "--keywords",
        "K",
        "--pdf-version",
        "1.7",
        "-j0",
    ]);
    assert_eq!(job.pdf.version.as_deref(), Some("1.7"));
    assert_eq!(job.pdf.jobs, 0);
    let text = |s: &str| Some(s.to_string());
    assert_eq!(
        job.pdf.metadata,
        Metadata {
            title: text("T"),
            author: text("A"),
            subject: text("S"),
            keywords: text("K"),
        }
    );
    refused(
        &["in.fo", "out.pdf", "--pdf-version", "99.9"],
        "Invalid PDF version: 99.9",
    );
}

#[test]
fn pdfa_conflicts() {
    let with = |args: &[&'static str]| [&["in.fo", "out.pdf", "--pdfa"], args].concat();
    assert_eq!(
        accepted(&with(&["--title", "T"])).pdf.compliance,
        Some(PdfCompliance::PdfA1b)
    );
    refused(&with(&["--pdf-version", "1.7"]), "1.4");
    refused(&with(&["-o", "x"]), "incompatible with encryption");
    let job = accepted(&with(&["--title", "A & B", "--author", "x"]));
    assert_eq!(job.pdf.metadata.title.as_deref(), Some("A & B"));
}

#[test]
fn compression() {
    let compress = |args: &[&'static str]| {
        accepted(&[&["in.fo", "out.pdf"], args].concat())
            .pdf
            .compress
    };
    assert!(compress(&[]));
    assert!(compress(&["--compress"]));
    assert!(!compress(&["--no-compress"]));
    assert!(!compress(&["--compress", "--no-compress"]));
    assert!(compress(&["--no-compress", "--compress"]));
}

#[test]
fn encryption_conflicts() {
    refused(&["in.fo", "out.svg", "-o", "x"], "PDF output only");
    refused(
        &["in.fo", "out.pdf", "-o", "x", "--render-verify"],
        "--render-verify",
    );
    refused(
        &["in.fo", "out.pdf", "--encryption", "aes128"],
        "would protect nothing",
    );
    for args in [["-u", "x"], ["-o", "x"], ["--noprint", "--nocopy"]] {
        let job = accepted(&[&["in.fo", "out.pdf"][..], &args].concat());
        assert!(job.pdf.encryption.is_some());
    }
}

#[test]
fn defaults() {
    let job = accepted(&["in.fo", "out.jpg"]);
    assert_eq!(job.jpeg_quality, 85);
    assert_eq!(job.dpi, None);
    assert_eq!(job.pdf.version, None);
    assert!(job.pdf.encryption.is_none());
    assert_eq!(job.pdf.jobs, 1);
    assert!(!job.json);
    let job = accepted(&["in.fo", "out.jpg", "--jpeg-quality", "75", "--dpi", "150"]);
    assert_eq!((job.jpeg_quality, job.dpi), (75, Some(150)));
    refused(
        &["in.fo", "out.pdf", "--output-format", "yaml"],
        "Invalid output format: yaml",
    );
}
