use super::*;
use crate::error::ErrorKind;
use clap::Parser;
use fop::{Event, EventId, PdfALevel};
use fop_context::CollectSink;
use fop_core::Length;
use fop_render::PdfCompliance;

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

fn output(job: &Job) -> (Format, Option<&str>) {
    let output = job.output.as_ref().expect("test: there is an output");
    (
        output.format,
        output.target.file().and_then(|path| path.to_str()),
    )
}

fn job_of(args: &[&str]) -> Option<String> {
    job(args).err().map(|error| error.message())
}

#[test]
fn format_from_file_name() {
    for (name, format) in [
        ("out.pdf", Format::Pdf),
        ("out.svg", Format::Svg),
        ("out.SVG", Format::Svg),
        ("out.txt", Format::Text),
        ("out.ps", Format::PostScript),
        ("out.png", Format::Png),
        ("out.jpg", Format::Jpeg),
        ("out.Jpeg", Format::Jpeg),
        // Java writes PDF for every positional output, whatever its name
        ("out.xyz", Format::Pdf),
        ("out", Format::Pdf),
    ] {
        assert_eq!(output(&accepted(&["in.fo", name])), (format, Some(name)));
    }
    refused(&["in.fo", "out.pcl"], "'pcl' is not supported");
    refused(&["in.fo", "out.TIFF"], "'tiff' is not supported");
}

#[test]
fn format_from_option_overrides_the_file_name() {
    for (option, format) in [
        ("--pdf", Format::Pdf),
        ("--ps", Format::PostScript),
        ("--svg", Format::Svg),
        ("--png", Format::Png),
        ("--jpeg", Format::Jpeg),
        ("--txt", Format::Text),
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
        ("application/pdf", Format::Pdf),
        ("application/postscript", Format::PostScript),
        ("image/svg+xml", Format::Svg),
        ("image/png", Format::Png),
        ("IMAGE/JPEG", Format::Jpeg),
        ("text/plain", Format::Text),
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
    assert_eq!(output(&job), (Format::Svg, Some("out.svg")));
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
        if cfg!(feature = "xslt") {
            "overwrite the input"
        } else {
            "without XSLT"
        },
    );
}

#[cfg(feature = "xslt")]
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
            catalogs: Vec::new(),
        }
    );
    refused(&["--xml", "d.xml", "--pdf", "o.pdf"], "--xsl");
    refused(&["in.fo", "--xsl", "s.xsl", "--pdf", "o.pdf"], "--xml");
    refused(&["in.fo", "o.pdf", "--param", "a", "1"], "--param");
    refused(&["in.fo", "o.pdf", "--catalog=c.xml"], "--catalog");
}

#[cfg(not(feature = "xslt"))]
#[test]
fn without_xslt_its_options_are_refused() {
    refused(
        &["--xml", "d.xml", "--xsl", "s.xsl", "o.pdf"],
        "built without XSLT",
    );
}

#[test]
fn catalogs_come_from_options_and_the_environment() {
    let files = |options: &[&str], variable: Option<&str>| {
        catalog_files(
            options.iter().map(OsString::from).collect(),
            variable.map(OsString::from),
        )
        .map_err(|error| error.message())
    };
    let paths = |names: &[&str]| Ok(names.iter().map(PathBuf::from).collect::<Vec<_>>());
    assert_eq!(files(&[], Some("x")), paths(&[]));
    assert_eq!(files(&["a", "b c"], None), paths(&["a", "b c"]));
    #[cfg(unix)]
    assert_eq!(
        files(&["a", ""], Some(" b  file:///etc/c%20d ")),
        paths(&["a", "b", "/etc/c d"])
    );
    assert_eq!(files(&[""], Some("C:a.xml")), paths(&["C:a.xml"]));
    #[cfg(windows)]
    assert_eq!(
        files(&[""], Some(r"C:\a.xml file:///C:/c%20d")),
        paths(&[r"C:\a.xml", r"C:\c d"])
    );
    assert!(files(&[""], None).is_err());
    assert!(files(&[""], Some(" ")).is_err());
    assert!(files(&[""], Some("http://example.org/c")).is_err());
}

#[test]
fn two_names_can_mean_one_output() {
    let directory = tempfile::tempdir().expect("test: directory");
    let path = |name: &str| directory.path().join(name);
    fs::create_dir(path("sub")).expect("test: directory");
    assert!(same_target(&path("a.fo"), &path("a.fo")));
    assert!(same_target(&path("a.fo"), &path("sub/../a.fo")));
    assert!(same_target(
        Path::new("no-such.fo"),
        Path::new("./no-such.fo")
    ));
    assert!(!same_target(&path("a.fo"), &path("b.fo")));
    assert!(!same_target(&path("a.fo"), &path("sub/a.fo")));
    assert!(!same_target(&path("a.fo"), &path("none/a.fo")));
    assert_eq!(same_target(&path("a.fo"), &path("A.FO")), cfg!(windows));
}

