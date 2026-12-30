//! Font programs for a PDF file
//!
//! `subsetter` does the work on `glyf` and `CFF`. It gets a font with the few
//! tables that matter, whose glyphs were checked before: some damaged fonts would
//! make it panic or use memory without limit.

mod cff;
mod glyf;
mod sfnt;

use crate::embed::{damaged, embedding, tables, u16_at};
use crate::{EmbedError, Embedding, GlyphId, LoadedFace};
use read_fonts::model::glyph::outline::OutlineSource;
use read_fonts::ps::cff::CffFontRef;
use read_fonts::types::Tag;
use read_fonts::FontRef;
use std::collections::BTreeMap;
use std::sync::Arc;
use subsetter::GlyphRemapper;

/// How the outlines of an embedded font are written
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ProgramKind {
    /// A TrueType font file for `/FontFile2` and a font of type `CIDFontType2`,
    /// whose CIDs are glyph numbers (`/CIDToGIDMap /Identity`)
    TrueType,
    /// A bare CFF program for `/FontFile3` with the subtype `CIDFontType0C` and a
    /// font of type `CIDFontType0`
    CffCid,
}

/// The number that shows a glyph in the document
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct UsedGlyph {
    /// The number to write, two bytes with `/Identity-H`
    pub cid: u16,
    /// The text cannot be found by the glyph here. The output has to state it,
    /// in PDF by `/Span << /ActualText >>`.
    pub needs_actual_text: bool,
}

/// A font program and what a PDF file says about it
#[derive(Clone, Debug, PartialEq)]
pub struct EmbeddedProgram {
    /// The format of `data`
    pub kind: ProgramKind,
    /// The font program
    pub data: Vec<u8>,
    /// The letters before the name of a subset (ISO 32000-1, 9.6.4). `None` for a
    /// complete font.
    pub tag: Option<[u8; 6]>,
    /// Advances in thousandths of an em, by CID. A subset has an entry for each
    /// of its glyphs, with those that only are parts of others at the end.
    pub widths: Vec<f64>,
    /// The text of the glyphs that always have the same one, by CID
    pub to_unicode: BTreeMap<u16, String>,
}

/// Collects the glyphs of one face that a document uses
///
/// Only the default instance of a variable font can be embedded. A subset does
/// not have its variations any more, and a reader of a complete font ignores them.
#[derive(Clone, Debug)]
pub struct FontSubset {
    face: Arc<LoadedFace>,
    kind: ProgramKind,
    glyphs: Numbering,
    texts: BTreeMap<u16, String>,
    /// The state of [`Self::damaged_glyphs`] after its first call
    checked: Option<Checked>,
}

/// So many glyphs that take in vain all that a font may take do no harm to the others.
const IN_VAIN: usize = 4;

/// What is known about the glyphs that were checked, and what is left for others
#[derive(Clone, Debug)]
enum Checked {
    Glyf(glyf::Visited),
    Cff(cff::Limits),
}

#[derive(Clone, Debug)]
enum Numbering {
    /// By first use
    Subset(GlyphRemapper),
    /// The numbers of the font itself, which is embedded as a whole
    Complete,
    /// The same for a CFF program that has CIDs of its own, by glyph
    OwnCids(Vec<u16>),
}

