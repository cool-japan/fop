//! Font configuration and system font discovery
//!
//! Maps font families to the font files that contain their faces, by weight and
//! style, and discovers the fonts installed on the system.

use fop_types::font_metrics::is_invisible;
use fop_types::{FopError, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use ttf_parser::{name_id, PlatformId, Tag};

/// Weight and width class of a regular face (`usWeightClass`, `usWidthClass`)
const NORMAL_WEIGHT: u16 = 400;
const NORMAL_WIDTH: u16 = 5;

/// One face of a font family and the file it is in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontFace {
    /// The font file
    pub path: PathBuf,
    /// Position of the face in a font collection, 0 for other files
    pub index: u32,
    /// Weight from 1 to 1000, 400 for a regular and 700 for a bold face
    pub weight: u16,
    /// Whether the glyphs are slanted
    pub italic: bool,
    /// Width class from 1 to 9, 5 for a face of normal width
    width: u16,
}

impl FontFace {
    /// A face of normal width.
    pub fn new(path: PathBuf, index: u32, weight: u16, italic: bool) -> Self {
        Self {
            path,
            index,
            weight,
            italic,
            width: NORMAL_WIDTH,
        }
    }

    /// How badly the face fits a request, smaller being better: first the
    /// width, then the style, then the weight as in CSS Fonts 3, 5.2, on which
    /// XSL-FO 1.1, 7.9 is modelled.
    fn distance(&self, weight: u16, italic: bool) -> (u16, bool, u16) {
        let (have, want) = (self.weight, weight);
        let off = have.abs_diff(want);
        let other_side = match want {
            ..400 => have > want,
            400..=500 => have < want || have > 500,
            _ => have < want,
        };
        // Weights above 500 are the last resort for a request of 400 to 500.
        let detour = match (other_side, want) {
            (false, _) => 0,
            (true, 400..=500) if have > 500 => 2000,
            (true, _) => 1000,
        };
        (
            self.width.abs_diff(NORMAL_WIDTH),
            self.italic != italic,
            off + detour,
        )
    }
}

/// Font families and their faces.
///
/// Family names are compared without regard to case.
#[derive(Debug, Default, Clone)]
pub struct FontConfig {
    /// The faces by family name in lower case; never an empty list
    families: BTreeMap<String, Vec<FontFace>>,
}

impl FontConfig {
    /// Create an empty `FontConfig` without fonts.
    pub fn new() -> Self {
        Self::default()
    }

    /// Use the font file `path` for all weights and styles of the family `name`,
    /// in place of any faces the family had before.
    pub fn add_mapping(&mut self, name: &str, path: PathBuf) {
        let face = FontFace::new(path, 0, NORMAL_WEIGHT, false);
        self.families.insert(name.to_lowercase(), vec![face]);
    }

    /// Add a face to the family `name`.
    pub fn add_face(&mut self, name: &str, face: FontFace) {
        let faces = self.families.entry(name.to_lowercase()).or_default();
        if !faces.contains(&face) {
            faces.push(face);
        }
    }

    /// Add all faces of a TrueType or OpenType font file or collection under
    /// the names given in the file, and return the names of the families.
    ///
    /// # Errors
    ///
    /// Fails if the file cannot be read or is not such a font.
    pub fn add_font_file(&mut self, path: &Path) -> Result<Vec<String>> {
        let faces = read_faces(path).map_err(|e| {
            FopError::Generic(format!("cannot read the font {}: {e}", path.display()))
        })?;
        let mut families = BTreeSet::new();
        for info in faces {
            for name in info.families.iter().chain(&info.full_names) {
                self.add_face(name, info.face.clone());
            }
            families.extend(info.families);
        }
        Ok(families.into_iter().collect())
    }

    /// The face of `family` that fits best, or `None` if the family is unknown.
    pub fn find_face(&self, family: &str, weight: u16, italic: bool) -> Option<&FontFace> {
        self.families
            .get(&family.to_lowercase())?
            .iter()
            .min_by_key(|face| face.distance(weight, italic))
    }

