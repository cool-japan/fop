//! What a caller can ask of the output, and what becomes of it together with the
//! configuration file

use crate::configuration::{Configuration, PdfConfiguration};
use crate::error::Error;
use crate::events;
use crate::Format;
use fop_context::{Event, Severity};
use fop_render::{
    EncryptionAlgorithm, PdfALevel, PdfCompliance, PdfPermissions, PdfSecurity, TransparentImages,
};
use std::fmt;
use std::time::SystemTime;

/// The resolution of PNG and JPEG output in dots per inch, unless another one is given
pub const DEFAULT_RESOLUTION: u32 = 96;

/// The greatest resolution of PNG and JPEG output
pub const MAX_RESOLUTION: u32 = 10_000;

/// The quality of JPEG output, unless another one is given
pub const DEFAULT_JPEG_QUALITY: u8 = 85;

/// The format of the output, with its options
#[derive(Debug, Clone, PartialEq)]
pub enum OutputOptions {
    /// PDF
    Pdf(PdfOptions),
    /// PostScript
    PostScript,
    /// SVG
    Svg,
    /// PNG
    Png(PngOptions),
    /// JPEG
    Jpeg(JpegOptions),
    /// Plain text
    Text,
}

impl OutputOptions {
    /// A format with nothing but defaults
    #[must_use]
    pub fn new(format: Format) -> Self {
        match format {
            Format::Pdf => Self::Pdf(PdfOptions::default()),
            Format::PostScript => Self::PostScript,
            Format::Svg => Self::Svg,
            Format::Png => Self::Png(PngOptions::default()),
            Format::Jpeg => Self::Jpeg(JpegOptions::default()),
            Format::Text => Self::Text,
        }
    }

    /// The format
    #[must_use]
    pub fn format(&self) -> Format {
        match self {
            Self::Pdf(_) => Format::Pdf,
            Self::PostScript => Format::PostScript,
            Self::Svg => Format::Svg,
            Self::Png(_) => Format::Png,
            Self::Jpeg(_) => Format::Jpeg,
            Self::Text => Format::Text,
        }
    }
}

impl From<Format> for OutputOptions {
    fn from(format: Format) -> Self {
        Self::new(format)
    }
}

impl From<PdfOptions> for OutputOptions {
    fn from(options: PdfOptions) -> Self {
        Self::Pdf(options)
    }
}

impl From<PngOptions> for OutputOptions {
    fn from(options: PngOptions) -> Self {
        Self::Png(options)
    }
}

impl From<JpegOptions> for OutputOptions {
    fn from(options: JpegOptions) -> Self {
        Self::Jpeg(options)
    }
}

/// How PNG is written
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PngOptions {
    /// Dots per inch, from 1 to [`MAX_RESOLUTION`]. `None` takes that of the configuration
    /// file, or [`DEFAULT_RESOLUTION`].
    pub resolution: Option<u32>,
}

/// How JPEG is written
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JpegOptions {
    /// See [`PngOptions::resolution`]
    pub resolution: Option<u32>,
    /// From 1 to 100; `None` is [`DEFAULT_JPEG_QUALITY`].
    pub quality: Option<u8>,
}

/// A version of PDF
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PdfVersion {
    /// 1.4
    V1_4,
    /// 1.5
    V1_5,
    /// 1.6
    V1_6,
    /// 1.7
    V1_7,
}

impl PdfVersion {
    /// All versions that can be written
    pub const ALL: [Self; 4] = [Self::V1_4, Self::V1_5, Self::V1_6, Self::V1_7];

    /// Such as `1.4`
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::V1_4 => "1.4",
            Self::V1_5 => "1.5",
            Self::V1_6 => "1.6",
            Self::V1_7 => "1.7",
        }
    }

    /// The version with this [name](Self::name)
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|version| version.name() == name)
    }

    /// The version that a level of PDF/A is based on
    fn of(level: PdfALevel) -> Self {
        match level.pdf_version() {
            (1, 4) => Self::V1_4,
            _ => Self::V1_7,
        }
    }
}

impl fmt::Display for PdfVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// What a PDF file says about itself. What the document says in its own metadata wins, and
/// an event tells about it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DocumentInformation {
    /// The title
    pub title: Option<String>,
    /// The author
    pub author: Option<String>,
    /// The subject
    pub subject: Option<String>,
    /// The keywords, as one text
    pub keywords: Option<String>,
}

