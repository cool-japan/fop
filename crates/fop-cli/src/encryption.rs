//! PDF encryption options.

use fop_render::pdf::security::EncryptionAlgorithm;
use fop_render::{PdfDocument, PdfPermissions, PdfSecurity};

use crate::error::{CliError, CliResult, ErrorContext, ErrorKind};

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
pub struct Encryption(PdfSecurity);

impl EncryptionOptions {
    /// Check the options. `None` means that no encryption was asked for.
    pub fn into_request(self) -> CliResult<Option<Encryption>> {
        let algorithm = match self.algorithm.as_deref() {
            None => None,
            Some("rc4") => Some(EncryptionAlgorithm::Rc4128),
            Some("aes128") => Some(EncryptionAlgorithm::Aes128),
            Some("aes256") => Some(EncryptionAlgorithm::Aes256),
            Some(other) => {
                return Err(CliError::usage(format!(
                    "Invalid encryption algorithm: {other} (supported: aes256, aes128, rc4)"
                )))
            }
        };
        let given = algorithm.is_some()
            || self.owner_password.is_some()
            || self.user_password.is_some()
            || self.restricted;
        if !given {
            return Ok(None);
        }
        let owner = self.owner_password.unwrap_or_default();
        let user = self.user_password.as_deref().unwrap_or_default();
        if owner.is_empty() && user.is_empty() && !self.restricted {
            return Err(CliError::usage(
                "Encryption without a password (-u, -o) or a restriction such as --noprint \
                 would protect nothing",
            ));
        }
        if self.user_password.as_deref() == Some("") {
            log::warn!("The user password is empty; the PDF will open without a password");
        }
        let algorithm = algorithm.unwrap_or_default();
        if algorithm == EncryptionAlgorithm::Rc4128 {
            log::warn!("RC4 encryption can be broken; use it only for PDF readers without AES");
        }
        let security = PdfSecurity::with_algorithm(&owner, user, self.permissions, algorithm);
        // Not every password is possible with every algorithm.
        if let Err(error) = security.check_passwords() {
            return Err(CliError::usage(format!("Encryption: {error}")));
        }
        Ok(Some(Encryption(security)))
    }
}

impl Encryption {
    /// Encrypt the document when it is written.
    pub fn apply(&self, document: &mut PdfDocument) -> CliResult<()> {
        document
            .encrypt(self.0.clone())
            .or_error(ErrorKind::Conversion, || {
                "Failed to encrypt PDF".to_string()
            })
    }

    /// The first PDF version that has the algorithm
    pub fn required_version(&self) -> String {
        let (major, minor) = self.0.algorithm.required_version();
        format!("{major}.{minor}")
    }

    /// The password that opens the document, which may be empty.
    pub fn user_password(&self) -> &str {
        &self.0.user_password
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(
        owner: Option<&str>,
        user: Option<&str>,
        algorithm: Option<&str>,
        restricted: bool,
    ) -> CliResult<Option<Encryption>> {
        EncryptionOptions {
            owner_password: owner.map(str::to_string),
            user_password: user.map(str::to_string),
            algorithm: algorithm.map(str::to_string),
            permissions: PdfPermissions {
                allow_print: !restricted,
                ..PdfPermissions::default()
            },
            restricted,
        }
        .into_request()
    }

    #[test]
    fn nothing_requested() {
        let request = request(None, None, None, false);
        assert!(request.expect("must be accepted").is_none());
    }

    #[test]
    fn each_kind_of_protection_is_enough() {
        for (owner, user, restricted) in [
            (Some("own"), None, true),
            (Some("own"), None, false),
            (None, Some("usr"), false),
            (Some(""), Some("usr"), false),
            (None, None, true),
        ] {
            let Encryption(security) = request(owner, user, None, restricted)
                .expect("must be accepted")
                .expect("must encrypt");
            assert_eq!(security.owner_password, owner.unwrap_or_default());
            assert_eq!(security.user_password, user.unwrap_or_default());
            assert_eq!(security.permissions.allow_print, !restricted);
            assert_eq!(security.algorithm, EncryptionAlgorithm::Aes256);
        }
    }

    #[test]
    fn requests_that_protect_nothing_are_refused() {
        for (owner, user, algorithm) in [
            (None, None, Some("aes256")),
            (Some(""), None, None),
            (None, Some(""), None),
        ] {
            let error = request(owner, user, algorithm, false).expect_err("must be refused");
            assert_eq!(error.kind, ErrorKind::Usage);
            assert!(error.message().contains("would protect nothing"));
        }
    }

    #[test]
    fn algorithms() {
        for (name, algorithm) in [
            ("rc4", EncryptionAlgorithm::Rc4128),
            ("aes128", EncryptionAlgorithm::Aes128),
            ("aes256", EncryptionAlgorithm::Aes256),
        ] {
            let Encryption(security) = request(Some("o"), None, Some(name), false)
                .expect("must be accepted")
                .expect("must encrypt");
            assert_eq!(security.algorithm, algorithm);
        }
        let error = request(Some("o"), None, Some("des"), false).expect_err("must be refused");
        assert!(error.message().contains("algorithm: des"));
    }

    /// Revisions 3 and 4 have passwords in PDFDocEncoding (ISO 32000-1, algorithm 2,
    /// step a), revision 6 in UTF-8 after SASLprep (ISO 32000-2, 7.6.4.3.3).
    #[test]
    fn passwords_that_an_algorithm_cannot_represent() {
        for (password, algorithm, possible) in [
            ("schlüssel", "rc4", true),
            ("schlüssel", "aes128", true),
            ("パスワード", "aes128", false),
            ("パスワード", "aes256", true),
            ("a\u{7}b", "aes256", false),
        ] {
            let result = request(None, Some(password), Some(algorithm), false);
            assert_eq!(result.is_ok(), possible, "{password:?} {algorithm}");
            if let Err(error) = result {
                assert_eq!(error.kind, ErrorKind::Usage);
                assert!(error.message().contains("the password has characters"));
            }
        }
    }
}
