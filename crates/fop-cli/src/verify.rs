//! Checks of the generated PDF (`--validate` and `--render-verify`).

use fop_context::{Event, EventId, Severity};
use fop_render::{PdfCompliance, PdfValidator, ValidationResult};
use log::info;

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::report::ValidationReport;

/// Resolution of the test rendering if `--dpi` is not given.
const DEFAULT_DPI: u32 = 72;

/// Check a PDF, which the password opens if it is encrypted. With `strict`, warnings
/// are failures. `mode` is what it has to conform to.
pub fn validate(
    pdf: &[u8],
    strict: bool,
    password: &str,
    mode: PdfCompliance,
) -> (ValidationReport, CliResult<()>) {
    let validator = if strict {
        PdfValidator::new_strict()
    } else {
        PdfValidator::new()
    }
    .with_password(password);
    let validator = match mode.pdfa() {
        Some(level) => validator.with_pdfa(level),
        None => validator,
    };
    let validator = if mode.requires_pdfua() {
        validator.with_pdfua()
    } else {
        validator
    };
    let result = validator.validate_pdf(pdf);
    let failed = result.has_errors() || (strict && !result.is_ok());
    let (status, issues) = match result {
        ValidationResult::Valid => ("valid", Vec::new()),
        ValidationResult::Warning(issues) => ("warning", issues),
        ValidationResult::Error(issues) => ("error", issues),
    };
    let outcome = if failed {
        Err(CliError::validation(format!(
            "PDF validation failed: {}",
            issues.join("; ")
        )))
    } else {
        Ok(())
    };
    (ValidationReport { status, issues }, outcome)
}

/// Something of the PDF that the test rendering does not show. The parameter `what` says it,
/// and `page` where it is first.
const NOT_CHECKED: EventId = EventId::new("verify.not-checked");

/// What the test rendering has shown
pub struct Rendering {
    pub pages: usize,
    /// How many different things of the PDF were not drawn, or not as they are
    pub gaps: usize,
}

/// Something that is not drawn
struct Gap {
    what: String,
    /// The first page, from 1 up; `None` for the file as a whole
    first: Option<usize>,
    pages: usize,
}

/// Read a PDF back and rasterize every page, before each of which `check` is called. What
/// cannot be drawn is not checked, and becomes one event however many pages have it. Without the
/// fonts of the system, only the letters of embedded fonts are drawn.
pub fn render(
    pdf: &[u8],
    dpi: Option<u32>,
    system_fonts: bool,
    check: impl Fn() -> CliResult<()>,
    report: impl Fn(Event) -> CliResult<()>,
) -> CliResult<Rendering> {
    let renderer = fop_pdf_renderer::PdfRenderer::from_bytes(pdf)
        .or_error(ErrorKind::Validation, || {
            "Render-verify: the generated PDF cannot be read".to_string()
        })?;
    let renderer = if system_fonts {
        renderer
    } else {
        renderer.without_system_fonts()
    };
    let mut gaps: Vec<Gap> = Vec::new();
    for problem in renderer.diagnostics() {
        gaps.push(Gap {
            what: format!("{}: {}", problem.kind, problem.message),
            first: None,
            pages: 0,
        });
    }
    let pages = renderer.page_count();
    for page in 0..pages {
        check()?;
        let image = renderer
            .render_page(page, dpi.unwrap_or(DEFAULT_DPI) as f32)
            .or_error(ErrorKind::Validation, || {
                format!("Render-verify: page {} cannot be rendered", page + 1)
            })?;
        info!(
            "Render-verify: page {}: {}x{} px",
            page + 1,
            image.width,
            image.height
        );
        for problem in &image.diagnostics {
            // Without the count, which is another one on each page
            let what = format!("{}: {}", problem.kind, problem.message);
            match gaps.iter_mut().find(|gap| gap.what == what) {
                Some(gap) => gap.pages += 1,
                None => gaps.push(Gap {
                    what,
                    first: Some(page + 1),
                    pages: 1,
                }),
            }
        }
    }
    for gap in &gaps {
        report(gap.event())?;
    }
    Ok(Rendering {
        pages,
        gaps: gaps.len(),
    })
}

impl Gap {
    fn event(&self) -> Event {
        let place = match (self.first, self.pages) {
            (None, _) => String::new(),
            (Some(page), 1) => format!(" on page {page}"),
            (Some(page), pages) => format!(" on {pages} pages, first on page {page}"),
        };
        let message = format!(
            "Render-verify: a part of the PDF{place} was not checked ({})",
            self.what
        );
        let event = Event::new(NOT_CHECKED, Severity::Warning, message);
        let event = event.with_param("what", self.what.as_str());
        match self.first {
            Some(page) => event.with_param("page", page.to_string()),
            None => event,
        }
    }
}
