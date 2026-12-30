//! Font handling for PDF rendering
//!
//! Reads widths, encodings and ToUnicode CMaps, and loads embedded TrueType,
//! OpenType and CFF fonts for glyph outline extraction.

mod cmap;
mod encodings;
mod standard14;

pub(crate) use cmap::parse_to_unicode;
pub(crate) use standard14::{Family, Standard14};

use crate::cff::CffFace;
use crate::diagnostics::{printable, Diagnostics};
use crate::error::{PdfRenderError, Result};
use crate::face::Face;
use crate::glyph::GlyphCosts;
use crate::parser::{FontFile, Objects, PdfDictionary, PdfDocument, PdfObject};
use std::collections::HashMap;
use std::sync::Arc;

/// Largest number of `/W` entries read from one font
const MAX_CID_WIDTHS: usize = 1 << 18;

/// Most tables, and most `cmap` subtables, of an embedded font. Real fonts have
/// about 30 and 10. They are searched one after the other for each glyph.
const MAX_FONT_TABLES: usize = 128;

/// Memory for one entry of a table in [`LoadedFont`], roughly, in bytes
const ENTRY_SIZE: usize = 32;

/// Largest character identifier (ISO 32000-1 Annex C, Table C.1)
const MAX_CID: u32 = 65_535;

/// Simple font encoding type parsed from /Encoding entry.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum SimpleEncoding {
    #[default]
    WinAnsi,
    MacRoman,
    Standard,
    Identity,
}

/// WinAnsiEncoding byte-to-Unicode table (PDF Reference 1.7, Appendix D).
/// Index = byte value (0..=255), value = Unicode codepoint (0 = unmapped).
pub static WIN_ANSI_TABLE: [u16; 256] = [
    // 0x00–0x1F: control chars (unmapped)
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    // 0x20–0x7E: ASCII (direct mapping)
    0x0020, 0x0021, 0x0022, 0x0023, 0x0024, 0x0025, 0x0026, 0x0027, 0x0028, 0x0029, 0x002A, 0x002B,
    0x002C, 0x002D, 0x002E, 0x002F, 0x0030, 0x0031, 0x0032, 0x0033, 0x0034, 0x0035, 0x0036, 0x0037,
    0x0038, 0x0039, 0x003A, 0x003B, 0x003C, 0x003D, 0x003E, 0x003F, 0x0040, 0x0041, 0x0042, 0x0043,
    0x0044, 0x0045, 0x0046, 0x0047, 0x0048, 0x0049, 0x004A, 0x004B, 0x004C, 0x004D, 0x004E, 0x004F,
    0x0050, 0x0051, 0x0052, 0x0053, 0x0054, 0x0055, 0x0056, 0x0057, 0x0058, 0x0059, 0x005A, 0x005B,
    0x005C, 0x005D, 0x005E, 0x005F, 0x0060, 0x0061, 0x0062, 0x0063, 0x0064, 0x0065, 0x0066, 0x0067,
    0x0068, 0x0069, 0x006A, 0x006B, 0x006C, 0x006D, 0x006E, 0x006F, 0x0070, 0x0071, 0x0072, 0x0073,
    0x0074, 0x0075, 0x0076, 0x0077, 0x0078, 0x0079, 0x007A, 0x007B, 0x007C, 0x007D, 0x007E,
    // 0x7F: undefined
    0, // 0x80–0x9F: Windows-1252 extensions
    0x20AC, 0, 0x201A, 0x0192, 0x201E, 0x2026, 0x2020, 0x2021, 0x02C6, 0x2030, 0x0160, 0x2039,
    0x0152, 0, 0x017D, 0, 0, 0x2018, 0x2019, 0x201C, 0x201D, 0x2022, 0x2013, 0x2014, 0x02DC,
    0x2122, 0x0161, 0x203A, 0x0153, 0, 0x017E, 0x0178,
    // 0xA0–0xFF: Latin-1 supplement (direct mapping)
    0x00A0, 0x00A1, 0x00A2, 0x00A3, 0x00A4, 0x00A5, 0x00A6, 0x00A7, 0x00A8, 0x00A9, 0x00AA, 0x00AB,
    0x00AC, 0x00AD, 0x00AE, 0x00AF, 0x00B0, 0x00B1, 0x00B2, 0x00B3, 0x00B4, 0x00B5, 0x00B6, 0x00B7,
    0x00B8, 0x00B9, 0x00BA, 0x00BB, 0x00BC, 0x00BD, 0x00BE, 0x00BF, 0x00C0, 0x00C1, 0x00C2, 0x00C3,
    0x00C4, 0x00C5, 0x00C6, 0x00C7, 0x00C8, 0x00C9, 0x00CA, 0x00CB, 0x00CC, 0x00CD, 0x00CE, 0x00CF,
    0x00D0, 0x00D1, 0x00D2, 0x00D3, 0x00D4, 0x00D5, 0x00D6, 0x00D7, 0x00D8, 0x00D9, 0x00DA, 0x00DB,
    0x00DC, 0x00DD, 0x00DE, 0x00DF, 0x00E0, 0x00E1, 0x00E2, 0x00E3, 0x00E4, 0x00E5, 0x00E6, 0x00E7,
    0x00E8, 0x00E9, 0x00EA, 0x00EB, 0x00EC, 0x00ED, 0x00EE, 0x00EF, 0x00F0, 0x00F1, 0x00F2, 0x00F3,
    0x00F4, 0x00F5, 0x00F6, 0x00F7, 0x00F8, 0x00F9, 0x00FA, 0x00FB, 0x00FC, 0x00FD, 0x00FE, 0x00FF,
];

