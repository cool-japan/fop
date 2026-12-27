//! Glyph outline rendering helpers
//!
//! Bridges ttf_parser's outline callbacks to tiny_skia path construction,
//! and resolves Standard-14 font substitutes from the local system.

use crate::font::{Family, Standard14};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

// ---------------------------------------------------------------------------
// OutlinePathBuilder
// ---------------------------------------------------------------------------

/// Adapts ttf_parser's OutlineBuilder callbacks to a tiny_skia PathBuilder.
/// Paths are emitted in font design units; the caller applies a Transform
/// that scales from design units to screen pixels.
pub struct OutlinePathBuilder {
    pub builder: tiny_skia::PathBuilder,
}

impl ttf_parser::OutlineBuilder for OutlinePathBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.builder.quad_to(x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.builder.cubic_to(x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        self.builder.close();
    }
}

// ---------------------------------------------------------------------------
// Standard-14 font substitute resolution
// ---------------------------------------------------------------------------

/// Bounds the cost of composite glyphs.
///
/// A TrueType glyph may consist of other glyphs, again and again. A small font
/// can thus describe an outline of 2^32 parts, which ttf-parser would follow.
#[derive(Debug, Default)]
pub(crate) struct GlyphCosts {
    /// Number of points with all components; `None` if the glyph is invalid
    points: HashMap<u16, Option<u64>>,
}

impl GlyphCosts {
    /// Largest number of points in a glyph that is drawn
    const MAX_POINTS: u64 = 500_000;

    /// Deepest nesting of components; ttf-parser stops there as well
    const MAX_DEPTH: usize = 32;

    /// Number of points in the outline of a glyph; `None` if it is invalid or
    /// too large to be drawn
    pub(crate) fn drawable_points(
        &mut self,
        face: &ttf_parser::Face<'_>,
        glyph: ttf_parser::GlyphId,
    ) -> Option<u64> {
        self.count(face, glyph.0, 0)
            .filter(|&points| points <= Self::MAX_POINTS)
    }

    fn count(&mut self, face: &ttf_parser::Face<'_>, glyph: u16, depth: usize) -> Option<u64> {
        if let Some(known) = self.points.get(&glyph) {
            return *known;
        }
        if depth >= Self::MAX_DEPTH {
            return None;
        }
        // A glyph that contains itself finds this entry.
        self.points.insert(glyph, None);
        let data = glyph_data(face, glyph)?;
        let count = match read_i16(data, 0) {
            None | Some(0) => Some(0),
            Some(contours) if contours > 0 => {
                // The last end point is the index of the last point.
                let last = read_u16(data, 10 + 2 * (contours as usize - 1));
                Some(last.map_or(0, |last| u64::from(last) + 1))
            }
            Some(_) => self.count_components(face, data, depth),
        };
        self.points.insert(glyph, count);
        count
    }

    fn count_components(
        &mut self,
        face: &ttf_parser::Face<'_>,
        data: &[u8],
        depth: usize,
    ) -> Option<u64> {
        const ARGS_ARE_WORDS: u16 = 0x0001;
        const HAS_SCALE: u16 = 0x0008;
        const MORE_COMPONENTS: u16 = 0x0020;
        const HAS_X_AND_Y_SCALE: u16 = 0x0040;
        const HAS_TWO_BY_TWO: u16 = 0x0080;
        let mut total = 0u64;
        let mut position = 10;
        while let (Some(flags), Some(glyph)) =
            (read_u16(data, position), read_u16(data, position + 2))
        {
            // One more, so that components without points have a cost as well
            total = total.saturating_add(self.count(face, glyph, depth + 1)? + 1);
            position += 4 + if flags & ARGS_ARE_WORDS != 0 { 4 } else { 2 };
            position += if flags & HAS_SCALE != 0 {
                2
            } else if flags & HAS_X_AND_Y_SCALE != 0 {
                4
            } else if flags & HAS_TWO_BY_TWO != 0 {
                8
            } else {
                0
            };
            if flags & MORE_COMPONENTS == 0 {
                break;
            }
        }
        Some(total)
    }
}

/// The `glyf` entry of a glyph; empty for a glyph without outline
fn glyph_data<'a>(face: &ttf_parser::Face<'a>, glyph: u16) -> Option<&'a [u8]> {
    let table = |tag| face.raw_face().table(ttf_parser::Tag::from_bytes(tag));
    let (loca, glyf) = (table(b"loca")?, table(b"glyf")?);
    let index = usize::from(glyph);
    let offset = |index: usize| match face.tables().head.index_to_location_format {
        ttf_parser::head::IndexToLocationFormat::Short => {
            read_u16(loca, index * 2).map(|half| usize::from(half) * 2)
        }
        ttf_parser::head::IndexToLocationFormat::Long => loca
            .get(index * 4..index * 4 + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize),
    };
    glyf.get(offset(index)?..offset(index + 1)?)
}

fn read_u16(data: &[u8], position: usize) -> Option<u16> {
    data.get(position..position + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
}

fn read_i16(data: &[u8], position: usize) -> Option<i16> {
    data.get(position..position + 2)
        .map(|b| i16::from_be_bytes([b[0], b[1]]))
}

/// Names of installed font families that can stand in for a standard font, in
/// order of preference
fn substitute_families(family: Family) -> &'static [&'static str] {
    match family {
        Family::Helvetica => &[
            "arial",
            "liberation sans",
            "nimbus sans",
            "freesans",
            "dejavu sans",
        ],
        Family::Times => &[
            "times new roman",
            "liberation serif",
            "nimbus roman",
            "freeserif",
            "dejavu serif",
        ],
        Family::Courier => &[
            "courier new",
            "liberation mono",
            "nimbus mono ps",
            "nimbus mono",
            "freemono",
            "dejavu sans mono",
        ],
        Family::Symbol => &["symbol", "opensymbol", "standard symbols ps"],
        Family::ZapfDingbats => &["dingbats", "zapfdingbats", "d050000l"],
    }
}

