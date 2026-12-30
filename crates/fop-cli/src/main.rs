//! The `fop` command: converts XSL-FO documents to PDF and other formats.

mod apache_args;
mod cli;
mod error;
mod job;
mod output;
mod render;
mod report;
mod session;
mod settings;
mod signals;
mod verify;

use clap::Parser;
use fop::Format;
#[cfg(feature = "xslt")]
use fop::Stylesheet;
#[cfg(feature = "xslt")]
use fop_context::Resource;
#[cfg(feature = "xslt")]
use fop_render::OutputFile;
use fop_render::PdfCompliance;
use std::ffi::OsString;
use std::io;
use std::panic::{self, AssertUnwindSafe};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use cli::Cli;
use error::{CliError, CliResult, ErrorContext, ErrorKind};
#[cfg(feature = "xslt")]
use job::Input;
use job::{Job, Location};
use output::Finished;
use report::{Reporter, Stats, ValidationReport, Verbosity};
use session::{Document, EventLog, Session};

fn main() {
    let code = match start() {
        Ok(()) => 0,
        Err(error) => {
            print_error(&error);
            signals::exit_code().unwrap_or(error.kind.exit_code())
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
    let report_to_stdout = (cli.output_format == "json").then(|| !cli.names_stdout());
    let job = Job::new(cli).inspect_err(|error| {
        // Mistakes on the command line are for people. That a file is missing is not one.
        if let (Some(to_stdout), ErrorKind::Io) = (report_to_stdout, error.kind) {
            let text = report::json_report(Some(error), None, None, &[]);
            if to_stdout {
                report::result(text);
            } else {
                report::message(text);
            }
        }
    })?;

    if let Err(error) = signals::listen() {
        log::warn!("Ctrl-C and SIGTERM end the program without removing temporary files: {error}");
    }

    let mut validation = None;
    let events = Arc::new(EventLog::new(job.abort_on, verbosity == Verbosity::Quiet));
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
        output::output_file(path).map(Some)
    };
    let output_file = prepare(job.output.as_ref().map(|output| &output.target))?;
    let fo_file = prepare(job.fo_output.as_ref())?;
    let reported = session.job.report_findings();
    reported.map_err(|error| session.error(error))?;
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
    let fo_tree = session.parse(&fo, &name)?;
    drop(fo);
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
        let found = session.check_references(&fo_tree)?;
        let warnings = &fo_tree.diagnostics;
        let count = warnings.len() + found.len();
        *validation = Some(ValidationReport {
            status: if count == 0 { "valid" } else { "warning" },
            issues: warnings
                .iter()
                .map(ToString::to_string)
                .chain(found)
                .collect(),
        });
        stats.total = start.elapsed();
        if !job.json {
            // This is the result of the run, not a message about its progress.
            if !reporter.is_quiet() {
                match count {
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

    let format = output.format;
    reporter.start_phase(&format!("Laying out and writing {}...", format.name()));
    let phase = Instant::now();
    let conversion = session.job.finish(session.job.conversion(job.base.clone()));
    let conversion = conversion.map_err(|error| session.error(error))?;
    let (finished, written) =
        render::convert(job, output, &fo_tree, &conversion, output_file, &session)?;
    stats.output_size = written.bytes;
    stats.pages = written.pages;
    stats.areas = written.areas;
    stats.render = written.render;
    // With several threads they overlap.
    stats.layout = phase.elapsed().saturating_sub(written.render);
    reporter.finish_phase(
        &format!("Layout complete ({} areas)", stats.areas),
        stats.layout,
    );
    reporter.finish_phase(
        &format!("{} rendered ({} pages)", format.name(), stats.pages),
        stats.render,
    );

    // The checks come before the file gets its name: a document that fails them must not
    // appear under it.
    let phase = Instant::now();
    match finished {
        Finished::Written => reporter.finish_phase("Written to stdout", phase.elapsed()),
        Finished::Held(document) => {
            check_pdf(job, &session, &document, &mut reporter, validation)?;
            session.check()?;
            output::write_stdout(&document)?;
            reporter.finish_phase("Written to stdout", phase.elapsed());
        }
        Finished::Files(mut staging) => {
            let is_checked = job.pdf.validate.is_some() || job.pdf.render_verify.is_some();
            if is_checked && format == Format::Pdf {
                for document in staging.read() {
                    check_pdf(job, &session, &document?, &mut reporter, validation)?;
                }
            }
            session.check()?;
            let files = staging.commit()?;
            let requested = output.target.file().unwrap_or(Path::new(""));
            let next = output::page_file_name(requested, files.len() + 1);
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
    document: &fop::Transformed,
    file: Option<OutputFile>,
    session: &Session,
    reporter: &mut Reporter,
    stats: &mut Stats,
) -> CliResult<()> {
    let Some(target) = &job.fo_output else {
        return Ok(());
    };
    let phase = Instant::now();
    let data = document.to_xml();
    if job.output.is_none() {
        stats.output_size = data.len() as u64;
    }
    session.charge(Resource::OutputBytes, data.len())?;
    let target = match (target.file(), file) {
        (Some(path), Some(file)) => {
            let mut staging = output::Staging::default();
            staging.write(path, file, &data)?;
            staging.commit()?;
            path.display().to_string()
        }
        _ => {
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
            let data = signals::while_waiting(|| session.job.read(io::stdin().lock()))
                .or_error(ErrorKind::Io, || "Failed to read from stdin".to_string())?;
            (data, "Read input from stdin".to_string())
        }
        Location::File(path) => {
            reporter.start_phase("Reading input file...");
            // It can be a pipe.
            let read = || std::fs::File::open(path).and_then(|file| session.job.read(file));
            let data = signals::while_waiting(read).or_error(ErrorKind::Io, || {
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
        // They are in the context.
        catalogs: _,
    } = &job.input
    {
        reporter.start_phase("Performing XSLT transformation...");
        let phase = Instant::now();
        let name = xml.file().map(|path| path.display().to_string());
        let uri = match xml.file() {
            Some(file) => Some(fop::uri_of_file(file)?),
            // A document from stdin is where --base-uri says.
            None => job.base.clone(),
        };
        const STDIN: &str = "stdin";
        let is_file = name.is_some();
        let mut request = fop::Input::bytes(&data).with_name(name.unwrap_or(STDIN.into()));
        if let Some(uri) = uri {
            request = request.with_base(uri);
        }
        let stylesheet = parameters
            .iter()
            .fold(Stylesheet::file(stylesheet), |stylesheet, (name, value)| {
                stylesheet.with_parameter(name, value)
            });
        let document = session.job.transform(request.with_stylesheet(stylesheet));
        let document = document.map_err(|error| match is_file {
            true => session.error(error),
            false => session.error_without_file(error, STDIN),
        })?;
        reporter.finish_phase("XSLT transformation complete", phase.elapsed());
        return Ok(Document::Transformed(document));
    }
    Ok(Document::Text(data))
}

fn check_pdf(
    job: &Job,
    session: &Session,
    pdf: &[u8],
    reporter: &mut Reporter,
    validation: &mut Option<ValidationReport>,
) -> CliResult<()> {
    if let Some(strict) = job.pdf.validate {
        reporter.start_phase("Validating PDF...");
        let phase = Instant::now();
        let password = (job.pdf.settings.encryption.as_ref())
            .map_or("", |encryption| encryption.user_password.as_str());
        let mode = job
            .pdf
            .settings
            .compliance
            .unwrap_or(PdfCompliance::Standard);
        // It has no checkpoints, and nothing but temporary files is there yet.
        let (report, outcome) =
            signals::while_waiting(|| verify::validate(pdf, strict, password, mode));
        session.check()?;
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
    if let Some(strict) = job.pdf.render_verify {
        reporter.start_phase("Render-verifying PDF...");
        let phase = Instant::now();
        let report = |event| {
            let reported = session.job.report(event);
            reported.map_err(|error| session.error(error))
        };
        let system_fonts = job.context.uses_system_fonts(&job.configuration);
        let render = || verify::render(pdf, job.dpi, system_fonts, || session.check(), report);
        let rendering = signals::while_waiting(render)?;
        let pages = rendering.pages;
        let text = match rendering.gaps {
            0 => format!("Render-verify complete ({pages} pages)"),
            // The warnings before this say what is missing.
            _ => {
                format!("Render-verify incomplete ({pages} pages, of which parts were not checked)")
            }
        };
        reporter.finish_phase(&text, phase.elapsed());
        if strict && rendering.gaps > 0 {
            return Err(CliError::validation(format!(
                "Render-verify is incomplete: {} of the PDF cannot be checked",
                match rendering.gaps {
                    1 => "a part".to_string(),
                    count => format!("{count} parts"),
                }
            )));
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