    /// The file with the regular face of `family`, or `None` if the family is
    /// unknown.
    pub fn find_font(&self, family: &str) -> Option<&PathBuf> {
        self.find_face(family, NORMAL_WEIGHT, false)
            .map(|face| &face.path)
    }

    /// The faces that have glyphs for some of `chars`, best coverage first, each
    /// with the characters that it has.
    ///
    /// Reads the character tables of all configured fonts.
    pub(super) fn faces_with(
        &self,
        chars: &BTreeSet<char>,
        weight: u16,
        italic: bool,
    ) -> Vec<(FontFace, BTreeSet<char>)> {
        let mut seen = BTreeSet::new();
        let mut hits = Vec::new();
        for (name, face) in self
            .families
            .iter()
            .flat_map(|(name, faces)| faces.iter().map(move |face| (name, face)))
        {
            // These fonts claim every character but do not show them.
            if name.contains("blank") || name.contains("last") && name.contains("resort") {
                continue;
            }
            if !seen.insert((&face.path, face.index)) {
                continue;
            }
            let covered = coverage(face, chars).unwrap_or_default();
            if !covered.is_empty() {
                let order = (
                    std::cmp::Reverse(covered.len()),
                    face.distance(weight, italic),
                    name,
                    &face.path,
                );
                hits.push((order, face, covered));
            }
        }
        hits.sort_by(|a, b| a.0.cmp(&b.0));
        hits.into_iter()
            .map(|(_, face, covered)| (face.clone(), covered))
            .collect()
    }

    /// Build a `FontConfig` with all fonts in the standard font directories of
    /// the system.
    ///
    /// Files that cannot be read are left out.
    pub fn with_system_fonts() -> Self {
        let mut config = Self::new();
        for dir in system_font_dirs() {
            config.add_directory(&dir);
        }
        config
    }

    /// Add all font files in `dir` and the directories below it.
    pub fn add_directory(&mut self, dir: &Path) {
        let mut files = Vec::new();
        find_font_files(dir, 0, &mut files);
        // The order of a directory listing is not defined, but the choice among
        // fonts of the same name must not depend on it.
        files.sort();
        for path in files {
            if let Err(e) = self.add_font_file(&path) {
                log::debug!("{e}");
            }
        }
    }

    /// The name of every family with the file of its regular face.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &PathBuf)> {
        self.families.keys().filter_map(|name| {
            let path = self.find_font(name)?;
            Some((name.as_str(), path))
        })
    }

    /// Number of family names.
    pub fn len(&self) -> usize {
        self.families.len()
    }

    /// Whether there are no fonts.
    pub fn is_empty(&self) -> bool {
        self.families.is_empty()
    }
}

/// Return the platform-specific directories to search for installed fonts.
fn system_font_dirs() -> Vec<PathBuf> {
    // Unknown platforms, such as WebAssembly, have no font directories.
    #[allow(unused_mut)]
    let mut dirs = Vec::new();

    #[cfg(target_os = "linux")]
    {
        dirs.push(PathBuf::from("/usr/share/fonts"));
        dirs.push(PathBuf::from("/usr/local/share/fonts"));
        if let Some(home) = home_dir() {
            dirs.push(home.join(".fonts"));
            dirs.push(home.join(".local/share/fonts"));
        }
    }

    #[cfg(target_os = "macos")]
    {
        dirs.push(PathBuf::from("/Library/Fonts"));
        dirs.push(PathBuf::from("/System/Library/Fonts"));
        if let Some(home) = home_dir() {
            dirs.push(home.join("Library/Fonts"));
        }
    }

    #[cfg(target_os = "windows")]
    {
        dirs.push(PathBuf::from(r"C:\Windows\Fonts"));
        if let Some(local_app_data) = std::env::var_os("LOCALAPPDATA") {
            let mut p = PathBuf::from(local_app_data);
            p.push("Microsoft");
            p.push("Windows");
            p.push("Fonts");
            dirs.push(p);
        }
    }

    dirs
}

