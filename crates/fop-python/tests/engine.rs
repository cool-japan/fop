//! Builds a package from the module, as an installed one looks, and runs the functions of
//! `engine.py` and `api.py` with the Python of this computer
//!
//! Without `python3`, or the one that PYO3_PYTHON names, the tests say so and pass.

#[path = "../../fop-fonts/tests/support/build_font.rs"]
#[allow(dead_code)]
mod build_font;

use build_font::FontBuilder;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::Command;

const CRATE: &str = env!("CARGO_MANIFEST_DIR");

fn python() -> OsString {
    std::env::var_os("PYO3_PYTHON").unwrap_or_else(|| "python3".into())
}

/// The module, which Cargo builds together with the library for this test
fn module() -> PathBuf {
    let name = format!(
        "{}fop_python{}",
        std::env::consts::DLL_PREFIX,
        std::env::consts::DLL_SUFFIX
    );
    let test = std::env::current_exe().expect("test: path of this program");
    let directories = test.ancestors().skip(1).take(2);
    let mut files = directories.map(|directory| directory.join(&name));
    files
        .find(|file| file.is_file())
        .expect("test: the module is next to this program")
}

fn link(from: &Path, to: &Path) {
    #[cfg(unix)]
    std::os::unix::fs::symlink(from, to).expect("test: link");
    #[cfg(not(unix))]
    std::fs::copy(from, to).expect("test: copy");
}

/// Calls the function with a font of the family "Boxes", whose letters are boxes half
/// an em wide.
fn run(file: &str, name: &str) {
    if has_python(file) {
        call(file, &format!("{name}()"));
    }
}

fn has_python(file: &str) -> bool {
    let version = Command::new(python())
        .args(["-c", "import sys; sys.exit(sys.version_info < (3, 9))"])
        .status();
    if !version.is_ok_and(|status| status.success()) {
        eprintln!("SKIPPED: there is no Python 3.9 or later to run {file} with");
        return false;
    }
    true
}

