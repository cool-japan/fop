//! What the index knows about a face without loading it

use super::coverage::{Colors, Coverage};
use super::names::FaceNames;
use super::normalise;
use super::sfnt::{font_by_tables, malformed, u16_at, Directory, FontData, Reader};
use crate::{FontMetrics, FontTriplet, LoadedFace, Slant, Stretch};
use fop_types::StopReason;
use std::fmt;
use std::io::Result;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

/// Largest `name` table that is read; there is one per face of a collection
const MAX_NAME_TABLE: u32 = 4 << 20;
/// Largest `OS/2` or `head` table that is read. The defined ones have 100 bytes.
const MAX_SMALL_TABLE: u32 = 1 << 16;

/// Where the bytes of a font are
#[derive(Clone, PartialEq, Eq)]
pub enum FontSource {
    /// A file, which must stay unchanged while the font is in use
    File(PathBuf),
    /// Bytes that the caller has already
    Memory(Arc<[u8]>),
}

impl fmt::Debug for FontSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::File(path) => write!(f, "File({path:?})"),
            Self::Memory(bytes) => write!(f, "Memory({} bytes)", bytes.len()),
        }
    }
}

/// How a font came into the index, in the order of precedence
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Origin {
    /// The caller named the file or gave its bytes
    Explicit,
    /// Found in a directory that the caller named
    Directory,
    /// Installed on this machine
    System,
}

/// One face in the index
#[derive(Debug)]
pub struct FaceRecord {
    /// Names of the family in all languages, as the font writes them. The first
    /// one is the best for display.
    pub families: Vec<Box<str>>,
    /// Names of the single face, such as "Lato Bold" and "Lato-Bold"
    pub full_names: Vec<Box<str>>,
    /// From 1 to 1000; 400 is normal and 700 bold
    pub weight: u16,
    /// Width of the letters
    pub stretch: Stretch,
    /// Inclination of the letters
    pub slant: Slant,
    /// How the font came into the index
    pub origin: Origin,
    /// Position of the face in a collection, 0 for other files
    pub index: u32,
    /// Whether the font is variable. Only its default instance is used.
    pub variable: bool,
    /// Whether a document may contain the outlines: the licence (`fsType` of the
    /// font) allows it, and they are in a table that PDF knows, so not only in `CFF2`
    /// or `VARC`
    pub embeddable: bool,
    /// Whether the letters have serifs, if the font or its name says so
    pub serif: Option<bool>,
    /// Whether all letters have the same width, if the font or its name says so
    pub fixed_pitch: Option<bool>,
    colors: Colors,
    data: Arc<FontData>,
    offset: u32,
    coverage: OnceLock<Coverage>,
    metrics: OnceLock<FontMetrics>,
    loaded: OnceLock<Option<Arc<LoadedFace>>>,
}

impl FaceRecord {
    /// The faces of a file. A damaged face of a collection does not hide the
    /// others, but the first error is returned as well. `before_each` is called
    /// before the work on each face and can stop the job.
    pub(super) fn read_all(
        data: &Arc<FontData>,
        origin: Origin,
        before_each: impl Fn() -> std::result::Result<(), StopReason>,
    ) -> std::result::Result<(Vec<Self>, Result<()>), StopReason> {
        let mut records = Vec::new();
        let mut result = Ok(());
        let opened = data
            .reader()
            .and_then(|mut reader| Ok((reader.faces()?, reader)));
        let (offsets, mut reader) = match opened {
            Ok(opened) => opened,
            Err(error) => return Ok((records, Err(error))),
        };
        for (index, offset) in (0..).zip(offsets) {
            before_each()?;
            match Self::read(data, &mut reader, index, offset, origin) {
                Ok(record) => records.push(record),
                Err(error) => result = result.and(Err(error)),
            }
        }
        Ok((records, result))
    }

    /// The face `index` under the name, weight and slant that the caller gives it.
    pub(super) fn read_mapped(
        data: &Arc<FontData>,
        index: u32,
        name: &FontTriplet,
    ) -> Result<Self> {
        let mut reader = data.reader()?;
        let offset = usize::try_from(index)
            .ok()
            .and_then(|index| reader.faces().map(|f| f.get(index).copied()).transpose())
            .ok_or_else(|| malformed("the collection has no such face"))??;
        let mut record = Self::read(data, &mut reader, index, offset, Origin::Explicit)?;
        record.families = vec![name.family.as_str().into()];
        record.full_names.clear();
        record.weight = name.weight.clamp(1, 1000);
        record.slant = name.slant;
        record.stretch = Stretch::Normal;
        Ok(record)
    }

