use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// An output format
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    /// PDF, one file for all pages
    Pdf,
    /// PostScript, one file for all pages
    PostScript,
    /// SVG, one image for each page
    Svg,
    /// PNG, one picture for each page
    Png,
    /// JPEG, one picture for each page
    Jpeg,
    /// Plain text in UTF-8, one file for all pages
    Text,
}

impl Format {
    /// All formats
    pub const ALL: [Self; 6] = [
        Self::Pdf,
        Self::PostScript,
        Self::Svg,
        Self::Png,
        Self::Jpeg,
        Self::Text,
    ];

    /// The name for people
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::PostScript => "PostScript",
            Self::Svg => "SVG",
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Text => "text",
        }
    }

    /// The name for programs, which [`Self::from_name`] reads
    #[must_use]
    pub const fn keyword(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::PostScript => "ps",
            Self::Svg => "svg",
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Text => "text",
        }
    }

    /// The format with this [keyword](Self::keyword)
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|format| format.keyword() == name)
    }

    /// The MIME type
    #[must_use]
    pub const fn mime_type(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            Self::PostScript => "application/postscript",
            Self::Svg => "image/svg+xml",
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Text => "text/plain",
        }
    }

    /// The format with this MIME type, in capital or small letters
    #[must_use]
    pub fn from_mime_type(mime_type: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|format| format.mime_type().eq_ignore_ascii_case(mime_type))
    }

    /// The format that files with this extension usually have
    ///
    /// ```
    /// use fop::Format;
    ///
    /// assert_eq!(Format::from_extension("JPG"), Some(Format::Jpeg));
    /// assert_eq!(Format::from_extension("rtf"), None);
    /// ```
    #[must_use]
    pub fn from_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "pdf" => Some(Self::Pdf),
            "ps" => Some(Self::PostScript),
            "svg" => Some(Self::Svg),
            "png" => Some(Self::Png),
            "jpg" | "jpeg" => Some(Self::Jpeg),
            "txt" => Some(Self::Text),
            _ => None,
        }
    }

    /// Whether it consists of pixels
    #[must_use]
    pub const fn is_raster(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg)
    }

    /// Whether each page becomes a file of its own, see [`page_file_name`]
    #[must_use]
    pub const fn has_a_file_per_page(self) -> bool {
        matches!(self, Self::Png | Self::Jpeg | Self::Svg)
    }
}

/// The name for a page of a document with a file for each page: the first page gets the
/// requested name, and page 2 of `out.png` is `out-page2.png`.
///
/// ```
/// use std::path::Path;
///
/// let name = fop::page_file_name(Path::new("a/out.png"), 12);
/// assert_eq!(name, Path::new("a/out-page12.png"));
/// ```
#[must_use]
pub fn page_file_name(requested: &Path, page: usize) -> PathBuf {
    if page == 1 {
        return requested.to_path_buf();
    }
    let mut name = requested
        .file_stem()
        .map(OsString::from)
        .unwrap_or_default();
    name.push(format!("-page{page}"));
    if let Some(extension) = requested.extension() {
        name.push(".");
        name.push(extension);
    }
    requested.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_lead_back_to_the_format() {
        for format in Format::ALL {
            assert_eq!(Format::from_name(format.keyword()), Some(format));
            let mime_type = format.mime_type().to_uppercase();
            assert_eq!(Format::from_mime_type(&mime_type), Some(format));
        }
        assert_eq!(Format::from_name("PDF"), None);
        assert_eq!(Format::from_mime_type("image/tiff"), None);
    }

    #[test]
    fn page_names() {
        let name = |requested, page| page_file_name(Path::new(requested), page);
        assert_eq!(name("d/out.png", 1), Path::new("d/out.png"));
        assert_eq!(name("out.JPEG", 2), Path::new("out-page2.JPEG"));
        assert_eq!(name("out", 2), Path::new("out-page2"));
    }
}