impl FontSubset {
    /// Starts without any glyph but `.notdef`.
    ///
    /// # Errors
    ///
    /// Fails if the licence forbids embedding, or if the outlines are in a table
    /// that no PDF file may have (`CFF2`, `VARC`). Also if the font has no glyphs, or
    /// a CFF program that is damaged or has other units than the font.
    pub fn new(face: Arc<LoadedFace>) -> Result<Self, EmbedError> {
        let complete = match embedding(&face) {
            Embedding::Subset => false,
            Embedding::CompleteOnly => true,
            Embedding::Forbidden(why) => return Err(EmbedError::Forbidden(why)),
        };
        let outlines = face.font().outline_glyphs();
        let kind = match outlines.source() {
            Some(OutlineSource::Glyf) => ProgramKind::TrueType,
            Some(OutlineSource::Cff) => ProgramKind::CffCid,
            // A font may have both.
            Some(OutlineSource::Cff2) if table(&tables(&face)?, b"CFF ").is_some() => {
                ProgramKind::CffCid
            }
            Some(OutlineSource::Cff2) => {
                return Err(EmbedError::Unsupported(
                    "variable outlines in the table CFF2",
                ));
            }
            Some(OutlineSource::Varc) => {
                return Err(EmbedError::Unsupported(
                    "variable components in the table VARC",
                ));
            }
            Some(OutlineSource::Type1) | None => {
                return Err(EmbedError::Unsupported("no outlines for a PDF file"));
            }
        };
        if face.font().num_glyphs() == 0 {
            return Err(damaged("it has no glyphs"));
        }
        if kind == ProgramKind::CffCid {
            cff::check_scale(needed(&tables(&face)?, b"CFF ")?, face.units_per_em())?;
        }
        let glyphs = match kind {
            _ if !complete => Numbering::Subset(GlyphRemapper::new()),
            ProgramKind::TrueType => Numbering::Complete,
            ProgramKind::CffCid => own_cids(&face)?,
        };
        Ok(Self {
            face,
            kind,
            glyphs,
            texts: BTreeMap::new(),
            checked: None,
        })
    }

    /// CID for a glyph, numbered by first use. `text` is the text of its cluster.
    ///
    /// For a cluster of several glyphs, pass an empty text for each of them and
    /// state the text of the cluster in the output. A glyph that the font does not
    /// have is shown as `.notdef`.
    pub fn use_glyph(&mut self, glyph: GlyphId, text: &str) -> UsedGlyph {
        let glyph = if u32::from(glyph.0) < self.face.font().num_glyphs() {
            glyph.0
        } else {
            0
        };
        let cid = match &mut self.glyphs {
            Numbering::Subset(glyphs) => glyphs.remap(glyph),
            Numbering::Complete => glyph,
            Numbering::OwnCids(cids) => cids.get(usize::from(glyph)).copied().unwrap_or(0),
        };
        let found_by_glyph = if cid == 0 || text.is_empty() {
            // `.notdef` stands for many characters, so it never gets a text.
            false
        } else {
            let known = self.texts.entry(cid).or_insert_with(|| text.to_owned());
            known == text
        };
        UsedGlyph {
            cid,
            needs_actual_text: !found_by_glyph,
        }
    }

    /// The format of the program that [`Self::finish`] returns
    #[must_use = "the result should be used"]
    pub fn kind(&self) -> ProgramKind {
        self.kind
    }

    /// Those of `glyphs` that no subset can contain, with the reason. If one of them
    /// is used, [`Self::finish`] fails, so the output has to paint a mark instead.
    ///
    /// Pass each glyph of a document once, in as many calls as you like: a glyph can
    /// also be one too many after those of earlier calls, if the outlines overlap.
    /// There are none in a font that is embedded as a whole, because it is up to the
    /// reader what it does with them, and none in a font that is damaged in other
    /// places than its glyphs, because [`Self::finish`] fails anyway.
    #[must_use = "the result should be used"]
    pub fn damaged_glyphs(&mut self, glyphs: &[GlyphId]) -> Vec<(GlyphId, EmbedError)> {
        // Without the tables there is nothing to say about a glyph.
        self.sort_out(glyphs).unwrap_or_default()
    }

