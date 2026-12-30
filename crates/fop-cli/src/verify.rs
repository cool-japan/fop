//! Checks of the generated PDF (`--validate` and `--render-verify`).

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

/// Read a PDF back and rasterize every page. `check` comes before each of them. Without the
/// fonts of the system, only the letters of embedded fonts are drawn.
pub fn render(
    pdf: &[u8],
    dpi: Option<u32>,
    system_fonts: bool,
    check: impl Fn() -> CliResult<()>,
) -> CliResult<usize> {
    let renderer = fop_pdf_renderer::PdfRenderer::from_bytes(pdf)
        .or_error(ErrorKind::Validation, || {
            "Render-verify: the generated PDF cannot be read".to_string()
        })?;
    let renderer = if system_fonts {
        renderer
    } else {
        renderer.without_system_fonts()
    };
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
    }
    Ok(pages)
}
