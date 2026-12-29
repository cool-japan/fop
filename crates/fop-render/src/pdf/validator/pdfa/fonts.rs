//! Rules about fonts (part 1, 6.3; parts 2 and 3, 6.2.11)

use std::collections::{BTreeMap, BTreeSet};

use super::{Checker, Rule};
use crate::pdf::document::object::{PdfDict, PdfValue};
use crate::pdf::document::parse::{ContentItem, SyntaxReader};
use crate::pdf::font::{CffWidths, TrueTypeProgram};

/// How the content uses a font
#[derive(Debug)]
pub(super) struct FontUse<'a> {
    pub font: &'a PdfDict,
    /// Its number in the order of their first use
    pub order: usize,
    pub codes: BTreeSet<u16>,
    /// Whether any text in it is painted
    pub is_visible: bool,
}

/// What a font program says about its glyphs, for which there are CIDs
struct Glyphs {
    /// The glyph and the width in thousandths of the font size, by CID
    by_cid: Box<dyn Fn(u16) -> Option<(u32, f64)>>,
    /// All CIDs that it has
    all: BTreeSet<u16>,
}

fn true_type_glyphs(data: &[u8], map: Option<Vec<u8>>) -> Option<Glyphs> {
    let program = TrueTypeProgram::parse(data).ok()?;
    let scale = 1000.0 / f64::from(program.units_per_em);
    let widths: Vec<f64> = (0..program.glyph_count)
        .map(|glyph| program.advance(glyph).map_or(f64::NAN, f64::from) * scale)
        .collect();
    let count = program.glyph_count;
    let glyph = move |cid: u16| match &map {
        None => Some(cid),
        Some(map) => {
            let at = usize::from(cid) * 2;
            let pair = map.get(at..at + 2)?;
            Some(u16::from_be_bytes([pair[0], pair[1]]))
        }
    };
    let all = (0..=u16::MAX).filter(|cid| glyph(*cid).is_some_and(|glyph| glyph < count));
    Some(Glyphs {
        all: all.collect(),
        by_cid: Box::new(move |cid| {
            let glyph = glyph(cid)?;
            let width = widths.get(usize::from(glyph))?;
            Some((glyph.into(), *width))
        }),
    })
}

fn cff_glyphs(data: &[u8], codes: &BTreeSet<u16>) -> Option<Glyphs> {
    let program = CffWidths::new(data)?;
    let used: BTreeMap<u16, (u32, f64)> = (codes.iter())
        .filter_map(|cid| Some((*cid, (program.glyph(*cid)?.to_u32(), program.of(*cid)?))))
        .collect();
    Some(Glyphs {
        all: program.cids(),
        by_cid: Box::new(move |cid| used.get(&cid).copied()),
    })
}

/// Whether a name begins with the tag of a subset (ISO 32000-1, 9.6.4)
fn is_subset(name: &str) -> bool {
    let tag = name.split_once('+').map(|(tag, _)| tag);
    tag.is_some_and(|tag| tag.len() == 6 && tag.bytes().all(|byte| byte.is_ascii_uppercase()))
}

/// The texts of the codes in a ToUnicode CMap (ISO 32000-1, 9.10.3)
pub(in crate::pdf::validator) fn unicode_map(cmap: &[u8]) -> BTreeMap<u32, String> {
    let number = |value: &PdfValue| {
        let bytes = value.as_bytes()?;
        Some(bytes.iter().fold(0_u32, |n, b| n << 8 | u32::from(*b)))
    };
    let units = |value: &PdfValue| -> Option<Vec<u16>> {
        let pairs = value.as_bytes()?.chunks_exact(2);
        Some(
            pairs
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect(),
        )
    };
    let mut texts = BTreeMap::new();
    let mut operands = Vec::new();
    let mut reader = SyntaxReader::new(cmap, 0);
    while let Ok(Some(item)) = reader.content_item() {
        let operator = match item {
            ContentItem::Operand(operand) => {
                operands.push(operand);
                continue;
            }
            ContentItem::Operator(operator) => operator,
        };
        let used = std::mem::take(&mut operands);
        match operator.as_str() {
            "endbfchar" => {
                for pair in used.chunks_exact(2) {
                    if let (Some(code), Some(text)) = (number(&pair[0]), units(&pair[1])) {
                        texts.insert(code, String::from_utf16_lossy(&text));
                    }
                }
            }
            "endbfrange" => {
                for range in used.chunks_exact(3) {
                    let (Some(first), Some(last)) = (number(&range[0]), number(&range[1])) else {
                        continue;
                    };
                    for (index, code) in
                        (first..=last.min(first.saturating_add(0xFFFF))).enumerate()
                    {
                        let text = match &range[2] {
                            PdfValue::Array(texts) => texts.get(index).and_then(units),
                            text => units(text).map(|mut text| {
                                if let Some(last) = text.last_mut() {
                                    *last = last.wrapping_add(index as u16);
                                }
                                text
                            }),
                        };
                        if let Some(text) = text {
                            texts.insert(code, String::from_utf16_lossy(&text));
                        }
                    }
                }
            }
            _ => {}
        }
    }
    texts
}

