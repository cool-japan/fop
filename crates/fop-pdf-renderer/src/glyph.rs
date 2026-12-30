//! Glyph outline rendering helpers
//!
//! Bridges the outline callbacks of `read-fonts` to tiny_skia path construction,
//! and resolves Standard-14 font substitutes from the local system.

use crate::face::{component_glyph, Face, MAX_COMPONENT_DEPTH};
use crate::font::{Family, Standard14};
use read_fonts::model::glyph::outline::PathSink;
use read_fonts::tables::glyf::Glyph;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

// ---------------------------------------------------------------------------
// OutlinePathBuilder
// ---------------------------------------------------------------------------

/// Collects the outline of a glyph in a tiny_skia PathBuilder.
/// Paths are emitted in font design units; the caller applies a Transform
/// that scales from design units to screen pixels.
pub struct OutlinePathBuilder {
    /// The path so far
    pub builder: tiny_skia::PathBuilder,
}

impl OutlinePathBuilder {
    /// Begin a contour
    pub fn move_to(&mut self, x: f32, y: f32) {
        self.builder.move_to(x, y);
    }
    /// Add a straight line
    pub fn line_to(&mut self, x: f32, y: f32) {
        self.builder.line_to(x, y);
    }
    /// Add a quadratic curve with the control point (`x1`, `y1`)
    pub fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.builder.quad_to(x1, y1, x, y);
    }
    /// Add a cubic curve with two control points
    pub fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.builder.cubic_to(x1, y1, x2, y2, x, y);
    }
    /// End a contour
    pub fn close(&mut self) {
        self.builder.close();
    }
}

impl PathSink for OutlinePathBuilder {
    fn move_to(&mut self, x: f32, y: f32) {
        Self::move_to(self, x, y);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        Self::line_to(self, x, y);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        Self::quad_to(self, x1, y1, x, y);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        Self::curve_to(self, x1, y1, x2, y2, x, y);
    }
    fn close(&mut self) {
        Self::close(self);
    }
}

// ---------------------------------------------------------------------------
// Standard-14 font substitute resolution
// ---------------------------------------------------------------------------

/// Bounds the cost of composite glyphs.
///
/// A TrueType glyph may consist of other glyphs, again and again. A small font
/// can thus describe an outline of 2^32 parts.
#[derive(Debug, Default)]
pub(crate) struct GlyphCosts {
    /// Number of points with all components; `None` if the glyph is invalid
    points: HashMap<u16, Option<u64>>,
}

impl GlyphCosts {
    /// Largest number of points in a glyph that is drawn
    const MAX_POINTS: u64 = 500_000;

    /// Number of points in the outline of a glyph; `None` if it is invalid or
    /// too large to be drawn
    pub(crate) fn drawable_points(&mut self, face: &Face<'_>, glyph: u16) -> Option<u64> {
        self.count(face, glyph, 0)
            .filter(|&points| points <= Self::MAX_POINTS)
    }

    fn count(&mut self, face: &Face<'_>, glyph: u16, depth: usize) -> Option<u64> {
        if let Some(known) = self.points.get(&glyph) {
            return *known;
        }
        if depth >= MAX_COMPONENT_DEPTH {
            return None;
        }
        // A glyph that contains itself finds this entry.
        self.points.insert(glyph, None);
        let count = match face.glyph(glyph).ok()? {
            None => 0,
            Some(Glyph::Simple(simple)) => simple.num_points() as u64,
            Some(Glyph::Composite(composite)) => {
                let mut total = 0u64;
                for (component, _) in composite.component_glyphs_and_flags() {
                    let points = self.count(face, component_glyph(component).ok()?, depth + 1)?;
                    // One more, so that components without points have a cost as well
                    total = total.saturating_add(points + 1);
                }
                total
            }
        };
        self.points.insert(glyph, Some(count));
        Some(count)
    }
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
        Family::Symbol => &["symbol", "standard symbols ps", "opensymbol"],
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
        // Windows can be on another drive.
        if let Some(windows) = std::env::var_os("WINDIR") {
            dirs.push(PathBuf::from(windows).join("Fonts"));
        }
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
                let Ok(face) = Face::parse(&bytes, index) else {
                    break;
                };
                for family in face.families() {
                    let key = (family.to_lowercase(), face.is_bold(), face.is_italic());
                    faces.entry(key).or_insert_with(|| (path.clone(), index));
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
        b.move_to(0.0, 0.0);
        b.line_to(100.0, 0.0);
        b.line_to(100.0, 100.0);
        b.close();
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
            let face = Face::parse(&bytes, substitute.face_index).expect("test: parse font");
            let style = (face.is_bold(), face.is_italic());
            assert_eq!(style == (bold, italic), substitute.exact_style, "{name}");
        }
    }
}