/// Mapping from character identifiers to glyphs of the embedded font
/// (`/CIDToGIDMap`, ISO 32000-1 §9.7.4.2)
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum CidToGid {
    /// Glyph index = CID
    #[default]
    Identity,
    /// Glyph index by CID. A CID beyond the end has no glyph.
    Map(Vec<u16>),
}

impl CidToGid {
    /// Glyph index for a CID; 0 is the glyph for missing characters (.notdef)
    pub fn gid(&self, cid: u32) -> u16 {
        let index = match self {
            Self::Identity => u16::try_from(cid).ok(),
            Self::Map(gids) => usize::try_from(cid)
                .ok()
                .and_then(|cid| gids.get(cid))
                .copied(),
        };
        index.unwrap_or(0)
    }
}

/// A loaded PDF font with CID→Unicode and CID→glyph-ID mappings
#[derive(Debug, Clone)]
pub struct LoadedFont {
    /// Subtype: "Type1", "TrueType", "Type0", "CIDFontType2", etc.
    pub subtype: String,
    /// Base font name (PDF /BaseFont entry, e.g. "Helvetica")
    pub base_font: String,
    /// Simple font encoding (for Type1/TrueType without ToUnicode)
    pub encoding: SimpleEncoding,
    /// Codes redefined by `/Differences`; `None` for a glyph name that has no
    /// known character
    pub differences: HashMap<u8, Option<char>>,
    /// Character code → text mapping (from ToUnicode CMap). One code may stand
    /// for several characters, as for a ligature.
    pub cid_to_unicode: HashMap<u32, String>,
    /// CID → GID mapping (for embedded fonts)
    pub cid_to_gid: CidToGid,
    /// Embedded font data (if available): TrueType, OpenType or CFF
    pub font_data: Option<Vec<u8>>,
    /// Whether `font_data` is CFF without the tables of an OpenType font
    pub(crate) is_bare_cff: bool,
    /// Whether the outlines of `font_data` are CFF
    has_cff_outlines: bool,
    /// Width table: CID → advance width in glyph units (1000ths of a point)
    pub widths: HashMap<u32, f32>,
    /// Default width for CIDs not in widths table
    pub default_width: f32,
    /// Units per em for the embedded font
    pub units_per_em: u16,
    /// Set if this is one of the 14 standard fonts, not embedded
    pub(crate) standard14: Option<Standard14>,
    /// Whether `widths` comes from font metrics because there is no `/Widths`
    has_fallback_widths: bool,
    /// Bytes read, decoded and stored for this font
    work: usize,
}