#[cfg(feature = "xslt")]
#[test]
fn the_result_of_a_stylesheet_can_be_saved() {
    let xslt = ["--xml", "d.xml", "--xsl", "s.xsl"];
    let with = |args: &[&'static str]| [&xslt, args].concat();
    let job = accepted(&with(&["--foout", "o.fo"]));
    assert_eq!(job.fo_output, Some(Location::File("o.fo".into())));
    assert!(job.output.is_none() && !job.writes_to_stdout());
    let job = accepted(&with(&["--foout", "-", "o.pdf"]));
    assert_eq!(output(&job), (Format::Pdf, Some("o.pdf")));
    assert!(job.writes_to_stdout());
    refused(&["in.fo", "o.pdf", "--foout", "o.fo"], "--xml and --xsl");
    refused(
        &with(&["--foout", "o.fo", "--validate-only"]),
        "writes no output",
    );
    refused(
        &with(&["--foout", "o.fo", "--pdf", "o.fo"]),
        "the same target",
    );
    refused(&with(&["--foout", "-", "--pdf", "-"]), "the same target");
}

/// What an option says counts, and the file for the rest.
#[test]
fn options_win_over_the_configuration_file() {
    let directory = tempfile::tempdir().expect("test: directory");
    let path = directory.path().join("fop.xconf");
    std::fs::write(
        &path,
        "<fop><strict-validation>true</strict-validation>
         <target-resolution>300</target-resolution>
         <default-page-settings width='100pt'/>
         <renderers><renderer mime='application/pdf'>
           <version>1.6</version><filterList><value>null</value></filterList>
           <encryption-params><encryption-length>128</encryption-length>
             <user-password>file</user-password><noprint/></encryption-params>
           <fonts/>
         </renderer></renderers></fop>",
    )
    .expect("test: file");
    let name = path.to_str().expect("test: UTF-8 path");
    let with = |args: &[&str]| accepted(&[&["in.fo", "-c", name], args].concat());

    let job = with(&["o.pdf"]);
    assert_eq!(job.pdf.settings.version, Some(PdfVersion::V1_6));
    assert!(!job.pdf.settings.compress);
    assert_eq!(job.configuration.page_size.0, Some(Length::from_pt(100.0)));
    let password = |job: &Job| {
        let encryption = job.pdf.settings.encryption.as_ref();
        encryption.map(|e| e.user_password.clone())
    };
    assert_eq!(password(&job).as_deref(), Some("file"));
    assert_eq!(job.dpi, None, "PDF has no resolution");
    // The file configures fonts, and does not ask for those of the system.
    assert!(!job.context.uses_system_fonts(&job.configuration));
    let nesting = |job: &Job| {
        let collected = Arc::new(CollectSink::default());
        let format = job.output.as_ref().map(|output| output.format);
        let context = fop_context::Context::builder()
            .policy(job.context.event_policy(format, &job.configuration))
            .sink(collected.clone())
            .build()
            .expect("test: context");
        let id = EventId::new("fo.invalid-nesting");
        // Fatal events stop the run, which does not matter here.
        let _ = context.report(Event::new(id, Severity::Warning, "x"));
        collected.take()[0].severity
    };
    assert_eq!(nesting(&job), Severity::Fatal);

    let job = with(&[
        "o.pdf",
        "--pdf-version",
        "1.7",
        "--compress",
        "-u",
        "option",
        "-r",
    ]);
    assert_eq!(job.pdf.settings.version, Some(PdfVersion::V1_7));
    assert!(job.pdf.settings.compress);
    assert_eq!(password(&job).as_deref(), Some("option"));
    assert_eq!(nesting(&job), Severity::Warning);
    let job = with(&["o.pdf", "--severity", "fo.invalid-nesting=info"]);
    assert_eq!(nesting(&job), Severity::Info);

    let job = with(&["o.png"]);
    assert_eq!(job.dpi, Some(300));
    assert!(
        job.context.uses_system_fonts(&job.configuration),
        "there is no section for PNG"
    );
    assert!(job.pdf.settings.encryption.is_none());
    assert_eq!(with(&["o.png", "--dpi", "50"]).dpi, Some(50));
    // The configuration is an input too.
    let error = job_of(&["in.fo", "-c", name, name]);
    assert!(error.is_some_and(|error| error.contains("overwrite the input")));
}

#[test]
fn pdfa_and_the_configuration_file() {
    let directory = tempfile::tempdir().expect("test: directory");
    let file = |name: &str, content: &str| {
        let path = directory.path().join(name);
        let content = format!(
            "<fop><renderers><renderer mime='application/pdf'>{content}</renderer></renderers></fop>"
        );
        std::fs::write(&path, content).expect("test: file");
        path.to_str().expect("test: UTF-8 path").to_string()
    };
    // The option brings its version, and wins over that in the file.
    let version = file("version", "<version>1.7</version>");
    let job = accepted(&["in.fo", "o.pdf", "-c", &version, "--pdfa"]);
    assert_eq!(job.pdf.settings.version, None);
    assert!(job.pdf.settings.compliance.is_some());
    // The message is about what the user has written.
    let pdfa = file("pdfa", "<pdf-a-mode>PDF/A-1b</pdf-a-mode>");
    for option in [["--pdf-version", "1.7"], ["-u", "x"]] {
        let args = [&["in.fo", "o.pdf", "-c", &pdfa][..], &option].concat();
        let message = job_of(&args).expect("test: an error");
        assert!(
            message.starts_with("<pdf-a-mode> in the configuration file"),
            "{message}"
        );
    }
}

#[test]
fn options_that_do_nothing_are_refused() {
    for args in [
        &["--noconfig"][..],
        &["--cache", "x"],
        &["--flush"],
        &["--conserve"],
        &["--max-memory", "100"],
        &["--fail-fast"],
        &["--images-dir", "x"],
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
    assert_eq!(job.pdf.settings.version, Some(PdfVersion::V1_7));
    assert_eq!(job.pdf.settings.threads, 0);
    let text = |s: &str| Some(s.to_string());
    assert_eq!(
        job.pdf.settings.information,
        DocumentInformation {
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
fn tagged_pdf() {
    let run = |args: &[&'static str]| {
        let pdf = accepted(&[&["in.fo", "out.pdf"], args].concat()).pdf;
        (pdf.settings.compliance, pdf.settings.is_tagged)
    };
    assert_eq!(run(&[]), (None, false));
    assert_eq!(run(&["-a"]), (None, true));
    assert_eq!(run(&["--accessibility"]), (None, true));
    let ua = Some(PdfCompliance::PdfUA1);
    assert_eq!(run(&["--pdf-ua"]), (ua, false));
    assert_eq!(run(&["--pdf-ua", "--pdf-version", "1.7"]), (ua, false));
    let both = Some(PdfCompliance::PdfAUA1(PdfALevel::A2a));
    assert_eq!(run(&["--pdf-ua", "--pdfa=2a"]), (both, false));
    refused(
        &["in.fo", "out.pdf", "--pdf-ua", "--pdf-version", "1.4"],
        "--pdf-ua requires PDF version 1.7",
    );
}

#[test]
fn pdfa_conflicts() {
    let with = |args: &[&'static str]| [&["in.fo", "out.pdf", "--pdfa"], args].concat();
    assert_eq!(
        accepted(&with(&["--title", "T"])).pdf.settings.compliance,
        Some(PdfCompliance::PdfA1b)
    );
    refused(&with(&["--pdf-version", "1.7"]), "1.4");
    refused(&with(&["-o", "x"]), "incompatible with encryption");
    for (profile, expected) in [
        ("--pdfa=PDF/A-1b", PdfCompliance::PdfA1b),
        ("--pdfa=PDF/A-2b", PdfCompliance::PdfA2b),
        ("--pdfa=2u", PdfCompliance::PdfA2u),
        ("--pdfa=PDF/A-1a", PdfCompliance::PdfA1a),
        ("--pdfa=2a", PdfCompliance::PdfA2a),
        ("--pdfa=3A", PdfCompliance::PdfA3a),
        ("--pdfa=3B", PdfCompliance::PdfA3b),
        ("--pdfa=pdf/a-3u", PdfCompliance::PdfA3u),
    ] {
        // The last one counts.
        let job = accepted(&with(&[profile]));
        assert_eq!(job.pdf.settings.compliance, Some(expected));
    }
    let later = |args: &[&'static str]| with(&[&["--pdfa=2b"], args].concat());
    refused(
        &later(&["--pdf-version", "1.4"]),
        "requires PDF version 1.7",
    );
    accepted(&later(&["--pdf-version", "1.7"]));
    refused(&later(&["-u", "x"]), "ISO 19005-2");
    refused(&later(&["--pdfa-transparency", "flatten"]), "PDF/A-1b only");
    let ways = |args: &[&'static str]| accepted(&with(args)).pdf.settings.transparent_images;
    assert_eq!(ways(&[]), TransparentImages::Refuse);
    assert_eq!(
        ways(&["--pdfa-transparency", "refuse"]),
        TransparentImages::Refuse
    );
    assert_eq!(
        ways(&["--pdfa-transparency", "flatten"]),
        TransparentImages::Flatten
    );
    let job = accepted(&with(&["--title", "A & B", "--author", "x"]));
    assert_eq!(job.pdf.settings.information.title.as_deref(), Some("A & B"));
}

#[test]
fn compression() {
    let compress = |args: &[&'static str]| {
        accepted(&[&["in.fo", "out.pdf"], args].concat())
            .pdf
            .settings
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
        assert!(job.pdf.settings.encryption.is_some());
    }
}

#[test]
fn defaults() {
    let job = accepted(&["in.fo", "out.jpg"]);
    assert_eq!(job.jpeg_quality, 85);
    assert_eq!(job.dpi, None);
    assert_eq!(job.pdf.settings.version, None);
    assert!(job.pdf.settings.encryption.is_none());
    assert_eq!(job.pdf.settings.threads, 1);
    assert!(!job.json);
    let job = accepted(&["in.fo", "out.jpg", "--jpeg-quality", "75", "--dpi", "150"]);
    assert_eq!((job.jpeg_quality, job.dpi), (75, Some(150)));
    refused(
        &["in.fo", "out.pdf", "--output-format", "yaml"],
        "Invalid output format: yaml",
    );
}
