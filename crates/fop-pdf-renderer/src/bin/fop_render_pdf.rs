//! fop-render-pdf — CLI tool to render PDF pages to PNG images
//!
//! Usage:
//!   fop-render-pdf input.pdf output.png         # render page 0
//!   fop-render-pdf input.pdf output.png --page 2
//!   fop-render-pdf input.pdf output.png --dpi 300
//!   fop-render-pdf input.pdf output-%d.png --all  # all pages

use fop_pdf_renderer::{Diagnostic, PdfRenderer, RenderOptions};
use std::process::ExitCode;

const USAGE: &str = "\
Usage: fop-render-pdf <input.pdf> <output.png> [OPTIONS]

Options:
  --page N     Page to render (0-indexed, default: 0)
  --dpi N      Output resolution in DPI (default: 150)
  --all        Render all pages (output must contain %d, e.g. page-%d.png)
  --strict     Fail if anything in the PDF cannot be interpreted
  -h, --help   Print this help";

struct Arguments {
    input: String,
    output: String,
    page: usize,
    dpi: f32,
    all: bool,
    strict: bool,
}

/// Parse the command line; `None` if help was requested
fn parse_arguments(args: impl Iterator<Item = String>) -> Result<Option<Arguments>, String> {
    let mut files = Vec::new();
    let (mut page, mut dpi, mut all, mut strict) = (0, 150.0, false, false);
    let mut args = args;
    while let Some(arg) = args.next() {
        let mut value = |what: &str| args.next().ok_or(format!("{arg} needs {what}"));
        match arg.as_str() {
            "-h" | "--help" => return Ok(None),
            "--page" => {
                let text = value("a page index")?;
                page = text
                    .parse()
                    .map_err(|_| format!("invalid page index '{text}'"))?;
            }
            "--dpi" => {
                let text = value("a resolution")?;
                dpi = text
                    .parse()
                    .ok()
                    .filter(|dpi: &f32| dpi.is_finite() && *dpi > 0.0)
                    .ok_or(format!("invalid resolution '{text}'"))?;
            }
            "--all" => all = true,
            "--strict" => strict = true,
            option if option.starts_with("--") => return Err(format!("unknown option {option}")),
            _ => files.push(arg),
        }
    }
    let [input, output] = <[String; 2]>::try_from(files)
        .map_err(|files| format!("expected 2 file names, got {}", files.len()))?;
    if all && !output.contains("%d") {
        return Err("--all requires an output path with '%d' (e.g. page-%d.png)".to_string());
    }
    Ok(Some(Arguments {
        input,
        output,
        page,
        dpi,
        all,
        strict,
    }))
}

fn print_warnings(diagnostics: &[Diagnostic]) {
    for diagnostic in diagnostics {
        eprintln!("  Warning: {diagnostic}");
    }
}

fn run(arguments: &Arguments) -> Result<(), String> {
    let data = std::fs::read(&arguments.input)
        .map_err(|e| format!("cannot read {}: {e}", arguments.input))?;
    let options = RenderOptions {
        strict: arguments.strict,
        ..RenderOptions::default()
    };
    let renderer = PdfRenderer::from_bytes_with_options(&data, options)
        .map_err(|e| format!("cannot parse the PDF: {e}"))?;
    let page_count = renderer.page_count();
    eprintln!("PDF has {page_count} page(s)");
    print_warnings(renderer.diagnostics());

    let pages = if arguments.all {
        0..page_count
    } else {
        arguments.page..arguments.page.saturating_add(1)
    };
    for page in pages {
        let path = if arguments.all {
            arguments.output.replace("%d", &page.to_string())
        } else {
            arguments.output.clone()
        };
        eprintln!("Rendering page {page} at {} DPI → {path}", arguments.dpi);
        let raster = renderer
            .render_page(page, arguments.dpi)
            .map_err(|e| format!("cannot render page {page}: {e}"))?;
        print_warnings(&raster.diagnostics);
        raster
            .save_png(&path)
            .map_err(|e| format!("cannot write {path}: {e}"))?;
    }
    Ok(())
}

fn main() -> ExitCode {
    let arguments = match parse_arguments(std::env::args().skip(1)) {
        Ok(Some(arguments)) => arguments,
        Ok(None) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Err(message) => {
            eprintln!("Error: {message}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(&arguments) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("Error: {message}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Option<Arguments>, String> {
        parse_arguments(args.iter().map(ToString::to_string))
    }

    #[test]
    fn test_arguments() {
        let parsed = parse(&["a.pdf", "--page", "2", "b.png", "--strict", "--dpi", "72"])
            .expect("test: valid arguments")
            .expect("test: no help");
        assert_eq!(
            (parsed.input.as_str(), parsed.output.as_str()),
            ("a.pdf", "b.png")
        );
        assert_eq!((parsed.page, parsed.dpi), (2, 72.0));
        assert!(parsed.strict && !parsed.all);
        assert!(matches!(parse(&["--help"]), Ok(None)));
    }

    /// Invalid values used to be replaced by the defaults.
    #[test]
    fn test_invalid_arguments_are_errors() {
        for args in [
            &["a.pdf", "b.png", "--page", "x"][..],
            &["a.pdf", "b.png", "--page"],
            &["a.pdf", "b.png", "--dpi", "0"],
            &["a.pdf", "b.png", "--dpi", "NaN"],
            &["a.pdf", "b.png", "--pages"],
            &["a.pdf"],
            &["a.pdf", "b.png", "--all"],
        ] {
            assert!(parse(args).is_err(), "{args:?}");
        }
    }
}
