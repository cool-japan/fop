//! What a PDF file can be asked to conform to
//!
//! The levels A, B and U of ISO 19005-1, -2 and -3 (PDF/A-1, PDF/A-2 and PDF/A-3), and ISO
//! 14289-1 (PDF/UA-1). The levels A and PDF/UA need the structure of the document in the file.

use std::sync::LazyLock;

/// PDF compliance mode
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfCompliance {
    /// Standard PDF (no special compliance)
    #[default]
    Standard,
    /// PDF/A-1a: PDF/A-1b with the structure of the document
    PdfA1a,
    /// PDF/A-1b, based on PDF 1.4 (ISO 19005-1)
    PdfA1b,
    /// PDF/A-2a: PDF/A-2u with the structure of the document
    PdfA2a,
    /// PDF/A-2b, based on PDF 1.7 (ISO 19005-2)
    PdfA2b,
    /// PDF/A-2u: PDF/A-2b whose whole text has Unicode values
    PdfA2u,
    /// PDF/A-3a: PDF/A-3u with the structure of the document
    PdfA3a,
    /// PDF/A-3b: PDF/A-2b with embedded files of any kind (ISO 19005-3)
    PdfA3b,
    /// PDF/A-3u: PDF/A-3b whose whole text has Unicode values
    PdfA3u,
    /// PDF/UA-1 — accessible format (ISO 14289-1)
    PdfUA1,
    /// Both a level of PDF/A and PDF/UA-1
    PdfAUA1(PdfALevel),
}

impl PdfCompliance {
    /// Whether this mode requires PDF/A compliance
    pub fn requires_pdfa(&self) -> bool {
        self.pdfa().is_some()
    }

    /// Whether this mode requires PDF/UA-1 compliance
    pub fn requires_pdfua(&self) -> bool {
        matches!(self, Self::PdfUA1 | Self::PdfAUA1(_))
    }

    /// The mode for a level of PDF/A, or for none, and for PDF/UA-1 if `is_ua`
    pub fn new(level: Option<PdfALevel>, is_ua: bool) -> Self {
        match (level, is_ua) {
            (None, false) => Self::Standard,
            (None, true) => Self::PdfUA1,
            (Some(level), false) => level.into(),
            (Some(level), true) => Self::PdfAUA1(level),
        }
    }

    /// Whether this mode requires the structure of the document
    pub fn is_tagged(&self) -> bool {
        self.requires_pdfua() || self.pdfa().is_some_and(|level| level.conformance() == "A")
    }

    /// Whether the whole text has to have Unicode values
    pub(crate) fn needs_unicode(&self) -> bool {
        self.requires_pdfua() || self.pdfa().is_some_and(PdfALevel::needs_unicode)
    }

    /// The part and the level of PDF/A that this mode requires
    pub fn pdfa(&self) -> Option<PdfALevel> {
        Some(match self {
            Self::Standard | Self::PdfUA1 => return None,
            Self::PdfAUA1(level) => *level,
            Self::PdfA1a => PdfALevel::A1a,
            Self::PdfA1b => PdfALevel::A1b,
            Self::PdfA2a => PdfALevel::A2a,
            Self::PdfA3a => PdfALevel::A3a,
            Self::PdfA2b => PdfALevel::A2b,
            Self::PdfA2u => PdfALevel::A2u,
            Self::PdfA3b => PdfALevel::A3b,
            Self::PdfA3u => PdfALevel::A3u,
        })
    }
}

impl From<PdfALevel> for PdfCompliance {
    fn from(level: PdfALevel) -> Self {
        match level {
            PdfALevel::A1a => Self::PdfA1a,
            PdfALevel::A1b => Self::PdfA1b,
            PdfALevel::A2a => Self::PdfA2a,
            PdfALevel::A3a => Self::PdfA3a,
            PdfALevel::A2b => Self::PdfA2b,
            PdfALevel::A2u => Self::PdfA2u,
            PdfALevel::A3b => Self::PdfA3b,
            PdfALevel::A3u => Self::PdfA3u,
        }
    }
}

