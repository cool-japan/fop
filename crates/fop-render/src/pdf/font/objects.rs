//! The objects that describe a font in the file.

use super::{flags, written, Metrics, PdfFont, ProgramKind, Source};
use crate::pdf::cidfont::{to_unicode_cmap, width_array, width_value};
use crate::pdf::document::object::{ObjectRef, ObjectWriter, PdfDict, PdfValue, StreamData};
use fop_types::font_metrics::{win_ansi_code, StandardFont};
use fop_types::{FopError, Result};
use std::collections::BTreeMap;
use std::io::Write;

/// Everything that is written about a font.
#[derive(Debug, Clone)]
pub(in crate::pdf) struct FontObjects {
    /// Name with the tag of a subset
    pub base_font: String,
    metrics: Metrics,
    /// Texts by code, ascending
    characters: Vec<(u16, String)>,
    pub kind: ObjectKind,
}

#[derive(Debug, Clone)]
pub(in crate::pdf) enum ObjectKind {
    Standard(StandardFont),
    Embedded(EmbeddedProgram),
}

/// A font program as it is written to the file
#[derive(Debug, Clone)]
pub(in crate::pdf) struct EmbeddedProgram {
    /// A bare CFF program, or a TrueType font file
    pub data: Vec<u8>,
    pub is_cff: bool,
    /// Whether it was reduced to the glyphs in use; then CIDs are glyph numbers
    pub is_subset: bool,
    /// Advance by CID in thousandths of the font size, ascending
    pub widths: Vec<(u16, f64)>,
    pub default_width: f64,
}

impl EmbeddedProgram {
    /// The value of `/W` (ISO 32000-1, 9.7.4.3)
    pub fn width_array(&self) -> Vec<PdfValue> {
        width_array(&self.widths, self.default_width)
    }

    /// Entries of the stream dictionary that depend on the format (table 127)
    pub(super) fn stream_dict(&self) -> PdfDict {
        if self.is_cff {
            PdfDict::new().with("Subtype", PdfValue::name("CIDFontType0C"))
        } else {
            PdfDict::new().with("Length1", self.data.len() as i64)
        }
    }
}

impl FontObjects {
    pub(super) fn new(font: &PdfFont) -> Result<Self> {
        let mut metrics = font.metrics;
        match &font.source {
            Source::Standard(standard, used) => Ok(Self {
                base_font: font.font_name.clone(),
                metrics,
                characters: used.iter().map(|(&b, text)| (b, text.clone())).collect(),
                kind: ObjectKind::Standard(*standard),
            }),
            Source::Embedded(program) => {
                let finished = program.finish().map_err(|error| {
                    let name = &font.font_name;
                    FopError::Font(format!("the font {name} cannot be embedded: {error}"))
                })?;
                // The Latin text font of table 123, or anything else
                let is_latin = |c| win_ansi_code(c).is_some();
                let mut texts = finished.to_unicode.values();
                metrics.flags |= if texts.all(|text| text.chars().all(is_latin)) {
                    flags::NONSYMBOLIC
                } else {
                    flags::SYMBOLIC
                };
                let mut widths: Vec<(u16, f64)> = program
                    .codes
                    .values()
                    .map(|glyph| (glyph.code, glyph.width))
                    .collect();
                widths.sort_by_key(|&(code, _)| code);
                widths.dedup_by_key(|&mut (code, _)| code);
                let tag = finished.tag.map(|tag| tag.map(char::from));
                Ok(Self {
                    base_font: match tag {
                        Some(tag) => format!("{}+{}", String::from_iter(tag), font.font_name),
                        None => font.font_name.clone(),
                    },
                    metrics,
                    characters: finished.to_unicode.into_iter().collect(),
                    kind: ObjectKind::Embedded(EmbeddedProgram {
                        data: finished.data,
                        is_cff: finished.kind == ProgramKind::CffCid,
                        is_subset: finished.tag.is_some(),
                        widths,
                        // An integer (table 117): some viewers use 1000 for another number.
                        default_width: finished
                            .widths
                            .first()
                            .map_or(0.0, |&width| written(width).round()),
                    }),
                })
            }
        }
    }

    /// Gives every code of an embedded font a text: where none is known, the character that
    /// stands for those. PDF/A-2u wants one for all (ISO 19005-2, 6.2.11.7.2).
    pub fn say_all_texts(&mut self) {
        let ObjectKind::Embedded(program) = &self.kind else {
            return;
        };
        let known: BTreeMap<u16, String> = std::mem::take(&mut self.characters)
            .into_iter()
            .filter(|(_, text)| !text.is_empty())
            .collect();
        let unknown = (program.widths.iter()).map(|&(code, _)| (code, "\u{FFFD}".to_string()));
        let mut all: BTreeMap<u16, String> = unknown.collect();
        all.extend(known);
        self.characters = all.into_iter().collect();
    }

    /// Whether a code stands for one of the values that are no characters
    pub fn has_text_without_meaning(&self) -> bool {
        let mut texts = self.characters.iter().map(|(_, text)| text);
        texts.any(|text| text.contains(['\0', '\u{FEFF}', '\u{FFFE}']))
    }

    /// The embedded font program, `None` for a standard font
    pub fn program(&self) -> Option<&EmbeddedProgram> {
        match &self.kind {
            ObjectKind::Standard(_) => None,
            ObjectKind::Embedded(program) => Some(program),
        }
    }

