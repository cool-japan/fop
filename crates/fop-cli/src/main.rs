//! The `fop` command: converts XSL-FO documents to PDF and other formats.

mod apache_args;
mod cli;
mod config;
mod encryption;
mod error;
mod job;
mod output;
mod render;
mod report;
mod session;
mod settings;
mod verify;
#[cfg(feature = "xslt")]
mod xslt;

use clap::Parser;
use fop_context::Resource;
use fop_layout::LayoutEngine;
use std::ffi::OsString;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::sync::Arc;
use std::time::Instant;

use cli::Cli;
use encryption::Encryption;
use error::{CliError, CliResult, ErrorContext, ErrorKind};
#[cfg(feature = "xslt")]
use job::Input;
use job::{Job, Location};
use output::{OutputFile, Staging};
use report::{Reporter, Stats, ValidationReport, Verbosity};
use session::{Document, EventLog, Session};

fn main() {
    let code = match start() {
        Ok(()) => 0,
        Err(error) => {
            print_error(&error);
            error.kind.exit_code()
        }
    };
    std::process::exit(code);
}

/// Print an error, whatever the log level is.
fn print_error(error: &CliError) {
    if error.broken_pipe {
        return;
    }
    report::message(format_args!("Error: {}", error.message()));
    let causes = error.causes();
    if !causes.is_empty() {
        report::message("\nCaused by:");
        for (i, cause) in causes.iter().enumerate() {
            report::message(format_args!("  {i}: {cause}"));
        }
    }
    if error.kind == ErrorKind::Usage {
        report::message("\nFor more information, try 'fop --help'.");
    }
}

/// Read the command line and run the job that it describes.
fn start() -> CliResult<()> {
    let mut args = std::env::args_os();
    let program = args.next().unwrap_or_else(|| "fop".into());
    let args = apache_args::translate(args.collect()).map_err(CliError::usage)?;
    let args: Vec<OsString> = std::iter::once(program).chain(args).collect();
    let cli = Cli::parse_from(args);

    if cli.show_version {
        print_version();
        return Ok(());
    }

    let verbosity = if cli.quiet {
        Verbosity::Quiet
    } else if cli.debug {
        Verbosity::Debug
    } else if cli.verbose {
        Verbosity::Verbose
    } else {
        Verbosity::Normal
    };
    report::init_logging(verbosity);
    let reporter = Reporter::new(verbosity == Verbosity::Quiet, cli.no_progress);
    let job = Job::new(cli)?;

    let mut validation = None;
    let events = Arc::new(EventLog::new(
        job.output.as_ref().map(|output| output.format),
        job.control.abort_on,
        verbosity == Verbosity::Quiet,
    ));
    let result = panic::catch_unwind(AssertUnwindSafe(|| {
        run(&job, reporter, &events, &mut validation)
    }))
    // The panic message itself is already on stderr.
    .unwrap_or_else(|_| {
        Err(CliError::internal(
            "Internal error; please report it together with the document",
        ))
    });

    if job.json {
        let stats = result.as_ref().ok().filter(|_| job.stats);
        let text = report::json_report(
            result.as_ref().err(),
            validation.as_ref(),
            stats,
            &events.take(),
        );
        if job.writes_to_stdout() {
            report::message(text);
        } else {
            report::result(text);
        }
    }
    result.map(|_| ())
}