/// A part of ISO 19005 with a level of conformance
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PdfALevel {
    /// PDF/A-1a
    A1a,
    /// PDF/A-1b
    A1b,
    /// PDF/A-2a
    A2a,
    /// PDF/A-2b
    A2b,
    /// PDF/A-2u
    A2u,
    /// PDF/A-3a
    A3a,
    /// PDF/A-3b
    A3b,
    /// PDF/A-3u
    A3u,
}

impl PdfALevel {
    /// All levels, in the order of their names
    pub const ALL: [Self; 8] = [
        Self::A1a,
        Self::A1b,
        Self::A2a,
        Self::A2b,
        Self::A2u,
        Self::A3a,
        Self::A3b,
        Self::A3u,
    ];

    /// The name, such as `PDF/A-2b`
    pub const fn name(self) -> &'static str {
        match self {
            Self::A1a => "PDF/A-1a",
            Self::A1b => "PDF/A-1b",
            Self::A2a => "PDF/A-2a",
            Self::A3a => "PDF/A-3a",
            Self::A2b => "PDF/A-2b",
            Self::A2u => "PDF/A-2u",
            Self::A3b => "PDF/A-3b",
            Self::A3u => "PDF/A-3u",
        }
    }

    /// The level with a name such as `PDF/A-2b`, or `2b` for short
    pub fn from_name(name: &str) -> Option<Self> {
        let short = |name: &str| name.rsplit('-').next().map(str::to_ascii_lowercase);
        let is_whole = name
            .get(..6)
            .is_some_and(|s| s.eq_ignore_ascii_case("PDF/A-"));
        let wanted = if is_whole { &name[6..] } else { name };
        let wanted = wanted.to_ascii_lowercase();
        (Self::ALL.into_iter()).find(|level| short(level.name()).is_some_and(|n| n == wanted))
    }

    /// The part of ISO 19005: 1, 2 or 3
    pub const fn part(self) -> u8 {
        match self {
            Self::A1a | Self::A1b => 1,
            Self::A2a | Self::A2b | Self::A2u => 2,
            Self::A3a | Self::A3b | Self::A3u => 3,
        }
    }

    /// The letter of the level of conformance: `A`, `B` or `U`
    pub const fn conformance(self) -> &'static str {
        match self {
            Self::A1a | Self::A2a | Self::A3a => "A",
            Self::A1b | Self::A2b | Self::A3b => "B",
            Self::A2u | Self::A3u => "U",
        }
    }

    /// Whether the whole text has to have Unicode values, as in the levels A and U
    pub(crate) const fn needs_unicode(self) -> bool {
        !matches!(self, Self::A1b | Self::A2b | Self::A3b)
    }

    /// The standard, such as `ISO 19005-2`
    pub const fn standard(self) -> &'static str {
        match self.part() {
            1 => "ISO 19005-1",
            2 => "ISO 19005-2",
            _ => "ISO 19005-3",
        }
    }

    /// The version of PDF that the part is based on
    pub const fn pdf_version(self) -> (u32, u32) {
        match self.part() {
            1 => (1, 4),
            _ => (1, 7),
        }
    }

    /// The one of two values that counts for this part: the first is for PDF/A-1, the
    /// second for PDF/A-2 and PDF/A-3, whose clauses have the same numbers.
    pub(crate) const fn of_part<T: Copy>(self, first: T, later: T) -> T {
        match self.part() {
            1 => first,
            _ => later,
        }
    }
}

/// An ICC profile of the sRGB colour space (IEC 61966-2-1:1999), version 2.1.
///
/// This crate computes the profile from the numbers in the standard: the primaries of
/// ITU-R BT.709, the white point D65 and the transfer function. The primaries are
/// adapted to D50, the white of the profile connection space, with the Bradford
/// transform. It is not a copy of anybody else's profile and names COOLJAPAN as its
/// maker.
pub fn srgb_icc_profile() -> &'static [u8] {
    static PROFILE: LazyLock<Vec<u8>> = LazyLock::new(make_srgb_profile);
    &PROFILE
}

type Matrix = [[f64; 3]; 3];

fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| (0..3).map(|k| a[i][k] * b[k][j]).sum()))
}

fn apply(matrix: &Matrix, vector: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| (0..3).map(|k| matrix[i][k] * vector[k]).sum())
}

