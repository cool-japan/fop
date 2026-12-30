//! Where the output of the command goes: files, or stdout.

use fop::{Format, Target, Written};
use fop_core::FoTree;
use fop_render::{Conversion, OutputFile};
use std::io;
use std::path::{Path, PathBuf};

use crate::error::{CliError, CliResult};
use crate::job::{Input, Job, Output};
use crate::output::{self, Destination, Finished, Staging, Tally, Writer};
use crate::session::Session;

/// Lay out a document and write each page as soon as it is finished: SVG, PNG and JPEG to a
/// file per page, as in Apache FOP, and all other formats to a single one. Nothing has its
/// final name yet.
///
/// SVG for stdout, which can hold only one document, has the pages below each other. PNG and
/// JPEG are possible there for one page only.
pub fn convert(
    job: &Job,
    output: &Output,
    fo_tree: &FoTree,
    conversion: &Conversion,
    file: Option<OutputFile>,
    session: &Session,
) -> CliResult<(Finished, Written)> {
    let format = output.format;
    let tally = Tally::new(session);
    let make = |target: Target<'_>| {
        let written = session.job.convert(fo_tree, conversion, target);
        // The library passes on what the output says, but only the text of it.
        match tally.take_error() {
            Some(error) => Err(error),
            None => written.map_err(|error| session.error(error)),
        }
    };
    match output.target.file().zip(file) {
        Some((path, file)) if format.has_a_file_per_page() => {
            let mut pages = PageFiles::new(path, file, &job.input, &tally);
            let written = make(Target::Pages(&mut |_, page| pages.add(&page)))?;
            Ok((Finished::Files(pages.staging), written))
        }
        None if format.is_raster() => {
            let mut first = None;
            let written = make(Target::Pages(&mut |_, page| {
                first.get_or_insert(page);
                Ok(())
            }))?;
            if written.pages > 1 {
                return Err(CliError::conversion(format!(
                    "The document has {} pages, but {} output on stdout can hold only one; \
                     write to a file instead",
                    written.pages,
                    format.name()
                )));
            }
            Ok((Finished::Held(first.unwrap_or_default()), written))
        }
        target => {
            let destination = match target {
                Some((path, file)) => {
                    Destination::File(path.to_path_buf(), output::create(path, file)?)
                }
                // Whether PDF may be written at all is known at the end.
                None if format == Format::Pdf && is_held(job) => Destination::Memory,
                None => Destination::Stdout,
            };
            let mut writer = Writer::new(&tally, destination);
            let written = make(Target::Writer(&mut writer))?;
            Ok((writer.finish()?, written))
        }
    }
}

fn is_held(job: &Job) -> bool {
    let pdf = &job.pdf;
    pdf.validate.is_some() || pdf.render_verify.is_some() || pdf.settings.compliance.is_some()
}

/// The files of a document with one for each page
struct PageFiles<'t, 's> {
    path: PathBuf,
    /// The one that was looked at before the conversion
    first: Option<OutputFile>,
    input: &'t Input,
    staging: Staging,
    tally: &'t Tally<'s>,
}

impl<'t, 's> PageFiles<'t, 's> {
    fn new(path: &Path, first: OutputFile, input: &'t Input, tally: &'t Tally<'s>) -> Self {
        Self {
            path: path.to_path_buf(),
            first: Some(first),
            input,
            staging: Staging::default(),
            tally,
        }
    }

    fn add(&mut self, page: &[u8]) -> io::Result<()> {
        let result = self.write(page);
        self.tally.keep(result, io::Error::other)
    }

    fn write(&mut self, page: &[u8]) -> CliResult<()> {
        self.tally.check()?;
        let path = output::page_file_name(&self.path, self.staging.len() + 1);
        let file = match self.first.take() {
            Some(file) => file,
            None => {
                // Only the name of the first page was known before the conversion.
                self.input.refuse_as_output(&path)?;
                output::output_file(&path)?
            }
        };
        self.staging.write(&path, file, page)
    }
}