    fn sort_out(&mut self, glyphs: &[GlyphId]) -> Result<Vec<(GlyphId, EmbedError)>, EmbedError> {
        let Numbering::Subset(_) = self.glyphs else {
            return Ok(Vec::new());
        };
        let tables = tables(&self.face)?;
        let count = self.face.font().num_glyphs();
        let is_there = |glyph: &u16| *glyph != 0 && u32::from(*glyph) < count;
        // `.notdef` is in every subset. It loses its outline if that is damaged, see
        // `subset`.
        let notdef = self.checked.is_none().then_some(0);
        let glyphs = glyphs.iter().map(|glyph| glyph.0).filter(is_there);
        let glyphs = notdef.into_iter().chain(glyphs);
        let mut bad = Vec::new();
        let mut note = |glyph, error| {
            if glyph != 0 {
                bad.push((GlyphId(glyph), error));
            }
        };
        match self.kind {
            ProgramKind::TrueType => {
                let outlines = glyf::Outlines::read(&tables, needed(&tables, b"loca")?)?;
                let mut visited = match self.checked.take() {
                    Some(Checked::Glyf(visited)) => visited,
                    _ => glyf::Visited::new(&tables),
                };
                for glyph in glyphs {
                    if let Err(error) = visited.visit(&outlines, glyph, |_| {}) {
                        note(glyph, error);
                    }
                }
                self.checked = Some(Checked::Glyf(visited));
            }
            ProgramKind::CffCid => {
                let cff = needed(&tables, b"CFF ")?;
                let mut limits = match self.checked.take() {
                    Some(Checked::Cff(limits)) => limits,
                    _ => cff::Limits::new(cff.len()),
                };
                limits.sort_out(cff, glyphs, note)?;
                self.checked = Some(Checked::Cff(limits));
            }
        }
        Ok(bad)
    }

    /// The font program with the glyphs that were used. Equal uses give equal
    /// bytes.
    ///
    /// # Errors
    ///
    /// Fails if the font is damaged, or if a CFF glyph is made of two others by
    /// the obsolete form of `endchar`; see [`Self::damaged_glyphs`]. Damage to
    /// `.notdef` does no harm: it is left empty then.
    pub fn finish(self) -> Result<EmbeddedProgram, EmbedError> {
        let tables = tables(&self.face)?;
        let (data, tag, widths) = match self.glyphs {
            Numbering::Subset(mut glyphs) => {
                let data = subset(&tables, self.kind, &mut glyphs)?;
                let widths = glyphs.remapped_gids().map(|glyph| self.face.width(glyph));
                let widths = widths.collect();
                let tag = tag(&data);
                (data, Some(tag), widths)
            }
            Numbering::Complete => {
                let count = self.face.font().num_glyphs().min(0xFFFF) as u16;
                let widths = (0..count).map(|glyph| self.face.width(glyph)).collect();
                (complete(&tables, &self.face, self.kind)?, None, widths)
            }
            Numbering::OwnCids(cids) => {
                let length = cids.iter().max().map_or(1, |&cid| usize::from(cid) + 1);
                // A CID without a glyph shows `.notdef`.
                let mut widths = vec![self.face.width(0); length];
                for (glyph, &cid) in (0..=u16::MAX).zip(&cids).rev() {
                    widths[usize::from(cid)] = self.face.width(glyph);
                }
                (complete(&tables, &self.face, self.kind)?, None, widths)
            }
        };
        Ok(EmbeddedProgram {
            kind: self.kind,
            data,
            tag,
            widths,
            to_unicode: self.texts,
        })
    }
}

impl LoadedFace {
    /// Advance in thousandths of an em
    fn width(&self, glyph: u16) -> f64 {
        let units = f64::from(self.units_per_em().max(1));
        f64::from(self.advance(GlyphId(glyph))) * 1000.0 / units
    }
}

fn table<'a>(tables: &FontRef<'a>, tag: &[u8; 4]) -> Option<&'a [u8]> {
    tables.table_data(Tag::new(tag)).map(|data| data.as_bytes())
}

fn needed<'a>(tables: &FontRef<'a>, tag: &[u8; 4]) -> Result<&'a [u8], EmbedError> {
    table(tables, tag).ok_or_else(|| {
        let tag = String::from_utf8_lossy(tag);
        damaged(format!("the table \"{tag}\" is missing"))
    })
}