    fn read(
        data: &Arc<FontData>,
        reader: &mut Reader<'_>,
        index: u32,
        offset: u32,
        origin: Origin,
    ) -> Result<Self> {
        let directory = reader.directory(offset)?;
        for tag in [b"cmap", b"head", b"hhea", b"hmtx", b"maxp"] {
            if !directory.has(reader, tag) {
                let tag = String::from_utf8_lossy(tag);
                return Err(malformed(&format!(
                    "the table \"{tag}\" is missing or incomplete"
                )));
            }
        }
        let has = |tag| directory.has(reader, tag);
        if !(has(b"glyf") && has(b"loca") || has(b"CFF ") || has(b"CFF2")) {
            return Err(malformed("the font has no outlines, only pictures"));
        }
        let static_outlines = !has(b"VARC") && (has(b"glyf") && has(b"loca") || has(b"CFF "));
        let colors = if has(b"COLR") || has(b"sbix") || has(b"CBDT") {
            Colors::Pixels
        } else if has(b"SVG ") {
            Colors::Unused
        } else {
            Colors::None
        };
        let names = reader.table(&directory, b"name", MAX_NAME_TABLE)?;
        let names = FaceNames::read(&names);
        let style = Style::read(reader, &directory)?;
        let mut families = names.families;
        if families.is_empty() {
            families.extend(data.file_name());
        }
        Ok(Self {
            serif: style.serif.or_else(|| serif_by_name(&families)),
            fixed_pitch: style.fixed_pitch.or_else(|| pitch_by_name(&families)),
            families,
            full_names: names.full_names,
            weight: style.weight,
            stretch: style.stretch,
            slant: style.slant,
            origin,
            index,
            variable: directory.has(reader, b"fvar"),
            embeddable: style.embeddable && static_outlines,
            colors,
            data: Arc::clone(data),
            offset,
            coverage: OnceLock::new(),
            metrics: OnceLock::new(),
            loaded: OnceLock::new(),
        })
    }

    pub(crate) fn coverage(&self) -> &Coverage {
        self.coverage.get_or_init(|| {
            font_by_tables(&self.data, self.offset)
                .map(|font| Coverage::of(&font, self.colors))
                .unwrap_or_default()
        })
    }

    pub(super) fn metrics(&self) -> FontMetrics {
        *self.metrics.get_or_init(|| {
            font_by_tables(&self.data, self.offset)
                .map(|font| FontMetrics::of_font(&font))
                .unwrap_or_default()
        })
    }

    pub(super) fn load(&self) -> Option<Arc<LoadedFace>> {
        self.loaded
            .get_or_init(|| {
                let bytes = Arc::clone(self.data.complete()?);
                LoadedFace::new(bytes, self.index).map(Arc::new)
            })
            .clone()
    }

    /// Whether the font shows placeholders for all characters, such as "Last
    /// Resort" and "Adobe Blank".
    pub(crate) fn is_placeholder(&self) -> bool {
        self.families.iter().any(|name| {
            let name = normalise(name);
            name.contains("blank") || name.contains("last") && name.contains("resort")
        })
    }
}

/// What the tables `OS/2` and `head` say about the style and the licence
struct Style {
    weight: u16,
    stretch: Stretch,
    slant: Slant,
    embeddable: bool,
    serif: Option<bool>,
    fixed_pitch: Option<bool>,
}

impl Style {
    fn read(reader: &mut Reader<'_>, directory: &Directory) -> Result<Self> {
        let os2 = reader.table(directory, b"OS/2", MAX_SMALL_TABLE)?;
        // The first version of the table has 68 bytes on Apple systems.
        if os2.len() >= 68 {
            return Ok(Self::of_os2(&os2));
        }
        let head = reader.table(directory, b"head", MAX_SMALL_TABLE)?;
        let mac_style = u16_at(&head, 44);
        let has = |bit: u16| mac_style & 1 << bit != 0;
        Ok(Self {
            weight: if has(0) { 700 } else { 400 },
            slant: if has(1) { Slant::Italic } else { Slant::Normal },
            stretch: match (has(5), has(6)) {
                (true, false) => Stretch::Condensed,
                (false, true) => Stretch::Expanded,
                _ => Stretch::Normal,
            },
            embeddable: true,
            serif: None,
            fixed_pitch: None,
        })
    }

    fn of_os2(os2: &[u8]) -> Self {
        let (version, fs_type, selection) = (u16_at(os2, 0), u16_at(os2, 8), u16_at(os2, 62));
        // Restricted, unless an older font also has a bit that allows more; or
        // only bitmaps may be embedded.
        let restricted = fs_type & 0x0002 != 0 && fs_type & 0x000C == 0;
        let bitmaps_only = version >= 2 && fs_type & 0x0200 != 0;
        Self {
            weight: match u16_at(os2, 4) {
                0 => 400,
                // Old fonts count from 1 to 9
                class @ 1..=9 => class * 100,
                class => class.min(1000),
            },
            stretch: Stretch::from_width_class(u16_at(os2, 6)),
            slant: if version >= 4 && selection & 1 << 9 != 0 {
                Slant::Oblique
            } else if selection & 1 != 0 {
                Slant::Italic
            } else {
                Slant::Normal
            },
            embeddable: !(restricted || bitmaps_only),
            serif: serif_by_class(os2),
            fixed_pitch: pitch_by_class(os2),
        }
    }
}