/// Convert one document.
fn run(
    job: &Job,
    mut reporter: Reporter,
    events: &Arc<EventLog>,
    validation: &mut Option<ValidationReport>,
) -> CliResult<Stats> {
    let start = Instant::now();
    let mut stats = Stats::default();
    let session = Session::start(job, Arc::clone(events))?;

    reporter.banner();
    let prepare = |target: Option<&Location>| {
        let Some(path) = target.and_then(Location::file) else {
            return Ok(None);
        };
        job::check_output_directory(path)?;
        OutputFile::new(path).map(Some)
    };
    let output_file = prepare(job.output.as_ref().map(|output| &output.target))?;
    let fo_file = prepare(job.fo_output.as_ref())?;
    for file in output_file.iter().chain(&fo_file) {
        file.remove_old()?;
    }
    session.report_findings(&job.findings)?;
    job.input.check_files()?;

    let fo = read_input(job, &session, &mut reporter, &mut stats)?;
    #[cfg(feature = "xslt")]
    if let Document::Transformed(document) = &fo {
        save_fo(job, document, fo_file, &session, &mut reporter, &mut stats)?;
    }
    #[cfg(not(feature = "xslt"))]
    drop(fo_file);

    let name = match job.input.location() {
        Location::Standard => "from stdin".to_string(),
        Location::File(path) => path.display().to_string(),
    };
    reporter.start_phase("Parsing XSL-FO document...");
    let phase = Instant::now();
    let mut fo_tree = session.parse(&fo, &name)?;
    drop(fo);
    let (width, height) = job.page_size;
    fo_tree.set_default_page_size(width, height);
    stats.nodes = fo_tree.len();
    stats.parse = phase.elapsed();
    reporter.finish_phase(
        &format!("Parsed FO tree ({} nodes)", stats.nodes),
        stats.parse,
    );

    let Some(output) = &job.output else {
        if job.fo_output.is_some() {
            stats.total = start.elapsed();
            reporter.info(format_args!(
                "Success: {} saved in {}",
                report::format_bytes(stats.output_size),
                report::format_duration(stats.total)
            ));
            if job.stats && !job.json {
                reporter.info(stats.to_text());
            }
            return Ok(stats);
        }
        // Each warning is shown already; the JSON report repeats them.
        let warnings = &fo_tree.diagnostics;
        *validation = Some(ValidationReport {
            status: if warnings.is_empty() {
                "valid"
            } else {
                "warning"
            },
            issues: warnings.iter().map(ToString::to_string).collect(),
        });
        stats.total = start.elapsed();
        if !job.json {
            // This is the result of the run, not a message about its progress.
            if !reporter.is_quiet() {
                match warnings.len() {
                    0 => report::result("Document is valid (parsed without errors)"),
                    count => report::result(format_args!(
                        "Document can be processed, with {count} warning(s)"
                    )),
                }
            }
            if job.stats {
                reporter.info(stats.to_text());
            }
        }
        return Ok(stats);
    };

    reporter.start_phase("Processing layout...");
    let phase = Instant::now();
    let conversion = session.finish(render::conversion(job, output.format, &session))?;
    // Plain text has no place for pictures.
    if output.format != job::OutputFormat::Text {
        session.load_images(&fo_tree, conversion.services())?;
    }
    let area_tree = LayoutEngine::with_services(conversion.services())
        .layout(&fo_tree)
        .or_error(ErrorKind::Conversion, || "Failed to process layout".into());
    let area_tree = session.finish(area_tree)?;
    // The layout engine does not count while it works.
    session.charge(Resource::Pages, render::page_count(&area_tree))?;
    session.charge(Resource::Areas, area_tree.len())?;
    stats.areas = area_tree.len();
    stats.layout = phase.elapsed();
    reporter.finish_phase(
        &format!("Layout complete ({} areas)", stats.areas),
        stats.layout,
    );

    let format = output.format;
    reporter.start_phase(&format!("Rendering {}...", format.name()));
    let phase = Instant::now();
    // Images are written at once, under temporary names. The other formats are complete
    // in memory in any case.
    let is_image = matches!(format, job::OutputFormat::Png | job::OutputFormat::Jpeg);
    let path = output_file.as_ref().map(|file| file.path().to_path_buf());
    let mut first = output_file;
    let mut staging = Staging::default();
    let mut stage = |data| {
        let file = match (first.take(), &path) {
            (Some(first), _) => first,
            (None, Some(path)) => {
                OutputFile::new(&output::page_file_name(path, staging.len() + 1))?
            }
            (None, None) => return Err(CliError::internal("There is no output file")),
        };
        staging.add(file, data)
    };
    let mut documents = Vec::new();
    let rendered = render::render(
        job,
        format,
        &fo_tree,
        &area_tree,
        &conversion,
        &mut |data| {
            stats.output_size += data.len() as u64;
            session.charge(Resource::OutputBytes, data.len())?;
            if is_image && path.is_some() {
                return stage(data);
            }
            documents.push(data);
            Ok(())
        },
    );
    session.finish(rendered)?;
    stats.pages = render::page_count(&area_tree);
    stats.render = phase.elapsed();
    reporter.finish_phase(
        &format!("{} rendered ({} pages)", format.name(), stats.pages),
        stats.render,
    );

    // All checks come before writing: a document that fails them must not
    // appear under the name of the output file.
    if format == job::OutputFormat::Pdf {
        check_pdf(job, &documents, &mut reporter, validation)?;
    }
    session.check()?;

    let phase = Instant::now();
    match &path {
        None => {
            let [document] = documents.as_slice() else {
                return Err(CliError::conversion(format!(
                    "The document has {} pages, but {} output on stdout can hold only one; \
                     write to a file instead",
                    documents.len(),
                    format.name()
                )));
            };
            output::write_stdout(document)?;
            reporter.finish_phase("Written to stdout", phase.elapsed());
        }
        Some(path) => {
            documents.into_iter().try_for_each(stage)?;
            let files = staging.commit()?;
            let next = output::page_file_name(path, files.len() + 1);
            if format.has_a_file_per_page() && next.exists() {
                log::warn!(
                    "{} is left over from another run; this document has only {} page(s)",
                    next.display(),
                    files.len()
                );
            }
            for file in &files {
                reporter.finish_phase(&format!("Saved to {}", file.display()), phase.elapsed());
            }
        }
    }
    stats.total = start.elapsed();
    reporter.info(format_args!(
        "Success: {} page(s), {} in {}",
        stats.pages,
        report::format_bytes(stats.output_size),
        report::format_duration(stats.total)
    ));
    if job.stats && !job.json {
        reporter.info(stats.to_text());
    }
    Ok(stats)
}