/// Obtain the current user's home directory from the `HOME` / `USERPROFILE`
/// environment variable.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn home_dir() -> Option<PathBuf> {
    // Try HOME first (Unix), then USERPROFILE (Windows)
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

/// Directories nested deeper than this are not searched, in case of a cycle.
const MAX_DEPTH: usize = 16;

/// Collect the TrueType and OpenType files and collections below `dir`.
fn find_font_files(dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth < MAX_DEPTH {
                find_font_files(&path, depth + 1, files);
            }
            continue;
        }
        let extension = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase);
        if matches!(extension.as_deref(), Some("ttf" | "otf" | "ttc" | "otc")) {
            files.push(path);
        }
    }
}

/// What a font file says about one of its faces.
struct FaceInfo {
    face: FontFace,
    /// Family names in all languages
    families: BTreeSet<String>,
    /// Names of the single face, such as "Lato Bold" and "Lato-Bold"
    full_names: BTreeSet<String>,
}

/// Largest table that is read during discovery. Real `name` and `cmap` tables
/// stay far below it.
const MAX_TABLE: u32 = 32 << 20;
/// Largest number of faces of a collection
const MAX_FACES: u32 = 256;

/// The table directory of one face; tables are read when they are needed, since
/// a font can be tens of megabytes large.
struct TableReader<'a> {
    file: &'a mut File,
    /// Tag, offset and length
    tables: Vec<(Tag, u32, u32)>,
}

fn u32_at(data: &[u8], offset: usize) -> Option<u32> {
    let bytes = data.get(offset..offset + 4)?;
    Some(u32::from_be_bytes(bytes.try_into().ok()?))
}

fn read_at(file: &mut File, offset: u32, length: usize) -> std::io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(u64::from(offset)))?;
    let mut data = vec![0; length];
    file.read_exact(&mut data)?;
    Ok(data)
}

fn malformed(what: &str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, what)
}

/// Offsets of the table directories of all faces in the file.
fn face_offsets(file: &mut File) -> std::io::Result<Vec<u32>> {
    let header = read_at(file, 0, 12)?;
    match &header[..4] {
        [0, 1, 0, 0] | b"OTTO" | b"true" => Ok(vec![0]),
        b"ttcf" => {
            let count = u32_at(&header, 8).unwrap_or(0);
            if count > MAX_FACES {
                return Err(malformed("too many faces in the collection"));
            }
            let offsets = read_at(file, 12, count as usize * 4)?;
            Ok((0..count as usize)
                .filter_map(|i| u32_at(&offsets, i * 4))
                .collect())
        }
        _ => Err(malformed("not a TrueType or OpenType font")),
    }
}

impl<'a> TableReader<'a> {
    fn new(file: &'a mut File, offset: u32) -> std::io::Result<Self> {
        let header = read_at(file, offset, 12)?;
        let count = usize::from(u16::from_be_bytes([header[4], header[5]]));
        let start = offset
            .checked_add(12)
            .ok_or_else(|| malformed("bad offset of a face"))?;
        let records = read_at(file, start, count * 16)?;
        let tables = records
            .chunks_exact(16)
            .filter_map(|r| {
                let tag = Tag::from_bytes(&[r[0], r[1], r[2], r[3]]);
                Some((tag, u32_at(r, 8)?, u32_at(r, 12)?))
            })
            .collect();
        Ok(Self { file, tables })
    }

    fn table(&mut self, tag: &[u8; 4]) -> std::io::Result<Option<Vec<u8>>> {
        let tag = Tag::from_bytes(tag);
        let Some(&(_, offset, length)) = self.tables.iter().find(|(t, ..)| *t == tag) else {
            return Ok(None);
        };
        if length > MAX_TABLE {
            return Err(malformed("oversized table"));
        }
        read_at(self.file, offset, length as usize).map(Some)
    }
}