/// PANOSE for Latin text (family kind 2, serif style), then `sFamilyClass`
fn serif_by_class(os2: &[u8]) -> Option<bool> {
    let byte = |at: usize| os2.get(at).copied().unwrap_or(0);
    match (byte(32), byte(33)) {
        (2, 2..=10) => return Some(true),
        (2, 11..=15) => return Some(false),
        _ => {}
    }
    match byte(30) {
        1..=5 | 7 => Some(true),
        8 => Some(false),
        _ => None,
    }
}

/// The proportion of PANOSE for Latin text: 9 is monospaced, and 0 and 1 say nothing
fn pitch_by_class(os2: &[u8]) -> Option<bool> {
    let byte = |at: usize| os2.get(at).copied().unwrap_or(0);
    (byte(32) == 2 && byte(35) > 1).then(|| byte(35) == 9)
}

fn pitch_by_name(families: &[Box<str>]) -> Option<bool> {
    let is_fixed = |name: &str| {
        let name = normalise(name);
        let has = |word: &str| name.contains(word);
        has("mono") && !has("monotype") || has("courier") || has("typewriter")
    };
    families.iter().any(|name| is_fixed(name)).then_some(true)
}

fn serif_by_name(families: &[Box<str>]) -> Option<bool> {
    families.iter().find_map(|name| {
        let name = normalise(name);
        let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
        if has(&["sans", "gothic", "ゴシック"]) {
            Some(false)
        } else if has(&["serif", "mincho", "明朝", "times"]) {
            Some(true)
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os2(fields: &[(usize, u16)]) -> Vec<u8> {
        let mut table = vec![0; 96];
        for &(at, value) in fields {
            table[at..at + 2].copy_from_slice(&value.to_be_bytes());
        }
        table
    }

    /// OpenType, OS/2: fsType. Bits 1 to 3 are permissions, bit 9 allows bitmaps
    /// only; version 0 and 1 did not have the latter.
    #[test]
    fn licences_that_forbid_embedding() {
        for (version, fs_type, allowed) in [
            (4, 0x0000, true),
            (4, 0x0002, false),
            (4, 0x0004, true),
            (4, 0x0008, true),
            (2, 0x0006, true),
            (4, 0x0100, true),
            (4, 0x0200, false),
            (1, 0x0200, true),
        ] {
            let style = Style::of_os2(&os2(&[(0, version), (8, fs_type)]));
            assert_eq!(style.embeddable, allowed, "{version} {fs_type:#x}");
        }
    }

    #[test]
    fn weights_and_slants_of_os2() {
        for (class, weight) in [(0, 400), (4, 400), (7, 700), (350, 350), (2000, 1000)] {
            assert_eq!(Style::of_os2(&os2(&[(4, class)])).weight, weight);
        }
        for (version, selection, slant) in [
            (4, 0x0040, Slant::Normal),
            (4, 0x0001, Slant::Italic),
            (4, 0x0201, Slant::Oblique),
            (3, 0x0201, Slant::Italic),
        ] {
            let style = Style::of_os2(&os2(&[(0, version), (62, selection)]));
            assert_eq!(style.slant, slant, "{version} {selection:#x}");
        }
    }

    /// OpenType, OS/2: the fourth digit of PANOSE is the proportion.
    #[test]
    fn pitch_by_class_and_by_name() {
        assert_eq!(
            pitch_by_class(&os2(&[(32, 0x020B), (34, 0x0609)])),
            Some(true)
        );
        assert_eq!(
            pitch_by_class(&os2(&[(32, 0x020B), (34, 0x0604)])),
            Some(false)
        );
        assert_eq!(pitch_by_class(&os2(&[(32, 0x020B)])), None);
        // Another meaning in other kinds of fonts
        assert_eq!(pitch_by_class(&os2(&[(32, 0x0300), (34, 0x0609)])), None);
        assert_eq!(pitch_by_name(&["Nimbus Mono PS".into()]), Some(true));
        assert_eq!(pitch_by_name(&["Monotype Corsiva".into()]), None);
        assert_eq!(pitch_by_name(&["Lato".into()]), None);
    }

    #[test]
    fn serifs_by_class_and_by_name() {
        assert_eq!(serif_by_class(&os2(&[(32, 0x020B)])), Some(false));
        assert_eq!(serif_by_class(&os2(&[(32, 0x0202)])), Some(true));
        assert_eq!(serif_by_class(&os2(&[(30, 0x0800)])), Some(false));
        assert_eq!(serif_by_class(&os2(&[])), None);
        let named = |name: &str| serif_by_name(&[name.into()]);
        assert_eq!(named("ＭＳ 明朝"), Some(true));
        assert_eq!(named("Noto Sans Serif Mix"), Some(false));
        assert_eq!(named("Lato"), None);
    }
}