/// Write the document that a stylesheet has made, if that was asked for. This comes before
/// it is parsed, so that it can be looked at if that fails.
#[cfg(feature = "xslt")]
fn save_fo(
    job: &Job,
    document: &xslt::Transformed,
    file: Option<OutputFile>,
    session: &Session,
    reporter: &mut Reporter,
    stats: &mut Stats,
) -> CliResult<()> {
    if job.fo_output.is_none() {
        return Ok(());
    }
    let phase = Instant::now();
    let data = document.to_xml();
    if job.output.is_none() {
        stats.output_size = data.len() as u64;
    }
    session.charge(Resource::OutputBytes, data.len())?;
    let target = match file {
        Some(file) => {
            let name = file.path().display().to_string();
            let mut staging = Staging::default();
            staging.add(file, data)?;
            staging.commit()?;
            name
        }
        None => {
            output::write_stdout(&data)?;
            "stdout".to_string()
        }
    };
    reporter.finish_phase(&format!("Saved XSL-FO to {target}"), phase.elapsed());
    Ok(())
}

/// Get the XSL-FO document, by way of XSLT if necessary.
fn read_input(
    job: &Job,
    session: &Session,
    reporter: &mut Reporter,
    stats: &mut Stats,
) -> CliResult<Document> {
    let phase = Instant::now();
    let (data, text) = match job.input.location() {
        Location::Standard => {
            reporter.start_phase("Reading from stdin...");
            let data = session
                .read(io::stdin().lock())
                .or_error(ErrorKind::Io, || "Failed to read from stdin".to_string())?;
            (data, "Read input from stdin".to_string())
        }
        Location::File(path) => {
            reporter.start_phase("Reading input file...");
            let data = std::fs::File::open(path)
                .and_then(|file| session.read(file))
                .or_error(ErrorKind::Io, || {
                    format!("Failed to read input file: {}", path.display())
                })?;
            (data, format!("Read input file: {}", path.display()))
        }
    };
    stats.input_size = Some(data.len() as u64);
    reporter.finish_phase(&text, phase.elapsed());

    #[cfg(feature = "xslt")]
    if let Input::Xslt {
        xml,
        stylesheet,
        parameters,
        catalogs,
    } = &job.input
    {
        reporter.start_phase("Performing XSLT transformation...");
        let phase = Instant::now();
        let name = xml.file().map(|path| path.display().to_string());
        let request = xslt::Request {
            xml: &data,
            name: name.as_deref().unwrap_or("stdin"),
            file: xml.file(),
            stylesheet,
            parameters,
            catalogs,
        };
        let document = xslt::transform(&request, job, session)?;
        reporter.finish_phase("XSLT transformation complete", phase.elapsed());
        return Ok(Document::Transformed(Arc::new(document)));
    }
    Ok(Document::Text(data))
}

fn check_pdf(
    job: &Job,
    documents: &[Vec<u8>],
    reporter: &mut Reporter,
    validation: &mut Option<ValidationReport>,
) -> CliResult<()> {
    for pdf in documents {
        if let Some(strict) = job.pdf.validate {
            reporter.start_phase("Validating PDF...");
            let phase = Instant::now();
            let password = (job.pdf.encryption.as_ref()).map_or("", Encryption::user_password);
            let (report, outcome) = verify::validate(pdf, strict, password);
            if outcome.is_ok() {
                reporter.finish_phase("PDF validation passed", phase.elapsed());
                // The JSON report contains them anyway.
                if !job.json {
                    for issue in &report.issues {
                        log::warn!("PDF validation: {issue}");
                    }
                }
            }
            *validation = Some(report);
            outcome?;
        }
        if job.pdf.render_verify {
            reporter.start_phase("Render-verifying PDF...");
            let phase = Instant::now();
            let pages = verify::render(pdf, job.dpi)?;
            reporter.finish_phase(
                &format!("Render-verify complete ({pages} pages)"),
                phase.elapsed(),
            );
        }
    }
    Ok(())
}

fn print_version() {
    report::result(format_args!(
        "FOP (Rust), an XSL-FO processor compatible with the command line of Apache FOP\n\
         Version: {}\n\
         Output formats: PDF, PostScript, SVG, PNG, JPEG, plain text",
        env!("CARGO_PKG_VERSION")
    ));
}