impl Default for LoadedFont {
    fn default() -> Self {
        Self {
            subtype: String::new(),
            base_font: String::new(),
            encoding: SimpleEncoding::default(),
            differences: HashMap::new(),
            cid_to_unicode: HashMap::new(),
            cid_to_gid: CidToGid::default(),
            font_data: None,
            is_bare_cff: false,
            has_cff_outlines: false,
            widths: HashMap::new(),
            default_width: 1000.0,
            units_per_em: 1000,
            standard14: None,
            has_fallback_widths: false,
            work: 0,
        }
    }
}

impl LoadedFont {
    /// Load a font from a PDF font dictionary, reporting what cannot be used
    pub fn load(doc: &PdfDocument, font_dict: &PdfDictionary, diagnostics: &Diagnostics) -> Self {
        let objects = doc.objects();
        let subtype = objects.name(font_dict, "Subtype").unwrap_or("").to_string();
        let base_font = objects
            .name(font_dict, "BaseFont")
            .unwrap_or("")
            .to_string();

        let mut work = 0;
        let cid_to_unicode = match doc.decode_stream_entry(font_dict, "ToUnicode", &mut work) {
            Some(Ok(bytes)) => parse_to_unicode(&bytes, diagnostics),
            Some(Err(e)) => {
                diagnostics.font(format!("ToUnicode of {}: {e}", printable(&base_font)));
                HashMap::new()
            }
            None => HashMap::new(),
        };
        let font = LoadedFont {
            subtype,
            base_font,
            cid_to_unicode,
            work,
            ..Self::default()
        };
        let mut font = if font.is_composite() {
            font.load_composite(doc, font_dict, diagnostics)
        } else {
            font.load_simple(doc, font_dict, diagnostics)
        };
        // A few bytes of a CMap or a /W array can stand for many entries.
        let texts: usize = font.cid_to_unicode.values().map(String::len).sum();
        let entries = font.cid_to_unicode.len() + font.widths.len();
        font.work += texts + entries * ENTRY_SIZE + font.base_font.len() + font.subtype.len();
        font
    }

    /// Load a Type 0 font (ISO 32000-1 §9.7)
    fn load_composite(
        mut self,
        doc: &PdfDocument,
        font_dict: &PdfDictionary,
        diagnostics: &Diagnostics,
    ) -> Self {
        let objects = doc.objects();
        let name = printable(&self.base_font);
        match objects.get(font_dict, "Encoding") {
            Some(PdfObject::Name(cmap)) if cmap == "Identity-H" => {}
            Some(PdfObject::Name(cmap)) => diagnostics.unsupported(format!(
                "CMap {} of font {name}; Identity-H is used",
                printable(cmap)
            )),
            _ => diagnostics.unsupported(format!(
                "embedded or missing CMap of font {name}; Identity-H is used"
            )),
        }
        let Some(descendant) = doc.descendant_font_dict(font_dict) else {
            diagnostics.font(format!("font {name} has no descendant font"));
            return self;
        };
        self.load_font_program(doc, descendant, diagnostics);
        self.default_width = objects.real(descendant, "DW").unwrap_or(1000.0) as f32;
        if let Some(widths) = objects.array(descendant, "W") {
            self.work += widths.len() * ENTRY_SIZE;
            self.widths = parse_widths_array(objects, widths, diagnostics);
        }
        self.cid_to_gid = match objects.get(descendant, "CIDToGIDMap") {
            // The map is for TrueType outlines only.
            _ if self.has_cff_outlines => return self,
            None => CidToGid::Identity,
            Some(PdfObject::Name(map)) if map == "Identity" => CidToGid::Identity,
            // An unreadable map gives .notdef glyphs, not plausible wrong ones.
            Some(_) => match doc.decode_stream_entry(descendant, "CIDToGIDMap", &mut self.work) {
                Some(Ok(bytes)) => CidToGid::Map(
                    bytes
                        .chunks_exact(2)
                        .take(MAX_CID as usize + 1)
                        .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                        .collect(),
                ),
                Some(Err(e)) => {
                    diagnostics.font(format!("CIDToGIDMap of font {name}: {e}"));
                    CidToGid::Map(Vec::new())
                }
                None => {
                    diagnostics.font(format!("malformed CIDToGIDMap of font {name}"));
                    CidToGid::Map(Vec::new())
                }
            },
        };
        self
    }