impl<'a> Checker<'a> {
    pub(super) fn check_font(&mut self, used: &FontUse<'a>) {
        let file = self.file;
        let font = used.font;
        let name = self.name(font, "BaseFont");
        let subtype = self.name(font, "Subtype");
        let what = format!("the font {}", name.unwrap_or("without a name"));
        let is_font = self.name(font, "Type") == Some("Font");
        let kinds = ["Type0", "Type1", "MMType1", "TrueType", "Type3"];
        if !is_font || name.is_none() || !subtype.is_some_and(|kind| kinds.contains(&kind)) {
            self.found.add(
                Rule::FontDictionary,
                format!("{what} has no /Type, /BaseFont or known /Subtype"),
            );
            return;
        }
        if self.level.needs_unicode() {
            self.check_unicode(used, &what);
        }
        if subtype != Some("Type0") {
            let descriptor = file.dict(font, "FontDescriptor");
            let program = descriptor.and_then(|descriptor| self.program(descriptor));
            if program.is_none() && used.is_visible && subtype != Some("Type3") {
                self.found
                    .add(Rule::FontEmbedded, format!("{what} is not embedded"));
            }
            return;
        }
        let descendants = file
            .get(font, "DescendantFonts")
            .and_then(PdfValue::as_array);
        let descendant = descendants.and_then(|fonts| file.resolve(fonts.first()?)?.as_dict());
        let Some(descendant) = descendant else {
            self.found
                .add(Rule::FontDictionary, format!("{what} has no descendant"));
            return;
        };
        self.check_cid_font(used, descendant, &what);
    }

    /// The key and the data of the font program
    fn program(&self, descriptor: &'a PdfDict) -> Option<(&'static str, Vec<u8>)> {
        let keys = ["FontFile", "FontFile2", "FontFile3"].into_iter();
        let mut found = keys.filter_map(|key| {
            let stream = self.file.stream(descriptor.get(key)?)?;
            Some((key, self.file.decode(stream).ok()??))
        });
        found.next()
    }

    fn check_cid_font(&mut self, used: &FontUse<'a>, font: &'a PdfDict, what: &str) {
        let file = self.file;
        let encoding = used.font.get("Encoding");
        let encoding_name = encoding.and_then(|encoding| file.resolve(encoding)?.as_name());
        let is_identity = matches!(encoding_name, Some("Identity-H" | "Identity-V"));
        let is_embedded = encoding.is_some_and(|encoding| file.stream(encoding).is_some());
        // The names of table 118 of ISO 32000-1 end with the direction of the writing.
        let is_predefined = encoding_name.is_some_and(|name| {
            matches!(name, "H" | "V") || name.ends_with("-H") || name.ends_with("-V")
        });
        if !is_embedded && !is_predefined {
            self.found.add(
                Rule::CMap,
                format!("the CMap of {what} is neither predefined nor in the file"),
            );
        }
        let system = file.dict(font, "CIDSystemInfo");
        let ordering = system.and_then(|system| file.get(system, "Ordering")?.as_bytes());
        let is_complete = system.is_some_and(|system| {
            (["Registry", "Ordering", "Supplement"].iter())
                .all(|key| file.get(system, key).is_some())
        });
        let is_other = is_predefined && !is_identity && ordering == Some(b"Identity");
        if !is_complete || is_other {
            self.found.add(
                Rule::CidSystem,
                format!("/CIDSystemInfo of {what} is not complete or not that of its CMap"),
            );
        }
        let descriptor = file.dict(font, "FontDescriptor");
        let program = descriptor.and_then(|descriptor| self.program(descriptor));
        let Some((key, data)) = program else {
            if used.is_visible {
                self.found
                    .add(Rule::FontEmbedded, format!("{what} is not embedded"));
            }
            return;
        };
        let is_true_type = self.name(font, "Subtype") == Some("CIDFontType2");
        if is_true_type != (key == "FontFile2") {
            self.found.add(
                Rule::FontEmbedded,
                format!("{what} is embedded as another kind of font"),
            );
            return;
        }
        let map = font.get("CIDToGIDMap");
        let map_stream = map.and_then(|map| file.stream(map));
        let map_name = map.and_then(|map| file.resolve(map)?.as_name());
        if is_true_type && map_stream.is_none() && map_name != Some("Identity") {
            self.found
                .add(Rule::CidToGid, format!("{what} has no /CIDToGIDMap"));
        }
        let glyphs = if is_true_type {
            let map = map_stream.and_then(|stream| file.decode(stream).ok()?);
            true_type_glyphs(&data, map)
        } else {
            cff_glyphs(&data, &used.codes)
        };
        let Some(glyphs) = glyphs else {
            self.found.add(
                Rule::FontEmbedded,
                format!("the font program of {what} cannot be read"),
            );
            return;
        };
        let subset = self.name(font, "BaseFont").is_some_and(is_subset);
        if let Some(descriptor) = descriptor {
            self.check_cid_set(descriptor, &glyphs.all, subset, what);
        }
        if is_identity {
            self.check_glyphs(used, font, &glyphs, what);
        }
    }

