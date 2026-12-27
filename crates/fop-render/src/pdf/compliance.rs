//! PDF compliance modes (PDF/A-1b and PDF/UA-1)
//!
//! Implements ISO 19005-1 (PDF/A-1b) and ISO 14289-1 (PDF/UA-1) compliance.

use std::sync::LazyLock;

/// PDF compliance mode
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PdfCompliance {
    /// Standard PDF (no special compliance)
    #[default]
    Standard,
    /// PDF/A-1b — archival format (ISO 19005-1)
    PdfA1b,
    /// PDF/UA-1 — accessible format (ISO 14289-1)
    PdfUA1,
    /// Both PDF/A-1b and PDF/UA-1
    PdfA1bUA1,
}

impl PdfCompliance {
    /// Whether this mode requires PDF/A-1b compliance
    pub fn requires_pdfa(&self) -> bool {
        matches!(self, PdfCompliance::PdfA1b | PdfCompliance::PdfA1bUA1)
    }

    /// Whether this mode requires PDF/UA-1 compliance
    pub fn requires_pdfua(&self) -> bool {
        matches!(self, PdfCompliance::PdfUA1 | PdfCompliance::PdfA1bUA1)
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

/// Generate XMP metadata stream for PDF/A compliance.
///
/// Returns the complete XMP packet as a UTF-8 string, including the required
/// Adobe XML namespace declarations and optional PDF/A and PDF/UA identifiers.
pub fn generate_xmp_metadata(
    title: Option<&str>,
    creator_tool: &str,
    compliance: PdfCompliance,
) -> String {
    let title_str = title.unwrap_or("Untitled");

    let pdfa_part = if compliance.requires_pdfa() {
        r#"  <rdf:Description rdf:about=""
     xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">
   <pdfaid:part>1</pdfaid:part>
   <pdfaid:conformance>B</pdfaid:conformance>
  </rdf:Description>
"#
    } else {
        ""
    };

    let pdfua_part = if compliance.requires_pdfua() {
        r#"  <rdf:Description rdf:about=""
     xmlns:pdfuaid="http://www.aiim.org/pdfua/ns/id/">
   <pdfuaid:part>1</pdfuaid:part>
  </rdf:Description>
"#
    } else {
        ""
    };

    format!(
        "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n \
<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
<rdf:Description rdf:about=\"\"\n     \
xmlns:dc=\"http://purl.org/dc/elements/1.1/\"\n     \
xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\n   \
<dc:title>\n    <rdf:Alt>\n     \
<rdf:li xml:lang=\"x-default\">{title}</rdf:li>\n    \
</rdf:Alt>\n   </dc:title>\n   \
<dc:format>application/pdf</dc:format>\n   \
<xmp:CreatorTool>{tool}</xmp:CreatorTool>\n  \
</rdf:Description>\n\
{pdfa}{pdfua}\
</rdf:RDF>\n\
</x:xmpmeta>\n\
<?xpacket end=\"w\"?>",
        title = title_str,
        tool = creator_tool,
        pdfa = pdfa_part,
        pdfua = pdfua_part,
    )
}

/// Extracted Dublin Core fields from an XMP packet.
///
/// All fields are `Option<String>`; absent means the field was not found in
/// the XMP source (or could not be parsed).
#[derive(Debug, Default, Clone)]
pub struct DcFields {
    /// `dc:title` — document title
    pub title: Option<String>,
    /// `dc:creator` — document author/creator
    pub creator: Option<String>,
    /// `dc:description` — document subject/description
    pub description: Option<String>,
    /// `dc:date` — publication or creation date
    pub date: Option<String>,
    /// `dc:rights` — copyright or rights statement
    pub rights: Option<String>,
    /// `dc:language` — document language (e.g. "en", "fr")
    pub language: Option<String>,
}

/// Extract Dublin Core metadata fields from a raw XMP packet string.
///
/// Uses lightweight text-search heuristics rather than a full XML parser so
/// that there are no additional dependencies.  This is intentionally
/// best-effort: if a field uses a non-standard layout it may not be found.
pub fn extract_dc_fields(xmp: &str) -> DcFields {
    DcFields {
        title: extract_dc_value(xmp, "title"),
        creator: extract_dc_value(xmp, "creator"),
        description: extract_dc_value(xmp, "description"),
        date: extract_dc_value(xmp, "date"),
        rights: extract_dc_value(xmp, "rights"),
        language: extract_dc_value(xmp, "language"),
    }
}

/// Extract the text value of a `dc:<tag>` element from an XMP string.
///
/// Handles the common `<rdf:Alt><rdf:li ...>VALUE</rdf:li></rdf:Alt>` pattern
/// (used by dc:title) as well as the simpler `<dc:TAG>VALUE</dc:TAG>` pattern.
fn extract_dc_value(xmp: &str, tag: &str) -> Option<String> {
    // Pattern 1: <dc:TAG> ... </dc:TAG>  (simple or with nested rdf:Alt/li)
    let open_tag = format!("<dc:{}>", tag);
    let close_tag = format!("</dc:{}>", tag);

    let start_pos = xmp.find(&open_tag)?;
    let after_open = start_pos + open_tag.len();
    let end_pos = xmp[after_open..].find(&close_tag)?;
    let inner = &xmp[after_open..after_open + end_pos];

    // If the inner content contains <rdf:li, extract the text content of the
    // first <rdf:li> element (the x-default or first available value).
    if let Some(li_start) = inner.find("<rdf:li") {
        let after_li_open = li_start + 7; // len("<rdf:li")
                                          // Skip past the closing '>' of the opening <rdf:li ...> tag
        let tag_close = inner[after_li_open..].find('>')?;
        let val_start = after_li_open + tag_close + 1;
        let val_end = inner[val_start..].find("</rdf:li")?;
        let value = inner[val_start..val_start + val_end].trim().to_string();
        if !value.is_empty() {
            return Some(value);
        }
    }

    // Plain text content directly inside <dc:TAG>...</dc:TAG>
    let value = inner.trim().to_string();
    if value.is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Reconcile a user-supplied XMP packet for embedding in a PDF.
///
/// Performs the following transformations:
/// 1. Wraps the packet in `<?xpacket begin="…" id="…"?>` / `<?xpacket end="w"?>`
///    headers if they are absent.
/// 2. Splices compliance identifiers (`pdfaid` for PDF/A-1b, `pdfuaid` for
///    PDF/UA-1) into the RDF graph when the corresponding compliance mode is
///    active and those blocks are not already present.
///
/// # Arguments
/// * `source` — raw XMP XML string (must contain `<x:xmpmeta ...>`)
/// * `compliance` — current PDF compliance mode
pub fn reconcile_xmp(source: &str, compliance: PdfCompliance) -> String {
    // Step 1: Ensure <?xpacket?> wrappers are present
    let with_wrappers = if source.contains("<?xpacket") {
        source.to_string()
    } else {
        // Wrap the entire source in xpacket processing instructions
        format!(
            "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n{}\n<?xpacket end=\"w\"?>",
            source
        )
    };

    // Step 2: Splice in compliance identifiers if not already present
    let pdfa_block = r#"  <rdf:Description rdf:about=""
     xmlns:pdfaid="http://www.aiim.org/pdfa/ns/id/">
   <pdfaid:part>1</pdfaid:part>
   <pdfaid:conformance>B</pdfaid:conformance>
  </rdf:Description>"#;

    let pdfua_block = r#"  <rdf:Description rdf:about=""
     xmlns:pdfuaid="http://www.aiim.org/pdfua/ns/id/">
   <pdfuaid:part>1</pdfuaid:part>
  </rdf:Description>"#;

    // Determine which blocks need to be injected
    let needs_pdfa = compliance.requires_pdfa() && !with_wrappers.contains("pdfaid:part");
    let needs_pdfua = compliance.requires_pdfua() && !with_wrappers.contains("pdfuaid:part");

    if !needs_pdfa && !needs_pdfua {
        return with_wrappers;
    }

    // Inject just before </rdf:RDF>
    let injection_point = "</rdf:RDF>";
    if let Some(rdf_close_pos) = with_wrappers.find(injection_point) {
        let mut injected = String::with_capacity(with_wrappers.len() + 256);
        injected.push_str(&with_wrappers[..rdf_close_pos]);
        if needs_pdfa {
            injected.push('\n');
            injected.push_str(pdfa_block);
            injected.push('\n');
        }
        if needs_pdfua {
            injected.push('\n');
            injected.push_str(pdfua_block);
            injected.push('\n');
        }
        injected.push_str(&with_wrappers[rdf_close_pos..]);
        injected
    } else {
        // No </rdf:RDF> found — return with wrappers only, no injection
        with_wrappers
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_compliance_default() {
        let c = PdfCompliance::default();
        assert_eq!(c, PdfCompliance::Standard);
    }

    #[test]
    fn test_compliance_pdfa_flags() {
        assert!(PdfCompliance::PdfA1b.requires_pdfa());
        assert!(!PdfCompliance::PdfA1b.requires_pdfua());
        assert!(PdfCompliance::PdfA1bUA1.requires_pdfa());
        assert!(PdfCompliance::PdfA1bUA1.requires_pdfua());
        assert!(!PdfCompliance::Standard.requires_pdfa());
    }

    #[test]
    fn test_xmp_metadata_pdfa() {
        let xmp = generate_xmp_metadata(Some("Test Doc"), "fop-rs", PdfCompliance::PdfA1b);
        assert!(xmp.contains("pdfaid:part"));
        assert!(xmp.contains("<pdfaid:conformance>B</pdfaid:conformance>"));
        assert!(!xmp.contains("pdfuaid"));
    }

    #[test]
    fn test_xmp_metadata_pdfua() {
        let xmp = generate_xmp_metadata(None, "fop-rs", PdfCompliance::PdfUA1);
        assert!(!xmp.contains("pdfaid:part"));
        assert!(xmp.contains("pdfuaid:part"));
    }

    #[test]
    fn test_xmp_metadata_combined() {
        let xmp = generate_xmp_metadata(Some("Test"), "fop-rs", PdfCompliance::PdfA1bUA1);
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
    use super::*;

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
        assert_ne!(PdfCompliance::PdfUA1, PdfCompliance::PdfA1bUA1);
    }

    #[test]
    fn test_xmp_standard_contains_no_compliance_ids() {
        let xmp = generate_xmp_metadata(Some("Doc"), "fop-rs", PdfCompliance::Standard);
        assert!(!xmp.contains("pdfaid"));
        assert!(!xmp.contains("pdfuaid"));
    }

    #[test]
    fn test_xmp_metadata_contains_title() {
        let xmp = generate_xmp_metadata(Some("My Title"), "fop-rs", PdfCompliance::Standard);
        assert!(xmp.contains("My Title"));
    }

    #[test]
    fn test_xmp_metadata_contains_creator_tool() {
        let xmp = generate_xmp_metadata(None, "fop-render v1.0", PdfCompliance::Standard);
        assert!(xmp.contains("fop-render v1.0"));
    }

    #[test]
    fn test_xmp_metadata_no_title_uses_untitled() {
        let xmp = generate_xmp_metadata(None, "fop", PdfCompliance::Standard);
        assert!(xmp.contains("Untitled"));
    }

    #[test]
    fn test_xmp_metadata_starts_with_xpacket() {
        let xmp = generate_xmp_metadata(None, "fop", PdfCompliance::Standard);
        assert!(xmp.starts_with("<?xpacket"));
    }

    #[test]
    fn test_xmp_metadata_ends_with_xpacket() {
        let xmp = generate_xmp_metadata(None, "fop", PdfCompliance::Standard);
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
        let result = reconcile_xmp(source, PdfCompliance::Standard);
        assert!(
            result.starts_with("<?xpacket"),
            "Should start with <?xpacket"
        );
        assert!(result.ends_with("?>"), "Should end with ?>");
    }

    #[test]
    fn test_reconcile_xmp_keeps_existing_wrappers() {
        let source = "<?xpacket begin=\"\u{FEFF}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\"></rdf:RDF></x:xmpmeta>\n<?xpacket end=\"w\"?>";
        let result = reconcile_xmp(source, PdfCompliance::Standard);
        // Should not double-wrap
        let count = result.matches("<?xpacket").count();
        assert_eq!(count, 2, "Should have exactly two xpacket PIs");
    }

    #[test]
    fn test_reconcile_xmp_splices_pdfa() {
        let source = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"></rdf:RDF></x:xmpmeta>"#;
        let result = reconcile_xmp(source, PdfCompliance::PdfA1b);
        assert!(result.contains("pdfaid:part"), "Should contain pdfaid:part");
        assert!(
            result.contains("pdfaid:conformance"),
            "Should contain pdfaid:conformance"
        );
    }

    #[test]
    fn test_reconcile_xmp_splices_pdfua() {
        let source = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"></rdf:RDF></x:xmpmeta>"#;
        let result = reconcile_xmp(source, PdfCompliance::PdfUA1);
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
        let result = reconcile_xmp(source, PdfCompliance::PdfA1bUA1);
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
        let result = reconcile_xmp(source, PdfCompliance::PdfA1b);
        // Should not inject a second <pdfaid:part> block.
        // The open tag "<pdfaid:part>" should appear exactly once in the output.
        let count = result.matches("<pdfaid:part>").count();
        assert_eq!(
            count, 1,
            "<pdfaid:part> open-tag should appear exactly once"
        );
    }

    // ── extract_dc_fields tests ──────────────────────────────────────────────

    #[test]
    fn test_extract_dc_fields_title_from_alt() {
        let xmp = r#"<?xpacket begin="" id="W"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
<rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
    <dc:title><rdf:Alt><rdf:li xml:lang="x-default">My Test Document</rdf:li></rdf:Alt></dc:title>
  </rdf:Description>
</rdf:RDF></x:xmpmeta>
<?xpacket end="w"?>"#;
        let fields = extract_dc_fields(xmp);
        assert_eq!(fields.title.as_deref(), Some("My Test Document"));
    }

    #[test]
    fn test_extract_dc_fields_title_simple() {
        let xmp = r#"<dc:title>Simple Title</dc:title>"#;
        let fields = extract_dc_fields(xmp);
        assert_eq!(fields.title.as_deref(), Some("Simple Title"));
    }

    #[test]
    fn test_extract_dc_fields_creator() {
        let xmp = r#"<dc:creator>Jane Doe</dc:creator>"#;
        let fields = extract_dc_fields(xmp);
        assert_eq!(fields.creator.as_deref(), Some("Jane Doe"));
    }

    #[test]
    fn test_extract_dc_fields_description() {
        let xmp = r#"<dc:description>A document about things.</dc:description>"#;
        let fields = extract_dc_fields(xmp);
        assert_eq!(
            fields.description.as_deref(),
            Some("A document about things.")
        );
    }

    #[test]
    fn test_extract_dc_fields_absent_returns_none() {
        let xmp = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"></x:xmpmeta>"#;
        let fields = extract_dc_fields(xmp);
        assert!(fields.title.is_none());
        assert!(fields.creator.is_none());
        assert!(fields.description.is_none());
        assert!(fields.date.is_none());
        assert!(fields.rights.is_none());
        assert!(fields.language.is_none());
    }

    #[test]
    fn test_extract_dc_date_from_xmp() {
        let xmp = r#"<dc:date>2026-05-15</dc:date>"#;
        let dc = extract_dc_fields(xmp);
        assert_eq!(dc.date.as_deref(), Some("2026-05-15"));
    }

    #[test]
    fn test_extract_dc_rights_from_xmp() {
        let xmp = r#"<dc:rights>CC-BY 4.0</dc:rights>"#;
        let dc = extract_dc_fields(xmp);
        assert_eq!(dc.rights.as_deref(), Some("CC-BY 4.0"));
    }

    #[test]
    fn test_extract_dc_language_from_xmp() {
        let xmp = r#"<dc:language>en</dc:language>"#;
        let dc = extract_dc_fields(xmp);
        assert_eq!(dc.language.as_deref(), Some("en"));
    }
}