    /// Load a Type 1, TrueType or Type 3 font (ISO 32000-1 §9.6)
    fn load_simple(
        mut self,
        doc: &PdfDocument,
        font_dict: &PdfDictionary,
        diagnostics: &Diagnostics,
    ) -> Self {
        let objects = doc.objects();
        let name = printable(&self.base_font);
        self.load_font_program(doc, font_dict, diagnostics);
        if self.font_data.is_none() {
            self.standard14 = Standard14::from_name(&self.base_font);
        }

        let encoding = objects.get(font_dict, "Encoding");
        let encoding_name = match encoding {
            Some(PdfObject::Name(encoding)) => Some(encoding.as_str()),
            Some(PdfObject::Dictionary(dict)) => {
                self.load_differences(objects, dict, diagnostics);
                objects.name(dict, "BaseEncoding")
            }
            _ => None,
        };
        self.encoding = match encoding_name {
            Some("WinAnsiEncoding") => SimpleEncoding::WinAnsi,
            // Table 114: the base is StandardEncoding for a nonsymbolic font.
            // Without /Encoding it is the font's own, which is the same for
            // the Latin standard fonts.
            None if encoding.is_some() || self.standard14.is_some() => SimpleEncoding::Standard,
            None => SimpleEncoding::WinAnsi,
            Some("MacRomanEncoding") => SimpleEncoding::MacRoman,
            Some("StandardEncoding") => SimpleEncoding::Standard,
            Some(other) => {
                diagnostics.unsupported(format!("encoding {} of font {name}", printable(other)));
                SimpleEncoding::Identity
            }
        };
        // Glyph space of a Type 3 font is defined by its FontMatrix.
        let mut unit = 1.0;
        if self.subtype == "Type3" {
            diagnostics.unsupported("Type 3 fonts are not drawn");
            unit = objects
                .array(font_dict, "FontMatrix")
                .and_then(|matrix| objects.resolve(matrix.first()?)?.as_real())
                .map_or(1.0, |a| a as f32 * 1000.0);
        }
        if let Some(widths) = objects.array(font_dict, "Widths") {
            let first = objects.integer(font_dict, "FirstChar").unwrap_or(0);
            for (code, width) in (first..=255).zip(widths) {
                let width = objects.resolve(width).and_then(PdfObject::as_real);
                if let (Ok(code), Some(width)) = (u32::try_from(code), width) {
                    self.widths.insert(code, width as f32 * unit);
                }
            }
            // Codes outside of FirstChar..LastChar (§9.8.1, Table 122)
            self.default_width = objects
                .dict(font_dict, "FontDescriptor")
                .and_then(|descriptor| objects.real(descriptor, "MissingWidth"))
                .unwrap_or(0.0) as f32;
        } else {
            self.default_width = 0.0;
            self.has_fallback_widths = true;
            self.load_fallback_widths();
            if self.widths.is_empty() {
                diagnostics.font(format!("font {name} has no /Widths; all are taken as 0"));
            }
        }
        self
    }

    /// Fill `widths` without `/Widths`: from the metrics of the standard font,
    /// or else from the embedded font program.
    fn load_fallback_widths(&mut self) {
        let face = self
            .font_data
            .as_deref()
            .and_then(|data| Face::parse(data, 0).ok());
        let mut widths = HashMap::new();
        for code in 0..=255u8 {
            let width = if let Some(font) = self.standard14 {
                self.standard14_width(font, code).map(f32::from)
            } else {
                face.as_ref().and_then(|face| {
                    let glyph = face.glyph_index(self.encoded_char(code)?)?;
                    let advance = face.advance(glyph)?;
                    Some(f32::from(advance) * 1000.0 / f32::from(face.units_per_em()))
                })
            };
            if let Some(width) = width {
                widths.insert(u32::from(code), width);
            }
        }
        self.widths = widths;
    }