    /// `/CIDSet` has a bit for each CID of the program, from the high bit of the first byte on.
    fn check_cid_set(
        &mut self,
        descriptor: &'a PdfDict,
        all: &BTreeSet<u16>,
        is_subset: bool,
        what: &str,
    ) {
        let Some(value) = descriptor.get("CIDSet") else {
            if is_subset && self.level.part() == 1 {
                self.found
                    .add(Rule::CidSet, format!("{what} is a subset without /CIDSet"));
            }
            return;
        };
        let stream = self.file.stream(value);
        let bits = stream.and_then(|stream| self.file.decode(stream).ok()?);
        let bits = bits.unwrap_or_default();
        let bits = bits.iter().enumerate().flat_map(|(at, byte)| {
            let set = (0..8).filter(move |bit| byte & (0x80 >> bit) != 0);
            set.map(move |bit| at * 8 + bit)
        });
        let given: BTreeSet<usize> = bits.collect();
        if given != all.iter().copied().map(usize::from).collect() {
            self.found.add(
                Rule::CidSet,
                format!("/CIDSet of {what} does not have the glyphs of the font program"),
            );
        }
    }

    fn check_glyphs(&mut self, used: &FontUse<'a>, font: &'a PdfDict, glyphs: &Glyphs, what: &str) {
        let file = self.file;
        let default = file.get(font, "DW").and_then(PdfValue::as_number);
        let default = default.unwrap_or(1000.0);
        let widths = self.widths(font);
        let mut wrong = (0, 0, 0);
        for cid in &used.codes {
            let Some((glyph, width)) = (glyphs.by_cid)(*cid) else {
                wrong.0 += 1;
                continue;
            };
            wrong.1 += usize::from(glyph == 0);
            let given = widths.get(cid).copied().unwrap_or(default);
            // The standards leave the precision to 1/1000 of the font size.
            let differs = (given - width).abs() > 1.0 || width.is_nan();
            wrong.2 += usize::from(differs && used.is_visible);
        }
        for (rule, count, problem) in [
            (Rule::Glyph, wrong.0, "codes without a glyph in the program"),
            (Rule::Notdef, wrong.1, "codes for .notdef"),
            (Rule::Widths, wrong.2, "glyphs with another width in /W"),
        ] {
            if count > 0 {
                self.found
                    .add(rule, format!("{what} has {count} {problem}"));
            }
        }
    }

    /// The value of `/W` (ISO 32000-1, 9.7.4.3)
    fn widths(&self, font: &'a PdfDict) -> BTreeMap<u16, f64> {
        let file = self.file;
        let array = file.get(font, "W").and_then(PdfValue::as_array);
        let mut parts = array.unwrap_or_default().iter();
        let parts = &mut parts;
        let mut widths = BTreeMap::new();
        let number = |value: &PdfValue| file.resolve(value).and_then(PdfValue::as_number);
        while let (Some(first), Some(second)) = (parts.next(), parts.next()) {
            let Some(first) = number(first) else { break };
            match file.resolve(second) {
                Some(PdfValue::Array(list)) => {
                    let numbered = list.iter().zip(first as u32..);
                    widths.extend(numbered.filter_map(|(width, cid)| {
                        Some((u16::try_from(cid).ok()?, number(width)?))
                    }));
                }
                last => {
                    let last = last.and_then(PdfValue::as_number);
                    let width = parts.next().and_then(number);
                    let (Some(last), Some(width)) = (last, width) else {
                        break;
                    };
                    widths.extend((first as u16..=last as u16).map(|cid| (cid, width)));
                }
            }
        }
        widths
    }

    fn check_unicode(&mut self, used: &FontUse<'a>, what: &str) {
        let file = self.file;
        let map = used.font.get("ToUnicode").and_then(|map| file.stream(map));
        let Some(map) = map.and_then(|map| file.decode(map).ok()?) else {
            // Readers know the characters of these encodings.
            let encoding = self.name(used.font, "Encoding");
            let is_known = matches!(encoding, Some("WinAnsiEncoding" | "MacRomanEncoding"));
            if !is_known {
                self.found
                    .add(Rule::Unicode, format!("{what} has no /ToUnicode"));
            }
            return;
        };
        let texts = unicode_map(&map);
        let is_unknown = |code: &&u16| {
            let text = texts.get(&u32::from(**code)).map_or("", String::as_str);
            text.is_empty() || text.contains(['\0', '\u{FEFF}', '\u{FFFE}'])
        };
        let count = used.codes.iter().filter(is_unknown).count();
        if count > 0 {
            let message = format!("{what} has {count} codes without a text");
            self.found.add(Rule::Unicode, message);
        }
    }
}