fn read_faces(path: &Path) -> std::io::Result<Vec<FaceInfo>> {
    let mut file = File::open(path)?;
    let mut faces = Vec::new();
    for (index, offset) in (0..).zip(face_offsets(&mut file)?) {
        let mut reader = TableReader::new(&mut file, offset)?;
        let names = reader.table(b"name")?.unwrap_or_default();
        let (mut families, full_names) = decode_names(&names);
        let mut face = FontFace::new(path.to_path_buf(), index, NORMAL_WEIGHT, false);
        let os2 = reader.table(b"OS/2")?.unwrap_or_default();
        if let Some(os2) = ttf_parser::os2::Table::parse(&os2) {
            face.weight = os2.weight().to_number();
            face.width = os2.width().to_number();
            face.italic = os2.style() != ttf_parser::Style::Normal;
        } else if let Some(style) = reader.table(b"head")?.and_then(|head| {
            // macStyle: bit 0 is bold, bit 1 italic
            Some(u16::from_be_bytes([*head.get(44)?, *head.get(45)?]))
        }) {
            face.weight = if style & 1 != 0 { 700 } else { NORMAL_WEIGHT };
            face.italic = style & 2 != 0;
        }
        if families.is_empty() {
            families.extend(path.file_stem().and_then(|s| s.to_str()).map(String::from));
        }
        faces.push(FaceInfo {
            face,
            families,
            full_names,
        });
    }
    Ok(faces)
}

/// Family names and full names of a face from its `name` table.
///
/// A font has a record per platform and language; the first one is often in
/// MacRoman.
fn decode_names(table: &[u8]) -> (BTreeSet<String>, BTreeSet<String>) {
    let mut families = BTreeSet::new();
    let mut full_names = BTreeSet::new();
    if let Some(table) = ttf_parser::name::Table::parse(table) {
        for record in table.names {
            let names = match record.name_id {
                name_id::FAMILY | name_id::TYPOGRAPHIC_FAMILY => &mut families,
                name_id::FULL_NAME | name_id::POST_SCRIPT_NAME => &mut full_names,
                _ => continue,
            };
            names.extend(decode_name(&record));
        }
    }
    (families, full_names)
}

/// The text of a name record, or `None` if it is empty or in an encoding that is
/// not supported. MacRoman agrees with ASCII in the lower half.
pub(super) fn decode_name(record: &ttf_parser::name::Name) -> Option<String> {
    let name = record.to_string().or_else(|| {
        let ascii = record.platform_id == PlatformId::Macintosh && record.name.is_ascii();
        ascii.then(|| record.name.iter().copied().map(char::from).collect())
    })?;
    let name = name.trim_matches(|c: char| c.is_whitespace() || is_invisible(c));
    (!name.is_empty()).then(|| name.to_string())
}

/// Those of `chars` that the face has glyphs for.
fn coverage(face: &FontFace, chars: &BTreeSet<char>) -> std::io::Result<BTreeSet<char>> {
    let mut file = File::open(&face.path)?;
    let offsets = face_offsets(&mut file)?;
    let offset = usize::try_from(face.index)
        .ok()
        .and_then(|index| offsets.get(index))
        .ok_or_else(|| malformed("no such face"))?;
    let cmap = TableReader::new(&mut file, *offset)?
        .table(b"cmap")?
        .unwrap_or_default();
    let Some(cmap) = ttf_parser::cmap::Table::parse(&cmap) else {
        return Ok(BTreeSet::new());
    };
    Ok(chars
        .iter()
        .copied()
        .filter(|&c| {
            cmap.subtables.into_iter().any(|subtable| {
                subtable.is_unicode()
                    && subtable
                        .glyph_index(u32::from(c))
                        .is_some_and(|glyph| glyph.0 != 0)
            })
        })
        .collect())
}