    /// Width of the glyph that a standard font shows for `code`
    fn standard14_width(&self, font: Standard14, code: u8) -> Option<u16> {
        let is_win_ansi = self.encoding == SimpleEncoding::WinAnsi || font.is_symbolic();
        if is_win_ansi && !self.differences.contains_key(&code) {
            return font.width(code);
        }
        let character = self.encoded_char(code)?;
        let win_ansi_code = WIN_ANSI_TABLE
            .iter()
            .position(|&c| c != 0 && u32::from(c) == u32::from(character))
            .and_then(|index| u8::try_from(index).ok());
        match win_ansi_code {
            Some(code) => font.width(code),
            None => font.width_beyond_win_ansi(character),
        }
    }

    /// Whether 0 is used as the width of a code because nothing gives one
    pub(crate) fn lacks_metrics(&self, code: u32) -> bool {
        self.has_fallback_widths && !self.widths.is_empty() && !self.widths.contains_key(&code)
    }

    fn load_font_program(
        &mut self,
        doc: &PdfDocument,
        font_dict: &PdfDictionary,
        diagnostics: &Diagnostics,
    ) {
        let name = printable(&self.base_font);
        let Some(descriptor) = doc.objects().dict(font_dict, "FontDescriptor") else {
            return;
        };
        match doc.get_font_file(descriptor, &mut self.work) {
            Ok(None) => {}
            Ok(Some(FontFile::Cff(data))) => match CffFace::parse(&data, None) {
                Ok(face) => {
                    self.units_per_em = face.units_per_em();
                    self.use_charset(&face);
                    self.is_bare_cff = true;
                    self.font_data = Some(data);
                }
                Err(e) => {
                    diagnostics.font(format!("embedded font {name}: {e}"));
                }
            },
            Ok(Some(FontFile::Sfnt(data))) => match Face::parse(&data, 0) {
                Ok(face) if !has_plausible_tables(&face) => {
                    diagnostics.font(format!("embedded font {name} has too many tables"));
                }
                Ok(face) => {
                    if !face.has_truetype_outlines() {
                        match face.cff() {
                            Ok(cff) => self.use_charset(&cff),
                            Err(e) => {
                                diagnostics.font(format!("embedded font {name}: {e}"));
                                return;
                            }
                        }
                    }
                    self.units_per_em = face.units_per_em();
                    self.font_data = Some(data);
                }
                Err(e) => {
                    diagnostics.font(format!("embedded font {name}: {e}"));
                }
            },
            Ok(Some(FontFile::Unsupported(what))) => {
                diagnostics.unsupported(format!("{what} (font {name})"));
            }
            Err(e) => {
                diagnostics.font(format!("embedded font {name}: {e}"));
            }
        }
    }

    /// Take the glyphs of a composite font by the charset of its CFF program.
    fn use_charset(&mut self, face: &CffFace<'_>) {
        self.has_cff_outlines = true;
        self.cid_to_gid = face.cid_to_gid();
        if let CidToGid::Map(map) = &self.cid_to_gid {
            self.work += map.len() * std::mem::size_of::<u16>();
        }
    }

    /// Read `/Differences` (ISO 32000-1 §9.6.6.1, Table 114)
    fn load_differences(
        &mut self,
        objects: &Objects,
        encoding: &PdfDictionary,
        diagnostics: &Diagnostics,
    ) {
        let mut code: Option<u8> = None;
        let differences = objects.array(encoding, "Differences").unwrap_or(&[]);
        self.work += differences.len() * ENTRY_SIZE;
        for item in differences {
            match objects.resolve(item) {
                Some(PdfObject::Name(name)) => {
                    if let Some(current) = code {
                        let character = glyph_name_to_char(name);
                        if character.is_none() && name != ".notdef" {
                            diagnostics.unsupported(format!(
                                "glyph name {} in the encoding of font {}",
                                printable(name),
                                printable(&self.base_font)
                            ));
                        }
                        self.differences.insert(current, character);
                        code = current.checked_add(1);
                    }
                }
                Some(other) => {
                    code = other.as_integer().and_then(|code| u8::try_from(code).ok());
                }
                None => {}
            }
        }
    }