/// Passwords and restrictions of a PDF file. The default does not encrypt it.
#[derive(Clone, PartialEq, Eq, Default)]
pub struct EncryptionOptions {
    /// This password gives full access.
    pub owner_password: Option<String>,
    /// This password is needed to open the file.
    pub user_password: Option<String>,
    /// `None` is AES with 256 bits.
    pub algorithm: Option<EncryptionAlgorithm>,
    /// What a reader without the password of the owner may do
    pub permissions: PdfPermissions,
}

/// Without the passwords
impl fmt::Debug for EncryptionOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptionOptions")
            .field("has_owner_password", &self.owner_password.is_some())
            .field("has_user_password", &self.user_password.is_some())
            .field("algorithm", &self.algorithm)
            .field("permissions", &self.permissions)
            .finish()
    }
}

/// How PDF is written. `None` takes what the configuration file says, or the default.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PdfOptions {
    /// The version; without one it is 1.4, or what PDF/A, PDF/UA or the encryption needs.
    pub version: Option<PdfVersion>,
    /// Title, author and so on
    pub information: DocumentInformation,
    /// The time that the file is made at, which is its creation date unless the document
    /// has one. `None` is that of the environment variable `SOURCE_DATE_EPOCH`, or else the
    /// current time; `wasm32-unknown-unknown` has neither. With the same time, document and
    /// fonts, a file that is not encrypted is the same.
    pub produced_at: Option<SystemTime>,
    /// The profile of PDF/A that the file has to conform to
    pub pdfa: Option<PdfALevel>,
    /// Whether the file has to conform to PDF/UA-1
    pub is_ua: bool,
    /// Whether the file is tagged, also without PDF/UA and the levels A of PDF/A
    pub is_tagged: bool,
    /// What becomes of pictures with transparent parts in PDF/A-1; an error with any other
    /// output
    pub transparent_images: Option<TransparentImages>,
    /// Passwords and restrictions
    pub encryption: EncryptionOptions,
    /// Whether page contents and fonts are compressed, which is the default
    pub compress: Option<bool>,
    /// The number of threads, of which two are used at most: 1 is the same as `None`, and 0
    /// is one for each processor.
    pub threads: Option<usize>,
}

/// Where a setting comes from
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SettingOrigin {
    /// The options of the caller
    Options,
    /// The configuration file
    Configuration,
}

impl fmt::Display for SettingOrigin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Options => Ok(()),
            Self::Configuration => f.write_str(" in the configuration file"),
        }
    }
}

/// Options for PDF that exclude each other or make no sense
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum PdfOptionError {
    /// The level of PDF/A needs another version of PDF.
    #[error("{}{origin} requires PDF version {needed} ({} §6.1.2)", .level.name(), .level.standard())]
    PdfaVersion {
        /// The level
        level: PdfALevel,
        /// The version that it needs
        needed: PdfVersion,
        /// Who has asked for the level
        origin: SettingOrigin,
    },
    /// PDF/UA needs another version of PDF.
    #[error("PDF/UA-1{origin} requires PDF version 1.7, on which ISO 14289-1 is based")]
    UaVersion {
        /// Who has asked for PDF/UA
        origin: SettingOrigin,
    },
    /// There is a setting for the lack of transparency, but the file can have transparency.
    #[error(
        "the option for transparent pictures is for PDF/A-1a and PDF/A-1b only, which have no \
         transparency"
    )]
    Transparency,
    /// PDF/A must not be encrypted.
    #[error("{}{origin} cannot be encrypted ({} §6.1.3)", .level.name(), .level.standard())]
    PdfaEncryption {
        /// The level
        level: PdfALevel,
        /// Who has asked for the level
        origin: SettingOrigin,
    },
    /// There is an algorithm, but neither a password nor a restriction.
    #[error("encryption without a password or a restriction would protect nothing")]
    NoProtection,
    /// The algorithm cannot represent a password.
    #[error("encryption: {0}")]
    Password(String),
}

impl From<PdfOptionError> for Error {
    fn from(error: PdfOptionError) -> Self {
        Self::options(error.to_string())
    }
}

