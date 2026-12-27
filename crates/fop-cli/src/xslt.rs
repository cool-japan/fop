//! XSLT transformation with the external program `xsltproc`.

use log::{debug, warn};
use std::path::Path;
use std::process::{Command, Stdio};

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};
use crate::job::Location;

/// Transform an XML document and return the resulting XSL-FO document.
pub fn transform(
    xml: &Location,
    stylesheet: &Path,
    parameters: &[(String, String)],
) -> CliResult<Vec<u8>> {
    let mut command = Command::new("xsltproc");
    for (name, value) in parameters {
        debug!("XSLT parameter {name} = {value}");
        command.arg("--stringparam").arg(name).arg(value);
    }
    command.arg(stylesheet);
    match xml {
        Location::Standard => command.arg("-").stdin(Stdio::inherit()),
        Location::File(path) => command.arg(path),
    };

    let output = command.output().or_error(ErrorKind::Conversion, || {
        "Failed to execute xsltproc. Please ensure xsltproc is installed.".to_string()
    })?;
    let messages = String::from_utf8_lossy(&output.stderr);
    let messages = messages.trim();
    if !output.status.success() {
        return Err(CliError::conversion(format!(
            "XSLT transformation failed: {messages}"
        )));
    }
    // <xsl:message> and warnings about the stylesheet
    if !messages.is_empty() {
        warn!("xsltproc: {messages}");
    }
    Ok(output.stdout)
}