    /// Whether this is a composite (Type 0) font with two-byte codes
    pub fn is_composite(&self) -> bool {
        self.subtype == "Type0"
    }

    /// Text that the ToUnicode CMap gives for a character code
    pub fn cid_to_text(&self, cid: u32) -> Option<&str> {
        self.cid_to_unicode.get(&cid).map(String::as_str)
    }

    /// Get advance width for a CID in glyph units
    pub fn advance_width(&self, cid: u32) -> f32 {
        self.widths.get(&cid).copied().unwrap_or(self.default_width)
    }

    /// Character that the encoding of a simple font assigns to a code
    pub fn encoded_char(&self, code: u8) -> Option<char> {
        match (self.differences.get(&code), self.standard14) {
            (Some(character), _) => *character,
            (None, Some(font)) if font.is_symbolic() => font.character(code),
            (None, _) => Self::simple_byte_to_char(self.encoding, code),
        }
    }

    /// Text for a character code: from the ToUnicode CMap, or else from the
    /// encoding of a simple font
    pub fn text(&self, cid: u32) -> Option<String> {
        if let Some(text) = self.cid_to_text(cid) {
            return Some(text.to_string());
        }
        if self.is_composite() {
            return None;
        }
        let code = u8::try_from(cid).ok()?;
        self.encoded_char(code).map(String::from)
    }

    /// Map a simple-font byte to a Unicode codepoint using this font's encoding.
    pub fn simple_byte_to_char(encoding: SimpleEncoding, byte: u8) -> Option<char> {
        let cp = match encoding {
            SimpleEncoding::WinAnsi => {
                let v = WIN_ANSI_TABLE[byte as usize];
                if v == 0 {
                    return None;
                }
                v as u32
            }
            SimpleEncoding::MacRoman => return encodings::mac_roman(byte),
            SimpleEncoding::Standard => return encodings::standard(byte),
            SimpleEncoding::Identity => byte as u32, // Latin-1 fallback
        };
        char::from_u32(cp)
    }

    /// Whether `simple_byte_to_char` only guesses the character for this code
    pub(crate) fn is_guessed(&self, code: u32) -> bool {
        let redefined = u8::try_from(code).is_ok_and(|code| self.differences.contains_key(&code));
        self.encoding == SimpleEncoding::Identity && code >= 0x80 && !redefined
    }
}

fn has_plausible_tables(face: &Face<'_>) -> bool {
    face.table_count() <= MAX_FONT_TABLES && face.cmap_count() <= MAX_FONT_TABLES
}

/// Largest number of fonts loaded for one page
const MAX_FONTS: usize = 4096;

/// The fonts of a page, loaded on demand
#[derive(Debug, Default)]
pub(crate) struct FontCache {
    /// By the address of the dictionary: forms can give a name another font
    fonts: HashMap<usize, Arc<LoadedFont>>,
    work: usize,
}

impl FontCache {
    /// Get a font. `None`, with a report, if the resource does not exist.
    ///
    /// Many small resources can refer to the same large streams and arrays, so
    /// the work for all fonts together is limited.
    pub(crate) fn get(
        &mut self,
        doc: &PdfDocument,
        resources: &PdfDictionary,
        name: &str,
        diagnostics: &Diagnostics,
    ) -> Result<Option<Arc<LoadedFont>>> {
        let Some(dict) = doc.font_dict(resources, name) else {
            diagnostics.font(format!("font {} is not in the resources", printable(name)));
            return Ok(None);
        };
        let key = std::ptr::from_ref(dict) as usize;
        if let Some(font) = self.fonts.get(&key) {
            return Ok(Some(Arc::clone(font)));
        }
        let font = Arc::new(LoadedFont::load(doc, dict, diagnostics));
        self.work = self.work.saturating_add(font.work);
        self.fonts.insert(key, Arc::clone(&font));
        if self.fonts.len() > MAX_FONTS || self.work > doc.limits().max_decoded_stream_bytes {
            return Err(PdfRenderError::LimitExceeded(
                "the fonts of a page are too large or too many".to_string(),
            ));
        }
        Ok(Some(font))
    }
}