    /// Write the font and return its dictionary object, which is `target` if pages refer
    /// to that already.
    ///
    /// `cid_set` is the content of a `/CIDSet` stream, if there is to be one.
    pub fn write<W: Write>(
        &self,
        writer: &mut ObjectWriter<W>,
        target: Option<ObjectRef>,
        cid_set: Option<&[u8]>,
    ) -> Result<ObjectRef> {
        let stream = |writer: &mut ObjectWriter<W>, dict, data: &[u8]| {
            let target = writer.allocate();
            writer.write_stream(target, dict, data, StreamData::Compressible)?;
            Ok::<_, fop_types::FopError>(target)
        };
        let file = match self.program() {
            Some(program) => Some(stream(writer, program.stream_dict(), &program.data)?),
            None => None,
        };
        let mut descriptor_dict = self.descriptor(file);
        if let Some(cid_set) = cid_set {
            descriptor_dict.insert("CIDSet", stream(writer, PdfDict::new(), cid_set)?);
        }
        let to_unicode = match self.to_unicode() {
            Some(cmap) => Some(stream(writer, PdfDict::new(), cmap.as_bytes())?),
            None => None,
        };
        let descriptor = writer.allocate();
        writer.write_dict(descriptor, descriptor_dict)?;
        let descendant = writer.allocate();
        writer.write(descendant, &self.widths_or_descendant(descriptor))?;
        let font = target.unwrap_or_else(|| writer.allocate());
        writer.write_dict(font, self.font_dict(descriptor, descendant, to_unicode))?;
        Ok(font)
    }

    /// The font descriptor (ISO 32000-1, 9.8)
    pub(super) fn descriptor(&self, file: Option<ObjectRef>) -> PdfDict {
        let metrics = &self.metrics;
        let bbox = metrics.bbox.iter().map(|&edge| edge.into()).collect();
        let mut dict = PdfDict::of_type("FontDescriptor")
            .with("FontName", PdfValue::name(&self.base_font))
            .with("Flags", i64::from(metrics.flags))
            .with("FontBBox", PdfValue::Array(bbox))
            .with("ItalicAngle", f64::from(metrics.italic_angle))
            .with("Ascent", metrics.ascent)
            .with("Descent", metrics.descent)
            .with("CapHeight", metrics.cap_height)
            .with("StemV", i32::from(metrics.stem_v));
        if let Some((program, file)) = self.program().zip(file) {
            let key = if program.is_cff {
                "FontFile3"
            } else {
                "FontFile2"
            };
            dict.insert(key, file);
        }
        dict
    }

    /// The font dictionary: a Type 0 font for an embedded program, whose descendant
    /// is `descendant`, or a Type 1 font with an array of widths for a standard one.
    pub(super) fn font_dict(
        &self,
        descriptor: ObjectRef,
        descendant: ObjectRef,
        to_unicode: Option<ObjectRef>,
    ) -> PdfDict {
        let font = PdfDict::of_type("Font");
        let mut dict = match &self.kind {
            ObjectKind::Standard(standard) => {
                let dict = font
                    .with("Subtype", PdfValue::name("Type1"))
                    .with("BaseFont", PdfValue::name(&self.base_font))
                    .with("FirstChar", 32)
                    .with("LastChar", 255)
                    .with("Widths", descendant)
                    .with("FontDescriptor", descriptor);
                // ISO 32000-1, 9.6.6.1: a symbolic font keeps its built-in encoding.
                if standard.is_symbolic() {
                    dict
                } else {
                    dict.with("Encoding", PdfValue::name("WinAnsiEncoding"))
                }
            }
            ObjectKind::Embedded(program) => {
                // ISO 32000-1, table 121
                let suffix = if program.is_cff { "-Identity-H" } else { "" };
                font.with("Subtype", PdfValue::name("Type0"))
                    .with(
                        "BaseFont",
                        PdfValue::name(format!("{}{suffix}", self.base_font)),
                    )
                    .with("Encoding", PdfValue::name("Identity-H"))
                    .with("DescendantFonts", vec![descendant.into()])
            }
        };
        if let Some(to_unicode) = to_unicode {
            dict.insert("ToUnicode", to_unicode);
        }
        dict
    }

    /// The CIDFont dictionary of an embedded font, or the array of the widths of a
    /// standard font.
    pub(super) fn widths_or_descendant(&self, descriptor: ObjectRef) -> PdfValue {
        let program = match &self.kind {
            ObjectKind::Standard(font) => {
                let widths = font.widths();
                let numbers = widths[32..].iter().map(|&width| i32::from(width).into());
                return PdfValue::Array(numbers.collect());
            }
            ObjectKind::Embedded(program) => program,
        };
        let subtype = if program.is_cff {
            "CIDFontType0"
        } else {
            "CIDFontType2"
        };
        let system = PdfDict::new()
            .with("Registry", PdfValue::text("Adobe"))
            .with("Ordering", PdfValue::text("Identity"))
            .with("Supplement", 0);
        let mut dict = PdfDict::of_type("Font")
            .with("Subtype", PdfValue::name(subtype))
            .with("BaseFont", PdfValue::name(&self.base_font))
            .with("CIDSystemInfo", system)
            .with("FontDescriptor", descriptor)
            .with("DW", width_value(program.default_width))
            .with("W", program.width_array());
        if !program.is_cff {
            dict.insert("CIDToGIDMap", PdfValue::name("Identity"));
        }
        dict.into()
    }

    /// The ToUnicode CMap; none for a font in WinAnsiEncoding, which every reader
    /// knows.
    pub(super) fn to_unicode(&self) -> Option<String> {
        match &self.kind {
            ObjectKind::Standard(font) if !font.is_symbolic() => None,
            ObjectKind::Standard(_) => Some(to_unicode_cmap(&self.characters, 1)),
            ObjectKind::Embedded(_) => Some(to_unicode_cmap(&self.characters, 2)),
        }
    }
}