fn call(file: &str, function: &str) {
    let directory = tempfile::tempdir().expect("test: directory");
    let package = directory.path().join("fop");
    std::fs::create_dir(&package).expect("test: directory");
    let crate_dir = Path::new(CRATE);
    for entry in std::fs::read_dir(crate_dir.join("python/fop")).expect("test: package") {
        let entry = entry.expect("test: entry");
        if entry.path().is_file() {
            std::fs::copy(entry.path(), package.join(entry.file_name())).expect("test: copy");
        }
    }
    let extension = if cfg!(windows) { "pyd" } else { "abi3.so" };
    link(&module(), &package.join(format!("fop.{extension}")));
    std::fs::copy(crate_dir.join("README.md"), package.join("README.md")).expect("test: copy");
    // This is not a part of the package of this crate.
    let guide = crate_dir.join("../../docs/README.md");
    if guide.is_file() {
        std::fs::copy(guide, package.join("GUIDE.md")).expect("test: copy");
    }
    let letters: String = (' '..='~').collect();
    let font = FontBuilder::new("Boxes").chars(&letters, 500).build();
    std::fs::write(package.join("boxes.ttf"), font).expect("test: font");

    let program = format!("import {file}; {file}.{function}");
    let output = Command::new(python())
        .args(["-W", "error", "-B", "-c", &program])
        .env("SOURCE_DATE_EPOCH", DATE.to_string())
        .env(
            "PYTHONPATH",
            std::env::join_paths([directory.path(), &crate_dir.join("tests")])
                .expect("test: search path"),
        )
        .output()
        .expect("test: start Python");
    assert!(
        output.status.success(),
        "{}\n{}{}",
        output.status,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// 2026-01-02 03:04:05 UTC
const DATE: u64 = 1_767_323_045;

/// Documents of many kinds; without the repository around this crate, only a short one
fn documents() -> Vec<(String, String)> {
    let short = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>
        <fo:simple-page-master master-name="A"><fo:region-body/></fo:simple-page-master>
        </fo:layout-master-set><fo:page-sequence master-reference="A">
        <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
        </fo:page-sequence></fo:root>"#;
    let mut documents = vec![("short".to_string(), short.to_string())];
    let corpus = Path::new(CRATE).join("../../tests/corpus");
    if corpus.is_dir() {
        for name in ["docbook/book", "statement/bank-account", "manual/pump"] {
            let path = corpus.join(name).with_extension("fo");
            let text = std::fs::read_to_string(&path);
            let text = text.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            documents.push((name.replace('/', "-"), text));
        }
    }
    documents
}

/// Python writes what the library writes with the same settings.
#[test]
fn the_files_are_those_of_the_library() {
    use fop::{Context, Format, Input, Output, OutputOptions, PdfOptions};
    use std::time::{Duration, UNIX_EPOCH};
    if !has_python("api.py") {
        return;
    }
    let directory = tempfile::tempdir().expect("test: directory");
    let documents = documents();
    for (name, document) in &documents {
        let path = directory.path().join(name).with_extension("fo");
        std::fs::write(path, document).expect("test: document");
    }
    call("api", &format!("write_files({:?})", directory.path()));

    let mut pdf = PdfOptions {
        produced_at: Some(UNIX_EPOCH + Duration::from_secs(DATE)),
        is_tagged: true,
        ..PdfOptions::default()
    };
    pdf.information.title = Some("Title".into());
    let formats: [(&str, OutputOptions); 3] = [
        ("pdf", pdf.into()),
        ("ps", Format::PostScript.into()),
        ("text", Format::Text.into()),
    ];
    for (name, document) in &documents {
        for (extension, options) in &formats {
            let mut expected = Vec::new();
            let output = Output::to_writer(options.clone(), &mut expected);
            let result = fop::process(Input::text(document), output, &Context::new());
            result.expect("test: library");
            let made = directory.path().join(name).with_extension(extension);
            let made = std::fs::read(made).expect("test: file of Python");
            assert!(made == expected, "{name}.{extension}");
        }
    }
}

macro_rules! python_tests {
    ($module:ident, $source:literal: $($name:ident),* $(,)?) => {
        mod $module {
            $(#[test] fn $name() { super::run(stringify!($module), stringify!($name)); })*

            #[test]
            fn every_python_test_runs() {
                let names: Vec<_> = include_str!($source)
                    .lines()
                    .filter_map(|line| line.strip_prefix("def test_")?.split_once('('))
                    .map(|(name, _)| format!("test_{name}"))
                    .collect();
                assert_eq!(names, [$(stringify!($name)),*]);
            }
        }
    };
}

python_tests! {
    engine, "engine.py":
    test_font_bytes_are_in_the_pdf,
    test_font_files_and_directories,
    test_unusable_fonts,
    test_system_fonts,
    test_pictures_reach_the_engine,
    test_a_picture_is_in_the_pdf,
    test_nothing_is_allowed_without_options,
    test_allow_and_base_url,
    test_resolver,
    test_events,
    test_an_event_can_stop_the_conversion,
    test_exceptions_of_callbacks,
    test_every_limit,
    test_wrong_limits,
    test_timeout,
    test_wrong_arguments,
    test_formats,
    test_encodings,
    test_convert_file,
    test_threads,
    test_converter_uses_the_same_steps,
    test_verbose,
    test_documentation,
    test_examples_of_the_readme,
    test_examples_of_the_guide,
}

python_tests! {
    api, "api.py":
    test_exceptions_derive_from_the_old_ones,
    test_places_of_errors,
    test_every_format,
    test_pages,
    test_outputs,
    test_no_input_file_is_overwritten,
    test_pictures_of_text_need_a_font,
    test_external_entities,
    test_a_stream_that_fails,
    test_sources,
    test_stylesheet,
    test_numbers_for_a_stylesheet,
    test_events_name_their_file,
    test_stylesheet_errors,
    test_document_information,
    test_encryption,
    test_pdfa_and_pdfua,
    test_raster_options,
    test_wrong_options,
    test_configuration_file,
    test_hyphenation,
    test_severities,
    test_strict_validation,
    test_check,
    test_events_go_to_the_logger,
    test_cancel_from_another_thread,
    test_keyboard_interrupt,
    test_a_handler_for_sigterm,
    test_other_threads_run,
    test_callbacks_run_in_the_calling_thread,
    test_an_engine_in_a_callback,
}