/// The inverse of a matrix whose determinant is not zero
fn invert(m: &Matrix) -> Matrix {
    // With cyclic indices the cofactors have the right signs.
    let cofactor = |i: usize, j: usize| {
        let (r1, r2) = ((i + 1) % 3, (i + 2) % 3);
        let (c1, c2) = ((j + 1) % 3, (j + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let determinant: f64 = (0..3).map(|j| m[0][j] * cofactor(0, j)).sum();
    std::array::from_fn(|i| std::array::from_fn(|j| cofactor(j, i) / determinant))
}

fn diagonal(v: [f64; 3]) -> Matrix {
    std::array::from_fn(|i| std::array::from_fn(|j| if i == j { v[i] } else { 0.0 }))
}

/// White of the profile connection space, exactly as in the header of a profile
const D50: [f64; 3] = [0.9642, 1.0, 0.8249];

/// The columns are the primaries relative to D50
fn srgb_primaries() -> Matrix {
    // Chromaticities of red, green and blue as columns, and of D65
    let (x, y) = ([0.64, 0.30, 0.15], [0.33, 0.60, 0.06]);
    let primaries: Matrix = [
        std::array::from_fn(|i| x[i] / y[i]),
        [1.0; 3],
        std::array::from_fn(|i| (1.0 - x[i] - y[i]) / y[i]),
    ];
    let (white_x, white_y) = (0.3127, 0.3290);
    let white = [white_x / white_y, 1.0, (1.0 - white_x - white_y) / white_y];
    let intensities = apply(&invert(&primaries), white);
    let to_xyz = multiply(&primaries, &diagonal(intensities));

    // Bradford transform (ISO 15076-1, Annex E)
    let cone: Matrix = [
        [0.8951, 0.2664, -0.1614],
        [-0.7502, 1.7135, 0.0367],
        [0.0389, -0.0685, 1.0296],
    ];
    let (from, to) = (apply(&cone, white), apply(&cone, D50));
    let scale = diagonal(std::array::from_fn(|i| to[i] / from[i]));
    let adaptation = multiply(&invert(&cone), &multiply(&scale, &cone));
    multiply(&adaptation, &to_xyz)
}

/// The transfer function of sRGB, from a component to linear light
fn srgb_to_linear(value: f64) -> f64 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

fn make_srgb_profile() -> Vec<u8> {
    const HEADER: usize = 128;
    const CURVE_POINTS: u32 = 1024;
    const NAME: &str = "sRGB IEC61966-2.1 (computed by COOLJAPAN FOP)";
    const COPYRIGHT: &str =
        "Copyright 2026 COOLJAPAN OU (Team Kitasan). Licensed under Apache-2.0.";

    // A tag begins with its type and four reserved bytes.
    let tag = |kind: &[u8; 4]| [&kind[..], &[0; 4]].concat();
    let fixed = |value: f64| ((value * 65536.0).round() as i32).to_be_bytes();
    let xyz = |value: [f64; 3]| {
        let mut data = tag(b"XYZ ");
        data.extend(value.into_iter().flat_map(fixed));
        data
    };

    let mut description = tag(b"desc");
    description.extend_from_slice(&(NAME.len() as u32 + 1).to_be_bytes());
    description.extend_from_slice(NAME.as_bytes());
    // The end of the ASCII text, no Unicode text (8 bytes), and no ScriptCode text
    // (3 bytes and a field of 67 bytes)
    description.extend_from_slice(&[0; 1 + 8 + 3 + 67]);

    let mut copyright = tag(b"text");
    copyright.extend_from_slice(COPYRIGHT.as_bytes());
    copyright.push(0);

    let mut curve = tag(b"curv");
    curve.extend_from_slice(&CURVE_POINTS.to_be_bytes());
    for index in 0..CURVE_POINTS {
        let linear = srgb_to_linear(f64::from(index) / f64::from(CURVE_POINTS - 1));
        curve.extend_from_slice(&((linear * 65535.0).round() as u16).to_be_bytes());
    }

    let primaries = srgb_primaries();
    let column = |j: usize| xyz(std::array::from_fn(|i| primaries[i][j]));
    let tags: [(&[&[u8; 4]], Vec<u8>); 7] = [
        (&[b"desc"], description),
        (&[b"cprt"], copyright),
        (&[b"wtpt"], xyz(D50)),
        (&[b"rXYZ"], column(0)),
        (&[b"gXYZ"], column(1)),
        (&[b"bXYZ"], column(2)),
        // One curve for all three components
        (&[b"rTRC", b"gTRC", b"bTRC"], curve),
    ];

    let count: usize = tags.iter().map(|(names, _)| names.len()).sum();
    let mut table = (count as u32).to_be_bytes().to_vec();
    let mut data = Vec::new();
    let data_start = HEADER + 4 + 12 * count;
    for (names, content) in &tags {
        for name in *names {
            table.extend_from_slice(*name);
            table.extend_from_slice(&((data_start + data.len()) as u32).to_be_bytes());
            table.extend_from_slice(&(content.len() as u32).to_be_bytes());
        }
        data.extend_from_slice(content);
        // Tags begin at multiples of four bytes.
        data.resize(data.len().next_multiple_of(4), 0);
    }

    let mut profile = Vec::with_capacity(data_start + data.len());
    profile.extend_from_slice(&((data_start + data.len()) as u32).to_be_bytes());
    profile.extend_from_slice(&[0; 4]); // No preferred colour management module
    profile.extend_from_slice(&[2, 0x10, 0, 0]); // Version 2.1
    profile.extend_from_slice(b"mntrRGB XYZ ");
    for part in [2026u16, 1, 1, 0, 0, 0] {
        profile.extend_from_slice(&part.to_be_bytes());
    }
    profile.extend_from_slice(b"acsp");
    // Platform, flags, manufacturer, model, attributes and intent (perceptual): none
    profile.resize(68, 0);
    profile.extend(D50.into_iter().flat_map(fixed));
    profile.resize(HEADER, 0);
    profile.extend_from_slice(&table);
    profile.extend_from_slice(&data);
    profile
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdf::document::info::Metadata;
    use crate::pdf::document::xmp;
    use fop_types::Result;

    /// The packet of a document with a title, made by `creator`
    pub(super) fn generate_xmp_metadata(
        title: Option<&str>,
        creator: &str,
        compliance: PdfCompliance,
    ) -> Result<String> {
        let metadata = Metadata {
            title: title.map(str::to_string),
            creator: Some(creator.to_string()),
            ..Default::default()
        };
        xmp::build(None, &metadata, compliance, (1, 4))
    }

    #[test]
    fn test_compliance_default() {
        let c = PdfCompliance::default();
        assert_eq!(c, PdfCompliance::Standard);
    }

    #[test]
    fn test_compliance_pdfa_flags() {
        assert!(PdfCompliance::PdfA1b.requires_pdfa());
        assert!(!PdfCompliance::PdfA1b.requires_pdfua());
        assert!(PdfCompliance::PdfAUA1(PdfALevel::A1b).requires_pdfa());
        assert!(PdfCompliance::PdfAUA1(PdfALevel::A1b).requires_pdfua());
        assert!(!PdfCompliance::Standard.requires_pdfa());
    }

    #[test]
    fn levels_have_names() {
        for level in PdfALevel::ALL {
            assert_eq!(PdfALevel::from_name(level.name()), Some(level));
            assert_eq!(PdfCompliance::from(level).pdfa(), Some(level));
            let name = format!(
                "PDF/A-{}{}",
                level.part(),
                level.conformance().to_lowercase()
            );
            assert_eq!(level.name(), name);
        }
        assert_eq!(PdfALevel::from_name("2B"), Some(PdfALevel::A2b));
        assert_eq!(PdfALevel::from_name("pdf/a-3u"), Some(PdfALevel::A3u));
        for name in ["", "1u", "2", "PDF/A-", "PDF/X-1b", "4", "ä2b", "PDF/A-4"] {
            assert_eq!(PdfALevel::from_name(name), None, "{name}");
        }
    }

    #[test]
    fn test_xmp_metadata_pdfa() {
        let xmp = generate_xmp_metadata(Some("Test Doc"), "fop-rs", PdfCompliance::PdfA1b)
            .expect("test: valid");
        assert!(xmp.contains("pdfaid:part"));
        assert!(xmp.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
        assert!(!xmp.contains("pdfuaid"));
    }

    #[test]
    fn test_xmp_metadata_pdfua() {
        let xmp =
            generate_xmp_metadata(None, "fop-rs", PdfCompliance::PdfUA1).expect("test: valid");
        assert!(!xmp.contains("pdfaid:part"));
        assert!(xmp.contains("pdfuaid:part"));
    }

    #[test]
    fn test_xmp_metadata_combined() {
        let xmp = generate_xmp_metadata(
            Some("Test"),
            "fop-rs",
            PdfCompliance::PdfAUA1(PdfALevel::A1b),
        )
        .expect("test: valid");
        assert!(xmp.contains("pdfaid:part"));
        assert!(xmp.contains("pdfuaid:part"));
    }

    fn number(bytes: &[u8], offset: usize) -> u32 {
        u32::from_be_bytes(bytes[offset..offset + 4].try_into().expect("test: 4 bytes"))
    }

    fn tag(name: &[u8; 4]) -> &'static [u8] {
        let profile = srgb_icc_profile();
        let count = number(profile, 128) as usize;
        let entry = (0..count)
            .map(|index| 132 + 12 * index)
            .find(|&entry| profile[entry..].starts_with(name))
            .expect("test: tag");
        let offset = number(profile, entry + 4) as usize;
        assert_eq!(offset % 4, 0, "tags are aligned");
        &profile[offset..offset + number(profile, entry + 8) as usize]
    }

    fn colour(name: &[u8; 4]) -> [f64; 3] {
        let data = tag(name);
        assert!(data.starts_with(b"XYZ \0\0\0\0"));
        std::array::from_fn(|i| f64::from(number(data, 8 + 4 * i) as i32) / 65536.0)
    }

    /// ICC.1:2001-04, 6.1: size, class, colour spaces, signature and D50 in the header
    #[test]
    fn header_of_the_srgb_profile() {
        let profile = srgb_icc_profile();
        assert_eq!(number(profile, 0) as usize, profile.len());
        assert_eq!(&profile[12..24], b"mntrRGB XYZ ");
        assert_eq!(&profile[36..40], b"acsp");
        assert_eq!(
            &profile[68..80],
            &[0, 0, 0xF6, 0xD6, 0, 1, 0, 0, 0, 0, 0xD3, 0x2D]
        );
        let text = String::from_utf8_lossy(profile);
        assert!(text.contains("Copyright 2026 COOLJAPAN"));
        assert!(!text.contains("IEC http") && !text.contains("HP"));
    }

    /// The values that the sRGB profile of the ICC has, "sRGB_D65_MAT.icc"; red, green
    /// and blue together are white
    #[test]
    fn primaries_of_the_srgb_profile() {
        let (red, green, blue) = (colour(b"rXYZ"), colour(b"gXYZ"), colour(b"bXYZ"));
        for (found, expected) in [
            (red, [0.4361, 0.2225, 0.0139]),
            (green, [0.3851, 0.7169, 0.0971]),
            (blue, [0.1431, 0.0606, 0.7141]),
        ] {
            for (found, expected) in found.into_iter().zip(expected) {
                assert!((found - expected).abs() < 0.0002, "{found} {expected}");
            }
        }
        for (i, white) in D50.into_iter().enumerate() {
            let sum = red[i] + green[i] + blue[i];
            assert!((sum - white).abs() < 3.0 / 65536.0, "{sum} {white}");
        }
        assert_eq!(
            colour(b"wtpt").map(|v| (v * 1e4).round()),
            [9642.0, 1e4, 8249.0]
        );
    }

    /// IEC 61966-2-1: a linear part near black, then a power of 2.4 that is not the
    /// gamma of 2.2
    #[test]
    fn curve_of_the_srgb_profile() {
        let curve = tag(b"rTRC");
        assert_eq!(number(curve, 8), 1024);
        let point = |index: usize| {
            f64::from(u16::from_be_bytes([
                curve[12 + 2 * index],
                curve[13 + 2 * index],
            ])) / 65535.0
        };
        assert_eq!((point(0), point(1023)), (0.0, 1.0));
        assert!((point(20) - 20.0 / 1023.0 / 12.92).abs() < 1e-5);
        assert!((point(512) - 0.2144).abs() < 0.0002, "{}", point(512));
        assert_eq!(tag(b"rTRC"), tag(b"bTRC"));
    }
}

#[cfg(test)]
mod tests_extended {
    use super::tests::generate_xmp_metadata;
    use super::*;
    use crate::pdf::document::info::Metadata;
    use crate::pdf::document::xmp::{self, Packet};
    use crate::pdf::document::PdfInfo;
    use fop_types::Result;

    /// The packet of a document that has `source` and no other information
    fn reconcile_xmp(source: &str, compliance: PdfCompliance) -> Result<String> {
        let packet = Packet::parse(source)?;
        let metadata = Metadata::new(&PdfInfo::default(), &packet.fields())?;
        xmp::build(Some(&packet), &metadata, compliance, (1, 4))
    }

    #[test]
    fn test_compliance_standard_requires_nothing() {
        let c = PdfCompliance::Standard;
        assert!(!c.requires_pdfa());
        assert!(!c.requires_pdfua());
    }

    #[test]
    fn test_compliance_pdfua_only() {
        let c = PdfCompliance::PdfUA1;
        assert!(!c.requires_pdfa());
        assert!(c.requires_pdfua());
    }

    #[test]
    fn test_compliance_pdfa_variant_name() {
        // Ensure all enum variants are distinct
        assert_ne!(PdfCompliance::Standard, PdfCompliance::PdfA1b);
        assert_ne!(PdfCompliance::PdfA1b, PdfCompliance::PdfUA1);
        assert_ne!(
            PdfCompliance::PdfUA1,
            PdfCompliance::PdfAUA1(PdfALevel::A1b)
        );
    }

    #[test]
    fn test_xmp_standard_contains_no_compliance_ids() {
        let xmp = generate_xmp_metadata(Some("Doc"), "fop-rs", PdfCompliance::Standard)
            .expect("test: valid");
        assert!(!xmp.contains("pdfaid"));
        assert!(!xmp.contains("pdfuaid"));
    }

    #[test]
    fn test_xmp_metadata_contains_title() {
        let xmp = generate_xmp_metadata(Some("My Title"), "fop-rs", PdfCompliance::Standard)
            .expect("test: valid");
        assert!(xmp.contains("My Title"));
    }

    #[test]
    fn test_xmp_metadata_contains_creator_tool() {
        let xmp = generate_xmp_metadata(None, "fop-render v1.0", PdfCompliance::Standard)
            .expect("test: valid");
        assert!(xmp.contains("fop-render v1.0"));
    }

    #[test]
    /// ISO 19005-1, 6.7.3: `dc:title` is the equivalent of `/Title`, so it must not be
    /// there when the document information has no title.
    fn test_xmp_metadata_no_title_has_no_dc_title() {
        let xmp = generate_xmp_metadata(None, "fop", PdfCompliance::Standard).expect("test: valid");
        assert!(!xmp.contains("title"), "{xmp}");
    }

    #[test]
    fn test_xmp_metadata_starts_with_xpacket() {
        let xmp = generate_xmp_metadata(None, "fop", PdfCompliance::Standard).expect("test: valid");
        assert!(xmp.starts_with("<?xpacket"));
    }

    #[test]
    fn test_xmp_metadata_ends_with_xpacket() {
        let xmp = generate_xmp_metadata(None, "fop", PdfCompliance::Standard).expect("test: valid");
        assert!(xmp.ends_with("?>"));
    }

    #[test]
    fn test_compliance_copy_clone() {
        let c = PdfCompliance::PdfA1b;
        let c2 = c;
        assert_eq!(c, c2);
    }

    // ── reconcile_xmp tests ──────────────────────────────────────────────────

    #[test]
    fn test_reconcile_xmp_adds_xpacket_wrappers() {
        let source = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"></rdf:RDF></x:xmpmeta>"#;
        let result = reconcile_xmp(source, PdfCompliance::Standard).expect("test: valid");
        assert!(
            result.starts_with("<?xpacket"),
            "Should start with <?xpacket"
        );
        assert!(result.ends_with("?>"), "Should end with ?>");
    }

    #[test]
    fn test_reconcile_xmp_keeps_existing_wrappers() {
        let source = "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>";
        let result = reconcile_xmp(source, PdfCompliance::Standard).expect("test: valid");
        // Should not double-wrap
        let count = result.matches("<?xpacket").count();
        assert_eq!(count, 2, "Should have exactly two xpacket PIs");
    }

    #[test]
    fn test_reconcile_xmp_splices_pdfa() {
        let source = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"></rdf:RDF></x:xmpmeta>"#;
        let result = reconcile_xmp(source, PdfCompliance::PdfA1b).expect("test: valid");
        assert!(result.contains("pdfaid:part"), "Should contain pdfaid:part");
        assert!(
            result.contains("pdfaid:conformance"),
            "Should contain pdfaid:conformance"
        );
    }

    #[test]
    fn test_reconcile_xmp_splices_pdfua() {
        let source = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"></rdf:RDF></x:xmpmeta>"#;
        let result = reconcile_xmp(source, PdfCompliance::PdfUA1).expect("test: valid");
        assert!(
            result.contains("pdfuaid:part"),
            "Should contain pdfuaid:part"
        );
        assert!(
            !result.contains("pdfaid:part"),
            "Should NOT contain pdfaid:part"
        );
    }

    #[test]
    fn test_reconcile_xmp_splices_both_for_combined() {
        let source = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"></rdf:RDF></x:xmpmeta>"#;
        let result =
            reconcile_xmp(source, PdfCompliance::PdfAUA1(PdfALevel::A1b)).expect("test: valid");
        assert!(result.contains("pdfaid:part"), "Should contain pdfaid:part");
        assert!(
            result.contains("pdfuaid:part"),
            "Should contain pdfuaid:part"
        );
    }

    #[test]
    fn test_reconcile_xmp_does_not_duplicate_existing_pdfa() {
        let source = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">
    <pdfaid:part>1</pdfaid:part>
    <pdfaid:conformance>B</pdfaid:conformance>
  </rdf:Description>
</rdf:RDF></x:xmpmeta>"#;
        let result = reconcile_xmp(source, PdfCompliance::PdfA1b).expect("test: valid");
        // Should not inject a second <pdfaid:part> block.
        // The open tag "<pdfaid:part>" should appear exactly once in the output.
        let count = result.matches("<pdfaid:part>").count();
        assert_eq!(
            count, 1,
            "<pdfaid:part> open-tag should appear exactly once"
        );
    }

    // ── Dublin Core ──────────────────────────────────────────────────────────

    #[test]
    fn values_are_found_with_and_without_a_container() {
        let packet = r#"<?xpacket begin="" id="W"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title><rdf:Alt><rdf:li xml:lang="x-default">My Test Document</rdf:li></rdf:Alt></dc:title>
  </rdf:Description>
</rdf:RDF></x:xmpmeta>
<?xpacket end="w"?>"#;
        let packet = Packet::parse(packet).expect("test: valid");
        let title = xmp::first_value(&packet, "title");
        assert_eq!(title.as_deref(), Some("My Test Document"));
        for (name, value) in [
            ("title", "Simple Title"),
            ("description", "A document about things."),
            ("date", "2026-05-15"),
            ("rights", "CC-BY 4.0"),
            ("language", "en"),
        ] {
            let packet = format!("<dc:{name}>{value}</dc:{name}>");
            let packet = Packet::parse(&packet).expect("test: valid");
            let found = xmp::first_value(&packet, name);
            assert_eq!(found.as_deref(), Some(value), "{name}");
        }
        let packet = Packet::parse("<dc:creator>Jane Doe</dc:creator>").expect("test: valid");
        assert_eq!(xmp::authors(&packet).as_deref(), Some("Jane Doe"));
    }

    #[test]
    fn a_packet_can_have_no_values() {
        let packet = Packet::parse(r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"></x:xmpmeta>"#);
        let packet = packet.expect("test: valid");
        for name in ["title", "description", "date", "rights", "language"] {
            assert_eq!(xmp::first_value(&packet, name), None, "{name}");
        }
        assert_eq!(xmp::authors(&packet), None);
    }
}