/// The CIDs of a program that is CID-keyed. The readers of other programs take
/// the CID as the glyph number (ISO 32000-1, 9.7.4.2).
fn own_cids(face: &LoadedFace) -> Result<Numbering, EmbedError> {
    let cff = needed(&tables(face)?, b"CFF ")?;
    let cff = CffFontRef::new_cff(cff, 0, None).map_err(|error| damaged(error.to_string()))?;
    if !cff.is_cid() {
        return Ok(Numbering::Complete);
    }
    let charset = cff
        .charset()
        .ok_or_else(|| damaged("the CFF program has no list of its CIDs"))?;
    let cid = |glyph: u32| {
        charset
            .string_id(glyph.into())
            .map_or(0, |cid| cid.to_u16())
    };
    let count = face.font().num_glyphs();
    Ok(Numbering::OwnCids((0..count).map(cid).collect()))
}

/// Fails if the outline of `.notdef` cannot be in a subset.
fn check_notdef(tables: &FontRef<'_>, kind: ProgramKind) -> Result<(), EmbedError> {
    match kind {
        ProgramKind::TrueType => {
            let outlines = glyf::Outlines::read(tables, needed(tables, b"loca")?)?;
            glyf::Visited::new(tables).visit(&outlines, 0, |_| {})
        }
        ProgramKind::CffCid => cff::check(needed(tables, b"CFF ")?, [0].into_iter()),
    }
}

/// The font reduced to these glyphs and their components, which are added
fn subset(
    tables: &FontRef<'_>,
    kind: ProgramKind,
    glyphs: &mut GlyphRemapper,
) -> Result<Vec<u8>, EmbedError> {
    // Every subset has `.notdef`, and hardly any text shows it.
    let without_notdef = check_notdef(tables, kind).is_err();
    let mut parts: Vec<(&[u8; 4], Vec<u8>)> = Vec::new();
    let mut take = |tag, data: &[u8]| parts.push((tag, data.to_vec()));
    match kind {
        ProgramKind::TrueType => {
            let mut loca = needed(tables, b"loca")?.to_vec();
            if without_notdef {
                glyf::without_notdef(needed(tables, b"head")?, &mut loca);
            }
            glyf::add_components(tables, &loca, glyphs)?;
            take(b"glyf", needed(tables, b"glyf")?);
            take(b"loca", &loca);
            // `subsetter` writes version 1.0 in any case, which has 32 bytes.
            if needed(tables, b"maxp")?.len() < 32 {
                return Err(damaged("the table \"maxp\" is cut off"));
            }
            for tag in [b"cvt ", b"fpgm", b"prep"] {
                table(tables, tag)
                    .into_iter()
                    .for_each(|data| take(tag, data));
            }
        }
        ProgramKind::CffCid => {
            let mut cff = needed(tables, b"CFF ")?.to_vec();
            if without_notdef {
                cff::without_notdef(&mut cff)?;
            }
            cff::check(&cff, glyphs.remapped_gids())?;
            take(b"CFF ", &cff);
        }
    }
    for tag in [b"head", b"maxp"] {
        take(tag, needed(tables, tag)?);
    }
    let (hhea, hmtx) = horizontal_metrics(tables, glyphs)?;
    take(b"hhea", &hhea);
    take(b"hmtx", &hmtx);
    // It holds the copyright, but the subset is as good without it.
    if let Some(name) = table(tables, b"name").filter(|name| names_are_usable(name)) {
        take(b"name", name);
    }
    if let Some(post) = table(tables, b"post").and_then(|post| post.get(..32)) {
        // Version 3 has no names of glyphs, which nobody needs here.
        let mut post = post.to_vec();
        post[..4].copy_from_slice(&[0, 3, 0, 0]);
        parts.push((b"post", post));
    }
    let font = sfnt::write(kind, parts)?;
    let subset = subsetter::subset(&font, 0, glyphs).map_err(|error| damaged(error.to_string()))?;
    match kind {
        ProgramKind::TrueType => Ok(subset),
        ProgramKind::CffCid => {
            let tables = FontRef::new(&subset).map_err(|error| damaged(error.to_string()))?;
            needed(&tables, b"CFF ").map(<[u8]>::to_vec)
        }
    }
}