/// The options and the configuration together, checked
#[derive(Debug, Clone)]
pub struct PdfSettings {
    /// The version, unless it is that of the other settings
    pub version: Option<PdfVersion>,
    /// Where the version comes from
    pub version_origin: SettingOrigin,
    /// Title, author and so on
    pub information: DocumentInformation,
    /// The time that the file is made at
    pub produced_at: Option<SystemTime>,
    /// What the file has to conform to
    pub compliance: Option<PdfCompliance>,
    /// Whether the file is tagged in any case
    pub is_tagged: bool,
    /// What becomes of pictures with transparent parts in PDF/A-1
    pub transparent_images: TransparentImages,
    /// The encryption
    pub encryption: Option<PdfSecurity>,
    /// Whether page contents and fonts are compressed
    pub compress: bool,
    /// The number of threads; 0 is one for each processor
    pub threads: usize,
    /// What the user should know about the settings
    pub notes: Vec<Event>,
}

impl PdfSettings {
    /// Puts options and configuration together. What an option says wins, but restrictions
    /// add up.
    ///
    /// # Errors
    ///
    /// See [`PdfOptionError`].
    pub fn new(
        options: &PdfOptions,
        configuration: &Configuration,
    ) -> Result<Self, PdfOptionError> {
        let configured = &configuration.pdf;
        let version = match options.version {
            None if options.pdfa.is_none() => configured.version,
            // PDF/A in the options has a version of its own.
            version => version,
        };
        let origin_of = |is_option| match is_option {
            true => SettingOrigin::Options,
            false => SettingOrigin::Configuration,
        };
        let pdfa = options.pdfa.or(configured.pdfa);
        let origin = origin_of(options.pdfa.is_some());
        if let Some(level) = pdfa {
            let needed = PdfVersion::of(level);
            if version.is_some_and(|version| version != needed) {
                return Err(PdfOptionError::PdfaVersion {
                    level,
                    needed,
                    origin,
                });
            }
        }
        let is_ua = options.is_ua || configured.is_ua;
        if is_ua && pdfa.is_none() && version.is_some_and(|v| v != PdfVersion::V1_7) {
            let origin = origin_of(options.is_ua);
            return Err(PdfOptionError::UaVersion { origin });
        }
        // Only part 1 does not have transparency.
        let is_part_1 = pdfa.is_some_and(|level| level.part() == 1);
        if options.transparent_images.is_some() && !is_part_1 {
            return Err(PdfOptionError::Transparency);
        }
        let mut notes = Vec::new();
        let encryption = encryption(&options.encryption, configured, &mut notes)?;
        if let Some(level) = pdfa.filter(|_| encryption.is_some()) {
            return Err(PdfOptionError::PdfaEncryption { level, origin });
        }
        Ok(Self {
            version,
            version_origin: origin_of(options.version.is_some()),
            information: options.information.clone(),
            produced_at: options.produced_at,
            compliance: Some(PdfCompliance::new(pdfa, is_ua))
                .filter(|mode| *mode != PdfCompliance::Standard),
            is_tagged: options.is_tagged || configuration.is_accessible,
            transparent_images: options.transparent_images.unwrap_or_default(),
            encryption,
            compress: options.compress.or(configured.compress).unwrap_or(true),
            threads: options.threads.unwrap_or(1),
            notes,
        })
    }
}

/// `None` if no encryption was asked for
fn encryption(
    options: &EncryptionOptions,
    configured: &PdfConfiguration,
    notes: &mut Vec<Event>,
) -> Result<Option<PdfSecurity>, PdfOptionError> {
    let configured = &configured.encryption;
    let algorithm = options.algorithm.or(configured.algorithm);
    let given = |option: &Option<String>, other: &Option<String>| -> Option<String> {
        option.as_ref().or(other.as_ref()).cloned()
    };
    let owner = given(&options.owner_password, &configured.owner_password);
    let user = given(&options.user_password, &configured.user_password);
    let permissions = common(options.permissions, configured.permissions);
    let is_restricted = permissions != PdfPermissions::default();
    if algorithm.is_none() && owner.is_none() && user.is_none() && !is_restricted {
        return Ok(None);
    }
    let is_empty = |password: &Option<String>| password.as_deref().unwrap_or_default().is_empty();
    if is_empty(&owner) && is_empty(&user) && !is_restricted {
        return Err(PdfOptionError::NoProtection);
    }
    let mut note = |id, text: &str| notes.push(Event::new(id, Severity::Warning, text.to_string()));
    if user.as_deref() == Some("") {
        note(
            events::EMPTY_USER_PASSWORD,
            "The user password is empty; the PDF will open without a password",
        );
    }
    let algorithm = algorithm.unwrap_or_default();
    if algorithm == EncryptionAlgorithm::Rc4128 {
        note(
            events::WEAK_ENCRYPTION,
            "RC4 encryption can be broken; use it only for PDF readers without AES",
        );
    }
    let owner = owner.unwrap_or_default();
    let user = user.unwrap_or_default();
    let security = PdfSecurity::with_algorithm(&owner, &user, permissions, algorithm);
    // Not every password is possible with every algorithm.
    let checked = security.check_passwords();
    checked.map_err(|error| PdfOptionError::Password(error.to_string()))?;
    for password in security.shortened_passwords() {
        let message = format!(
            "Only the first {} bytes of the {password} password count",
            algorithm.password_length()
        );
        let event = Event::new(events::PASSWORD_SHORTENED, Severity::Warning, message);
        notes.push(event.with_param("password", password));
    }
    if security.has_useless_restrictions() {
        notes.push(Event::new(
            events::USELESS_RESTRICTIONS,
            Severity::Warning,
            "The owner password is the user password, so whoever opens the document has all \
             permissions",
        ));
    }
    Ok(Some(security))
}