/// Character for a glyph name. Covers names of one letter, `uniXXXX` and
/// `uXXXX` to `uXXXXXX`; the Adobe Glyph List is not included.
fn glyph_name_to_char(name: &str) -> Option<char> {
    let mut chars = name.chars();
    if let (Some(letter), None) = (chars.next(), chars.next()) {
        return letter.is_ascii_alphabetic().then_some(letter);
    }
    if name == "space" {
        return Some(' ');
    }
    let hex = match name.strip_prefix("uni") {
        Some(hex) if hex.len() == 4 => hex,
        _ => name
            .strip_prefix('u')
            .filter(|hex| (4..=6).contains(&hex.len()))?,
    };
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
}

/// Parse PDF "W" widths array format:
///   [first [w0 w1 ... wN]] or [first last w]
fn parse_widths_array(
    objects: &Objects,
    arr: &[PdfObject],
    diagnostics: &Diagnostics,
) -> HashMap<u32, f32> {
    let mut map = HashMap::new();
    let mut budget = MAX_CID_WIDTHS;
    let mut complete = true;
    let mut items = arr.iter().map(|item| objects.resolve(item));
    let cid = |item: Option<&PdfObject>| {
        item.and_then(PdfObject::as_integer)
            .and_then(|cid| u32::try_from(cid).ok())
            .filter(|&cid| cid <= MAX_CID)
    };
    while let Some(first) = items.next() {
        let first = cid(first);
        let (cids, widths): (_, Vec<Option<f64>>) = match items.next().flatten() {
            Some(PdfObject::Array(widths)) => (
                match first {
                    Some(first) => first..=MAX_CID,
                    None => {
                        complete = false;
                        continue;
                    }
                },
                widths
                    .iter()
                    .take(budget)
                    .map(|w| objects.resolve(w).and_then(PdfObject::as_real))
                    .collect(),
            ),
            last => {
                let width = items.next().flatten().and_then(PdfObject::as_real);
                match (first, cid(last)) {
                    (Some(first), Some(last))
                        if first <= last && (last - first) as usize <= budget =>
                    {
                        (first..=last, vec![width; (last - first) as usize + 1])
                    }
                    _ => {
                        complete = false;
                        continue;
                    }
                }
            }
        };
        budget = budget.saturating_sub(widths.len());
        for (cid, width) in cids.zip(widths) {
            match width {
                Some(width) => {
                    map.insert(cid, width as f32);
                }
                None => complete = false,
            }
        }
        if budget == 0 {
            complete = false;
            break;
        }
    }
    if !complete {
        diagnostics.font("a /W array has entries that cannot be used");
    }
    map
}

// ---------------------------------------------------------------------------
// TrueType helpers
// ---------------------------------------------------------------------------

/// Get glyph advance width from TrueType font data, in 1/1000 em
pub fn ttf_advance_width(font_data: &[u8], glyph_id: u16, units_per_em: u16) -> f32 {
    let Ok(face) = Face::parse(font_data, 0) else {
        return 1000.0;
    };
    let advance = face.advance(glyph_id).unwrap_or(units_per_em);
    (f32::from(advance) / f32::from(units_per_em)) * 1000.0
}

/// Get the box around all points of a TrueType glyph, control points included:
/// left, bottom, right, top in design units. `None` if the glyph is empty,
/// damaged or too large to be drawn, and for fonts with CFF outlines.
pub fn ttf_glyph_bbox(font_data: &[u8], glyph_id: u16) -> Option<[f32; 4]> {
    let face = Face::parse(font_data, 0).ok()?;
    GlyphCosts::default().drawable_points(&face, glyph_id)?;
    let bounds = face.outline(glyph_id).ok()??.bounds();
    // In the coordinates of the font, the smaller y is at the bottom.
    Some([bounds.left(), bounds.top(), bounds.right(), bounds.bottom()])
}

#[cfg(test)]
mod tests;
