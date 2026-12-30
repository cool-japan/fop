use super::*;
use std::sync::Arc;

fn encrypt(options: EncryptionOptions) -> Result<Option<PdfSecurity>, PdfOptionError> {
    let options = PdfOptions {
        encryption: options,
        ..PdfOptions::default()
    };
    PdfSettings::new(&options, &Configuration::default()).map(|settings| settings.encryption)
}

fn request(
    owner: Option<&str>,
    user: Option<&str>,
    algorithm: Option<EncryptionAlgorithm>,
    is_restricted: bool,
) -> Result<Option<PdfSecurity>, PdfOptionError> {
    encrypt(EncryptionOptions {
        owner_password: owner.map(str::to_string),
        user_password: user.map(str::to_string),
        algorithm,
        permissions: PdfPermissions {
            allow_print: !is_restricted,
            ..PdfPermissions::default()
        },
    })
}

#[test]
fn nothing_requested() {
    let request = request(None, None, None, false);
    assert!(request.expect("must be accepted").is_none());
}

#[test]
fn each_kind_of_protection_is_enough() {
    for (owner, user, is_restricted) in [
        (Some("own"), None, true),
        (Some("own"), None, false),
        (None, Some("usr"), false),
        (Some(""), Some("usr"), false),
        (None, None, true),
    ] {
        let security = request(owner, user, None, is_restricted)
            .expect("must be accepted")
            .expect("must encrypt");
        assert_eq!(security.owner_password, owner.unwrap_or_default());
        assert_eq!(security.user_password, user.unwrap_or_default());
        assert_eq!(security.permissions.allow_print, !is_restricted);
        assert_eq!(security.algorithm, EncryptionAlgorithm::Aes256);
    }
}

#[test]
fn requests_that_protect_nothing_are_refused() {
    for (owner, user, algorithm) in [
        (None, None, Some(EncryptionAlgorithm::Aes256)),
        (Some(""), None, None),
        (None, Some(""), None),
    ] {
        let error = request(owner, user, algorithm, false).expect_err("must be refused");
        assert_eq!(error, PdfOptionError::NoProtection);
        assert!(error.to_string().contains("would protect nothing"));
    }
}

#[test]
fn algorithms() {
    for algorithm in [
        EncryptionAlgorithm::Rc4128,
        EncryptionAlgorithm::Aes128,
        EncryptionAlgorithm::Aes256,
    ] {
        let security = request(Some("o"), None, Some(algorithm), false)
            .expect("must be accepted")
            .expect("must encrypt");
        assert_eq!(security.algorithm, algorithm);
    }
}

/// Revisions 3 and 4 have passwords in PDFDocEncoding (ISO 32000-1, algorithm 2, step a),
/// revision 6 in UTF-8 after SASLprep (ISO 32000-2, 7.6.4.3.3).
#[test]
fn passwords_that_an_algorithm_cannot_represent() {
    use EncryptionAlgorithm::{Aes128, Aes256, Rc4128};
    for (password, algorithm, is_possible) in [
        ("schlüssel", Rc4128, true),
        ("schlüssel", Aes128, true),
        ("パスワード", Aes128, false),
        ("パスワード", Aes256, true),
        ("a\u{7}b", Aes256, false),
    ] {
        let result = request(None, Some(password), Some(algorithm), false);
        assert_eq!(result.is_ok(), is_possible, "{password:?} {algorithm:?}");
        if let Err(error) = result {
            assert!(matches!(error, PdfOptionError::Password(_)));
            assert!(error.to_string().contains("the password has characters"));
        }
    }
}

#[test]
fn passwords_are_not_in_debug_output() {
    let options = EncryptionOptions {
        owner_password: Some("hidden".into()),
        ..EncryptionOptions::default()
    };
    let text = format!("{options:?}");
    assert!(!text.contains("hidden") && text.contains("has_owner_password: true"));
}

/// ISO 19005-1 is based on PDF 1.4, ISO 19005-2 and ISO 14289-1 on PDF 1.7.
#[test]
fn versions_that_a_standard_needs() {
    for (pdfa, is_ua, version, is_possible) in [
        (Some(PdfALevel::A1b), false, PdfVersion::V1_4, true),
        (Some(PdfALevel::A1b), false, PdfVersion::V1_7, false),
        (Some(PdfALevel::A2b), false, PdfVersion::V1_7, true),
        (Some(PdfALevel::A2b), false, PdfVersion::V1_4, false),
        (None, true, PdfVersion::V1_7, true),
        (None, true, PdfVersion::V1_6, false),
        (None, false, PdfVersion::V1_5, true),
    ] {
        let options = PdfOptions {
            pdfa,
            is_ua,
            version: Some(version),
            ..PdfOptions::default()
        };
        let result = PdfSettings::new(&options, &Configuration::default());
        assert_eq!(result.is_ok(), is_possible, "{pdfa:?} {is_ua} {version}");
    }
}

/// What both restrict adds up, and otherwise the option wins.
#[test]
fn options_and_configuration() {
    let mut configuration = Configuration {
        target_resolution: Some(200),
        ..Configuration::default()
    };
    configuration.pdf.encryption = EncryptionOptions {
        owner_password: Some("file".into()),
        algorithm: Some(EncryptionAlgorithm::Aes128),
        permissions: PdfPermissions {
            allow_copy: false,
            ..PdfPermissions::default()
        },
        ..EncryptionOptions::default()
    };
    let options = PdfOptions {
        encryption: EncryptionOptions {
            owner_password: Some("option".into()),
            permissions: PdfPermissions {
                allow_print: false,
                ..PdfPermissions::default()
            },
            ..EncryptionOptions::default()
        },
        ..PdfOptions::default()
    };
    let settings = PdfSettings::new(&options, &configuration).expect("test: settings");
    let security = settings.encryption.expect("test: encrypted");
    assert_eq!(security.owner_password, "option");
    assert_eq!(security.algorithm, EncryptionAlgorithm::Aes128);
    let permissions = security.permissions;
    assert!(!permissions.allow_print && !permissions.allow_copy && permissions.allow_modify);

    for (given, expected) in [(None, 200), (Some(72), 72)] {
        let options = PngOptions { resolution: given }.into();
        let settings = Settings::new(&options, &configuration).expect("test: settings");
        assert!(matches!(settings, Settings::Png { resolution } if resolution == expected));
    }
    for resolution in [0, MAX_RESOLUTION + 1] {
        let options = PngOptions {
            resolution: Some(resolution),
        };
        let error = Settings::new(&options.into(), &configuration).expect_err("test: refused");
        assert_eq!(error.kind(), crate::ErrorKind::Options);
    }
}

/// `Settings` are public, and a `Job` takes them as they are.
#[test]
fn settings_made_by_hand_are_checked() {
    let job = |settings| {
        let configuration = Arc::new(Configuration::default());
        crate::Job::new(&crate::Context::new(), configuration, Some(settings)).map(|_| ())
    };
    let jpeg = |resolution, quality| Settings::Jpeg {
        resolution,
        quality,
    };
    for settings in [
        Settings::Png { resolution: 0 },
        Settings::Png { resolution: 10_001 },
        jpeg(0, 85),
        jpeg(96, 0),
        jpeg(96, 101),
    ] {
        let error = job(settings.clone()).expect_err("test: refused");
        assert_eq!(error.kind(), crate::ErrorKind::Options, "{settings:?}");
    }
    for settings in [Settings::Png { resolution: 10_000 }, jpeg(1, 100)] {
        assert!(job(settings).is_ok());
    }
}