/// What both allow
fn common(a: PdfPermissions, b: PdfPermissions) -> PdfPermissions {
    PdfPermissions {
        allow_print: a.allow_print && b.allow_print,
        allow_modify: a.allow_modify && b.allow_modify,
        allow_copy: a.allow_copy && b.allow_copy,
        allow_annotations: a.allow_annotations && b.allow_annotations,
        allow_fill_forms: a.allow_fill_forms && b.allow_fill_forms,
        allow_accessibility: a.allow_accessibility && b.allow_accessibility,
        allow_assemble: a.allow_assemble && b.allow_assemble,
        allow_print_high_quality: a.allow_print_high_quality && b.allow_print_high_quality,
    }
}

/// The format of the output with everything that is settled about it
#[derive(Debug, Clone)]
pub enum Settings {
    /// PDF
    Pdf(Box<PdfSettings>),
    /// PostScript
    PostScript,
    /// SVG
    Svg,
    /// PNG
    Png {
        /// Dots per inch
        resolution: u32,
    },
    /// JPEG
    Jpeg {
        /// Dots per inch
        resolution: u32,
        /// From 1 to 100
        quality: u8,
    },
    /// Plain text
    Text,
}

impl Settings {
    /// Puts options and configuration together.
    ///
    /// # Errors
    ///
    /// [`ErrorKind::Options`](crate::ErrorKind::Options)
    pub fn new(options: &OutputOptions, configuration: &Configuration) -> crate::Result<Self> {
        let resolution = |given: Option<u32>| {
            let configured = given.or(configuration.target_resolution);
            configured.unwrap_or(DEFAULT_RESOLUTION)
        };
        let settings = match options {
            OutputOptions::Pdf(options) => {
                Self::Pdf(Box::new(PdfSettings::new(options, configuration)?))
            }
            OutputOptions::PostScript => Self::PostScript,
            OutputOptions::Svg => Self::Svg,
            OutputOptions::Png(options) => Self::Png {
                resolution: resolution(options.resolution),
            },
            OutputOptions::Jpeg(options) => Self::Jpeg {
                resolution: resolution(options.resolution),
                quality: options.quality.unwrap_or(DEFAULT_JPEG_QUALITY),
            },
            OutputOptions::Text => Self::Text,
        };
        settings.check()?;
        Ok(settings)
    }

    /// Settings can also be made by hand.
    pub(crate) fn check(&self) -> crate::Result<()> {
        let (resolution, quality) = match *self {
            Self::Png { resolution } => (resolution, DEFAULT_JPEG_QUALITY),
            Self::Jpeg {
                resolution,
                quality,
            } => (resolution, quality),
            _ => return Ok(()),
        };
        let message = if !(1..=MAX_RESOLUTION).contains(&resolution) {
            format!("the resolution {resolution} is not from 1 to {MAX_RESOLUTION}")
        } else if !(1..=100).contains(&quality) {
            format!("the JPEG quality {quality} is not from 1 to 100")
        } else {
            return Ok(());
        };
        Err(Error::options(message))
    }

    /// The format
    #[must_use]
    pub fn format(&self) -> Format {
        match self {
            Self::Pdf(_) => Format::Pdf,
            Self::PostScript => Format::PostScript,
            Self::Svg => Format::Svg,
            Self::Png { .. } => Format::Png,
            Self::Jpeg { .. } => Format::Jpeg,
            Self::Text => Format::Text,
        }
    }
}

#[cfg(test)]
mod tests;