/// The tables `hhea` and `hmtx` as `subsetter` needs them
fn horizontal_metrics(
    tables: &FontRef<'_>,
    glyphs: &GlyphRemapper,
) -> Result<(Vec<u8>, Vec<u8>), EmbedError> {
    // It takes the last two bytes for `numberOfHMetrics`, so none may follow.
    let hhea = needed(tables, b"hhea")?.get(..36);
    let hhea = hhea.ok_or_else(|| damaged("the table \"hhea\" is cut off"))?;
    let long = usize::from(u16_at(hhea, 34).unwrap_or(0));
    let mut hmtx = needed(tables, b"hmtx")?.to_vec();
    if long == 0 || hmtx.len() < 4 * long {
        return Err(damaged("the table \"hmtx\" is cut off"));
    }
    // Some fonts leave out side bearings at the end. They count as 0.
    let last = glyphs.remapped_gids().max().map_or(0, usize::from);
    if last >= long {
        let length = 4 * long + 2 * (last - long + 1);
        hmtx.resize(hmtx.len().max(length), 0);
    }
    Ok((hhea.to_vec(), hmtx))
}

/// The complete font. A collection cannot be embedded, because there is no way
/// to tell the reader which face is meant.
fn complete(
    tables: &FontRef<'_>,
    face: &LoadedFace,
    kind: ProgramKind,
) -> Result<Vec<u8>, EmbedError> {
    if kind == ProgramKind::CffCid {
        return needed(tables, b"CFF ").map(<[u8]>::to_vec);
    }
    if !face.data().starts_with(b"ttcf") {
        return Ok(face.data().to_vec());
    }
    let records = tables.table_directory().table_records();
    let tags: Vec<_> = records
        .iter()
        .map(|r| (r.tag().to_be_bytes(), r.length()))
        .collect();
    let total: u64 = tags.iter().map(|&(_, length)| u64::from(length)).sum();
    if total > face.data().len() as u64 {
        return Err(damaged("its tables overlap"));
    }
    let mut parts = Vec::with_capacity(tags.len());
    for (tag, length) in &tags {
        let data = if *length == 0 {
            Vec::new()
        } else {
            needed(tables, tag)?.to_vec()
        };
        parts.push((tag, data));
    }
    sfnt::write(kind, parts)
}

/// Whether `subsetter` can rewrite the table `name`. Its sums of 16 bits would
/// overflow in a damaged or very large one.
fn names_are_usable(name: &[u8]) -> bool {
    let field = |at: usize| u16_at(name, at).map(usize::from);
    let (Some(0), Some(count), Some(strings)) = (field(0), field(2), field(4)) else {
        return false;
    };
    let mut total = 6 + 12 * count;
    for record in 0..count {
        let at = 6 + 12 * record;
        let (Some(length), Some(offset)) = (field(at + 8), field(at + 10)) else {
            return false;
        };
        let end = offset + length;
        if end > 0xFFFF || strings + end > name.len() {
            return false;
        }
        total += length;
    }
    total <= 0xFFFF
}

/// Six letters that tell this subset from others of the same font. They depend on
/// the program only, so that equal documents give equal files.
fn tag(data: &[u8]) -> [u8; 6] {
    // FNV-1a
    let mut hash = data.iter().fold(0xCBF2_9CE4_8422_2325_u64, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01B3)
    });
    std::array::from_fn(|_| {
        let letter = b'A' + (hash % 26) as u8;
        hash /= 26;
        letter
    })
}