/// The preferred family name of the first face in TrueType or OpenType data:
/// the typographic family, the family or the PostScript name, whichever comes
/// first in this list and can be decoded.
pub fn extract_font_family_name(font_data: &[u8]) -> Option<String> {
    let face = ttf_parser::Face::parse(font_data, 0).ok()?;
    [
        name_id::TYPOGRAPHIC_FAMILY,
        name_id::FAMILY,
        name_id::POST_SCRIPT_NAME,
    ]
    .into_iter()
    .find_map(|id| {
        face.names()
            .into_iter()
            .filter(|record| record.name_id == id)
            .find_map(|record| decode_name(&record))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_font_config_new_is_empty() {
        let cfg = FontConfig::new();
        assert!(cfg.is_empty());
        assert_eq!(cfg.len(), 0);
    }

    #[test]
    fn test_add_and_find_mapping() {
        let mut cfg = FontConfig::new();
        cfg.add_mapping("Noto Sans", PathBuf::from("/usr/share/fonts/NotoSans.ttf"));
        assert_eq!(cfg.len(), 1);

        // Case-insensitive lookup
        assert!(cfg.find_font("noto sans").is_some());
        assert!(cfg.find_font("Noto Sans").is_some());
        assert!(cfg.find_font("NOTO SANS").is_some());
    }

    #[test]
    fn test_find_missing_font_returns_none() {
        let cfg = FontConfig::new();
        assert!(cfg.find_font("NonExistentFont").is_none());
    }

    #[test]
    fn test_add_mapping_overwrites_existing() {
        let mut cfg = FontConfig::new();
        cfg.add_mapping("Arial", PathBuf::from("/path/a.ttf"));
        cfg.add_mapping("Arial", PathBuf::from("/path/b.ttf"));
        // The second mapping should overwrite the first
        assert_eq!(cfg.len(), 1);
        assert_eq!(cfg.find_font("arial"), Some(&PathBuf::from("/path/b.ttf")));
    }

    #[test]
    fn test_with_system_fonts_does_not_panic() {
        // Just verify it can be called without panicking even if no fonts are present
        let _cfg = FontConfig::with_system_fonts();
    }

    /// The regular, bold and oblique file of DejaVu Sans; the package
    /// `fonts-dejavu-core` has no oblique face.
    fn dejavu(style: &str) -> PathBuf {
        PathBuf::from(format!(
            "/usr/share/fonts/truetype/dejavu/DejaVuSans{style}.ttf"
        ))
    }

    #[test]
    fn fonts_are_known_by_the_names_in_the_file() {
        let mut cfg = FontConfig::new();
        for style in ["", "-Bold"] {
            let families = cfg
                .add_font_file(&dejavu(style))
                .expect("test: DejaVu Sans");
            assert_eq!(families, ["DejaVu Sans"]);
        }
        let file = |name, weight| cfg.find_face(name, weight, false).map(|f| f.path.clone());
        assert_eq!(file("DejaVu Sans", 400), Some(dejavu("")));
        assert_eq!(file("dejavu sans", 700), Some(dejavu("-Bold")));
        // The names of the single face
        assert_eq!(file("DejaVu Sans Bold", 400), Some(dejavu("-Bold")));
        assert_eq!(file("DejaVuSans-Bold", 400), Some(dejavu("-Bold")));
        assert_eq!(file("DejaVu", 400), None);
        assert_eq!(cfg.find_font("DejaVu Sans"), Some(&dejavu("")));
    }

    #[test]
    fn a_collection_adds_all_its_faces() {
        let fonts = ["", "-Bold"].map(|s| std::fs::read(dejavu(s)).expect("test: DejaVu Sans"));
        let dir = std::env::temp_dir().join(format!("fop_font_config_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("test: temporary directory");
        let path = dir.join("both.ttc");
        std::fs::write(&path, crate::pdf::font_subset::tests::collection(&fonts))
            .expect("test: write");
        std::fs::write(dir.join("broken.ttf"), b"\0\x01\0\0").expect("test: write");
        std::fs::write(dir.join("readme.txt"), b"no font").expect("test: write");
        let mut cfg = FontConfig::new();
        cfg.add_directory(&dir);
        let index = |weight| cfg.find_face("DejaVu Sans", weight, false).map(|f| f.index);
        assert_eq!((index(400), index(700)), (Some(0), Some(1)));

        let wanted = BTreeSet::from(['A', '\u{E000}']);
        let hits = cfg.faces_with(&wanted, 700, false);
        // Both have the A; the better weight comes first.
        let only_a = BTreeSet::from(['A']);
        let found: Vec<_> = hits.iter().map(|(f, has)| (f.index, has)).collect();
        assert_eq!(found, [(1, &only_a), (0, &only_a)]);
        assert!(cfg.add_font_file(&dir.join("readme.txt")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// CSS Fonts 3, 5.2
    #[test]
    fn the_nearest_weight_and_style_is_used() {
        let mut cfg = FontConfig::new();
        for (weight, italic) in [
            (300, false),
            (400, false),
            (700, false),
            (900, false),
            (400, true),
        ] {
            let path = PathBuf::from(format!("{weight}{italic}"));
            cfg.add_face("F", FontFace::new(path, 0, weight, italic));
        }
        let mut condensed = FontFace::new(PathBuf::from("narrow"), 0, 500, false);
        condensed.width = 3;
        cfg.add_face("F", condensed);
        for (wanted, italic, expected) in [
            (100, false, (300, false)),
            (400, false, (400, false)),
            (500, false, (400, false)),
            (600, false, (700, false)),
            (800, false, (900, false)),
            (1000, false, (900, false)),
            // The style is more important than the weight.
            (700, true, (400, true)),
        ] {
            let face = cfg.find_face("f", wanted, italic).expect("test: face");
            assert_eq!((face.weight, face.italic), expected, "{wanted} {italic}");
        }
    }

    #[test]
    fn test_iter() {
        let mut cfg = FontConfig::new();
        cfg.add_mapping("FontA", PathBuf::from("/a.ttf"));
        cfg.add_mapping("FontB", PathBuf::from("/b.ttf"));

        let names: Vec<&str> = cfg.iter().map(|(n, _)| n).collect();
        assert_eq!(names.len(), 2);
        assert!(names.contains(&"fonta"));
        assert!(names.contains(&"fontb"));
    }
}

#[cfg(test)]
mod tests_extended {
    use super::*;

    #[test]
    fn test_font_config_multiple_fonts() {
        let mut cfg = FontConfig::new();
        cfg.add_mapping("Font A", PathBuf::from("/a.ttf"));
        cfg.add_mapping("Font B", PathBuf::from("/b.ttf"));
        cfg.add_mapping("Font C", PathBuf::from("/c.ttf"));
        assert_eq!(cfg.len(), 3);
        assert!(!cfg.is_empty());
    }

    #[test]
    fn test_font_config_lookup_is_case_insensitive() {
        let mut cfg = FontConfig::new();
        cfg.add_mapping("Arial Bold", PathBuf::from("/arial-bold.ttf"));
        assert!(cfg.find_font("arial bold").is_some());
        assert!(cfg.find_font("ARIAL BOLD").is_some());
        assert!(cfg.find_font("Arial Bold").is_some());
        assert!(cfg.find_font("ArIaL bOlD").is_some());
    }

    #[test]
    fn test_font_config_path_is_preserved() {
        let mut cfg = FontConfig::new();
        let path = PathBuf::from("/usr/share/fonts/truetype/NotoSans.ttf");
        cfg.add_mapping("Noto Sans", path.clone());
        assert_eq!(cfg.find_font("noto sans"), Some(&path));
    }

    #[test]
    fn test_font_config_iter_count() {
        let mut cfg = FontConfig::new();
        cfg.add_mapping("F1", PathBuf::from("/f1.ttf"));
        cfg.add_mapping("F2", PathBuf::from("/f2.ttf"));
        let count = cfg.iter().count();
        assert_eq!(count, 2);
    }

    #[test]
    fn test_extract_font_family_name_invalid_data() {
        let bad_data = b"not a font";
        let result = extract_font_family_name(bad_data);
        assert!(result.is_none());
    }

    #[test]
    fn test_extract_font_family_name_empty_data() {
        let result = extract_font_family_name(b"");
        assert!(result.is_none());
    }

    #[test]
    fn test_font_config_default_is_empty() {
        let cfg = FontConfig::default();
        assert!(cfg.is_empty());
    }
}
