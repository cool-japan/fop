//! PDF encryption options.
//!
//! The PDF writer cannot encrypt every document correctly yet. Everything that
//! has to be refused because of that is in [`temporary_limits`]; once the
//! writer is corrected, delete that module and its two calls in this file.

use fop_render::{PdfDocument, PdfPermissions, PdfSecurity};
use std::hash::{DefaultHasher, Hash, Hasher};

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};

/// Encryption algorithms known to the command line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Rc4,
    Aes256,
}

/// The options as given on the command line.
#[derive(Debug)]
pub struct EncryptionOptions {
    pub owner_password: Option<String>,
    pub user_password: Option<String>,
    pub algorithm: Option<String>,
    pub permissions: PdfPermissions,
    /// At least one `--no...` permission option was given.
    pub restricted: bool,
}

/// A checked request to encrypt the output.
#[derive(Debug)]
pub struct Encryption {
    owner_password: String,
    user_password: String,
    algorithm: Algorithm,
    permissions: PdfPermissions,
}

impl EncryptionOptions {
    /// Check the options. `None` means that no encryption was asked for.
    pub fn into_request(self) -> CliResult<Option<Encryption>> {
        let algorithm = match self.algorithm.as_deref() {
            None => None,
            Some("rc4") => Some(Algorithm::Rc4),
            Some("aes256") => Some(Algorithm::Aes256),
            Some(other) => {
                return Err(CliError::usage(format!(
                    "Invalid encryption algorithm: {other} (supported: rc4)"
                )))
            }
        };
        let wanted =
            self.owner_password.is_some() || self.user_password.is_some() || self.restricted;
        if !wanted && algorithm.is_none() {
            return Ok(None);
        }
        let request = Encryption {
            owner_password: self.owner_password.unwrap_or_default(),
            user_password: self.user_password.clone().unwrap_or_default(),
            algorithm: algorithm.unwrap_or(Algorithm::Rc4),
            permissions: self.permissions,
        };
        temporary_limits::check_request(&request)?;
        if !wanted {
            return Err(CliError::usage(
                "--encryption needs an owner password (-o); without one nothing would be encrypted",
            ));
        }
        if self.user_password.as_deref() == Some("") {
            log::warn!("The user password is empty; the PDF will open without a password");
        }
        Ok(Some(request))
    }
}

impl Encryption {
    /// Encrypt the document when it is written.
    pub fn apply(&self, document: &mut PdfDocument) -> CliResult<()> {
        temporary_limits::check_document(document)?;

        let (owner, user) = (&self.owner_password, &self.user_password);
        let security = match self.algorithm {
            Algorithm::Rc4 => PdfSecurity::new(owner, user, self.permissions),
            Algorithm::Aes256 => PdfSecurity::new_aes256(owner, user, self.permissions),
        };

        // The key depends on the file ID, and RC4 must never use one key for
        // two documents, so the ID is derived from the document itself.
        let plain = document
            .to_bytes()
            .or_error(ErrorKind::Conversion, || "Failed to write PDF".to_string())?;
        let mut hasher = DefaultHasher::new();
        plain.hash(&mut hasher);
        let file_id = fop_render::pdf::security::generate_file_id(&format!(
            "fop-{}-{}-{:016x}",
            env!("CARGO_PKG_VERSION"),
            plain.len(),
            hasher.finish()
        ));

        let dictionary = security
            .compute_encryption_dict(&file_id)
            .or_error(ErrorKind::Conversion, || {
                "Failed to encrypt PDF".to_string()
            })?;
        document
            .set_encryption(dictionary, file_id)
            .or_error(ErrorKind::Conversion, || {
                "Failed to encrypt PDF".to_string()
            })
    }
}

/// Requests that would currently give an unreadable or an unprotected file.
mod temporary_limits {
    use super::{Algorithm, Encryption};
    use crate::error::{CliError, CliResult};
    use fop_render::PdfDocument;