/// System font directories to scan, per platform.
fn system_font_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();

    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/Library/Fonts"));
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Library/Fonts"));
        }
    }

    #[cfg(target_os = "windows")]
    {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(
                PathBuf::from(local_app_data)
                    .join("Microsoft")
                    .join("Windows")
                    .join("Fonts"),
            );
        }
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        // Linux / other Unix
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = std::env::var_os("HOME") {
            let home_path = PathBuf::from(home);
            dirs.push(home_path.join(".fonts"));
            dirs.push(home_path.join(".local/share/fonts"));
        }
    }

    dirs
}

/// An installed font face
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Substitute {
    /// Font file
    pub path: PathBuf,
    /// Index of the face in a font collection, otherwise 0
    pub face_index: u32,
    /// Whether the face is as bold and as slanted as requested
    pub exact_style: bool,
}

/// Family name in lower case, bold, italic
type FaceKey = (String, bool, bool);

/// Deepest directory level that is searched for fonts
const MAX_DIRECTORY_DEPTH: usize = 16;

/// Collect the font files below a directory
fn find_font_files(dir: &std::path::Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth < MAX_DIRECTORY_DEPTH {
                find_font_files(&path, depth + 1, out);
            }
            continue;
        }
        let is_font = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "ttf" | "otf" | "ttc"));
        if is_font {
            out.push(path);
        }
    }
}

/// Global system font scan result
static SYSTEM_FONTS: OnceLock<HashMap<FaceKey, (PathBuf, u32)>> = OnceLock::new();

fn system_fonts() -> &'static HashMap<FaceKey, (PathBuf, u32)> {
    SYSTEM_FONTS.get_or_init(|| {
        let mut files = Vec::new();
        for dir in system_font_dirs() {
            find_font_files(&dir, 0, &mut files);
        }
        // Directory order varies; the choice of a face must not.
        files.sort();
        let mut faces = HashMap::new();
        for path in files {
            let Ok(bytes) = std::fs::read(&path) else {
                continue;
            };
            // Try up to 4 TTC face indices
            for index in 0u32..4 {
                let Ok(face) = ttf_parser::Face::parse(&bytes, index) else {
                    break;
                };
                for record in face.names() {
                    if record.name_id != ttf_parser::name_id::FAMILY {
                        continue;
                    }
                    if let Some(family) = record.to_string() {
                        let key = (family.to_lowercase(), face.is_bold(), face.is_italic());
                        faces.entry(key).or_insert_with(|| (path.clone(), index));
                    }
                }
            }
        }
        faces
    })
}

/// Find an installed font to use for a standard font that is not embedded.
///
/// `None` if `base_font` is not one of the 14 standard fonts or if no suitable
/// family is installed.
pub fn resolve_standard14_substitute(base_font: &str) -> Option<Substitute> {
    let font = Standard14::from_name(base_font)?;
    let families = substitute_families(font.family);
    // Prefer the right style in a less similar family over a wrong style.
    let styles = [
        (font.bold, font.italic),
        (font.bold, !font.italic),
        (!font.bold, font.italic),
        (!font.bold, !font.italic),
    ];
    styles.iter().find_map(|&(bold, italic)| {
        families.iter().find_map(|&family| {
            let key = (family.to_string(), bold, italic);
            let (path, face_index) = system_fonts().get(&key)?;
            Some(Substitute {
                path: path.clone(),
                face_index: *face_index,
                exact_style: (bold, italic) == (font.bold, font.italic),
            })
        })
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_outline_builder_records_move_and_line() {
        let mut b = OutlinePathBuilder {
            builder: tiny_skia::PathBuilder::new(),
        };
        ttf_parser::OutlineBuilder::move_to(&mut b, 0.0, 0.0);
        ttf_parser::OutlineBuilder::line_to(&mut b, 100.0, 0.0);
        ttf_parser::OutlineBuilder::line_to(&mut b, 100.0, 100.0);
        ttf_parser::OutlineBuilder::close(&mut b);
        // finish() returns Some if path is non-empty
        assert!(b.builder.finish().is_some());
    }

    #[test]
    fn test_resolve_unknown_basefont_returns_none() {
        assert!(resolve_standard14_substitute("NotARealFont-9999").is_none());
    }

    #[test]
    fn test_resolve_helvetica_consistent() {
        // Two calls return the same result
        assert_eq!(
            resolve_standard14_substitute("Helvetica"),
            resolve_standard14_substitute("Helvetica")
        );
    }

    /// Bold and regular used to be confused: only the family name was compared.
    #[test]
    fn test_substitute_has_the_requested_style() {
        for (name, bold, italic) in [
            ("Helvetica", false, false),
            ("Helvetica-Bold", true, false),
            ("Times-Italic", false, true),
            ("Courier-BoldOblique", true, true),
        ] {
            // Which fonts are installed depends on the machine.
            let Some(substitute) = resolve_standard14_substitute(name) else {
                continue;
            };
            let bytes = std::fs::read(&substitute.path).expect("test: read font");
            let face =
                ttf_parser::Face::parse(&bytes, substitute.face_index).expect("test: parse font");
            let style = (face.is_bold(), face.is_italic());
            assert_eq!(style == (bold, italic), substitute.exact_style, "{name}");
        }
    }
}