    pub fn check_request(request: &Encryption) -> CliResult<()> {
        if request.algorithm == Algorithm::Aes256 {
            return Err(CliError::usage(
                "--encryption aes256 is not supported yet: \
                 PDF readers cannot open the files that it would produce. Use rc4",
            ));
        }
        // Revision 3 of the security handler defines passwords in PDFDocEncoding
        // (ISO 32000-1 algorithm 2, step a), but the writer uses the UTF-8 bytes.
        if !request.owner_password.is_ascii() || !request.user_password.is_ascii() {
            return Err(CliError::usage(
                "PDF passwords with non-ASCII characters are not supported yet: \
                 PDF readers would not accept them",
            ));
        }
        if request.owner_password.is_empty() {
            return Err(CliError::usage(
                "PDF passwords and restrictions are not supported yet without a non-empty owner \
                 password: the file would open without any password and with all permissions. \
                 Add -o <PASSWORD>",
            ));
        }
        Ok(())
    }

    /// Only page contents are encrypted. Readers decrypt everything else too,
    /// and get garbage for the parts that were written as plain text.
    pub fn check_document(document: &mut PdfDocument) -> CliResult<()> {
        let broken: Vec<&str> = [
            (document.outline.is_some(), "bookmarks"),
            (document.xmp_metadata.is_some(), "XMP metadata"),
            (!document.image_xobjects.is_empty(), "images"),
            (document.font_manager.font_count() > 0, "embedded fonts"),
            (
                document
                    .pages
                    .iter()
                    .any(|page| !page.link_annotations.is_empty()),
                "links",
            ),
        ]
        .into_iter()
        .filter_map(|(present, name)| present.then_some(name))
        .collect();
        if !broken.is_empty() {
            return Err(CliError::conversion(format!(
                "Encryption is not supported yet for documents with {}: \
                 they would be damaged in the encrypted file",
                broken.join(", ")
            )));
        }
        if document.info.lang.take().is_some() {
            log::warn!(
                "The document language is left out of the encrypted PDF (not supported yet)"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(owner: Option<&str>, user: Option<&str>, restricted: bool) -> EncryptionOptions {
        EncryptionOptions {
            owner_password: owner.map(str::to_string),
            user_password: user.map(str::to_string),
            algorithm: None,
            permissions: PdfPermissions::default(),
            restricted,
        }
    }

    #[test]
    fn nothing_requested() {
        let request = options(None, None, false).into_request();
        assert!(request.expect("must be accepted").is_none());
    }

    #[test]
    fn an_owner_password_is_enough() {
        let request = options(Some("own"), None, true)
            .into_request()
            .expect("must be accepted")
            .expect("must encrypt");
        assert_eq!(request.owner_password, "own");
        assert_eq!(request.user_password, "");
        assert_eq!(request.algorithm, Algorithm::Rc4);
    }

    #[test]
    fn unprotected_requests_are_refused() {
        for request in [
            options(None, Some("usr"), false),
            options(Some(""), Some("usr"), false),
            options(None, None, true),
        ] {
            let error = request.into_request().expect_err("must be refused");
            assert_eq!(error.kind, ErrorKind::Usage);
            assert!(error.message().contains("owner password"));
        }
    }

    #[test]
    fn non_ascii_passwords_are_refused() {
        for request in [
            options(Some("schlüssel"), None, false),
            options(Some("own"), Some("schlüssel"), false),
        ] {
            let error = request.into_request().expect_err("must be refused");
            assert_eq!(error.kind, ErrorKind::Usage);
            assert!(error.message().contains("non-ASCII"));
        }
    }

    #[test]
    fn algorithms() {
        let with = |algorithm: &str, owner| {
            EncryptionOptions {
                algorithm: Some(algorithm.to_string()),
                ..options(owner, None, false)
            }
            .into_request()
        };
        assert!(with("rc4", Some("o")).expect("must be accepted").is_some());
        for (algorithm, owner, text) in [
            ("aes256", Some("o"), "aes256 is not supported yet"),
            ("aes256", None, "aes256 is not supported yet"),
            ("rc4", None, "owner password"),
            ("des", Some("o"), "Invalid encryption algorithm: des"),
        ] {
            let error = with(algorithm, owner).expect_err("must be refused");
            assert!(error.message().contains(text), "{}", error.message());
        }
    }
}
