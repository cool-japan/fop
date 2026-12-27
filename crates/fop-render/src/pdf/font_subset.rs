//! Font programs for embedding: subsets and single faces of collections.
//!
//! The binary surgery of subsetting (rebuilding `glyf` and `loca` or the
//! CharStrings, following the components of composite glyphs, checksums) is left
//! to the [`subsetter`] crate. It numbers the glyphs anew in the order in which
//! they are requested and appends the components it finds. So the glyph at
//! position `i` of the request always is glyph `i + 1` of the subset, after
//! `.notdef`, and a CFF subset has CIDs equal to these numbers.

use fop_types::{FopError, Result};
use subsetter::GlyphRemapper;

/// The face `index` of `font` reduced to `.notdef`, `glyphs` and their
/// components. The glyph `glyphs[i]` becomes glyph `i + 1`.
///
/// `glyphs` must neither contain 0 nor have duplicates.
///
/// # Errors
///
/// Fails if the font is damaged or of a kind that cannot be reduced, such as
/// one with CFF2 outlines.
pub(super) fn subset_font(font: &[u8], index: u32, glyphs: &[u16]) -> Result<Vec<u8>> {
    let mut remapper = GlyphRemapper::new();
    for (&glyph, expected) in glyphs.iter().zip(1u16..) {
        if remapper.remap(glyph) != expected {
            return Err(FopError::Generic(format!(
                "font subsetting failed: glyph {glyph} was requested twice"
            )));
        }
    }
    subsetter::subset(font, index, &remapper)
        .map_err(|e| FopError::Generic(format!("font subsetting failed: {e}")))
}

/// The bare CFF font program of the face `index`, if it has one.
pub(super) fn cff_table(font: &[u8], index: u32) -> Option<&[u8]> {
    let face = ttf_parser::RawFace::parse(font, index).ok()?;
    face.table(ttf_parser::Tag::from_bytes(b"CFF "))
}

/// The face `index` as a font file of its own.
///
/// A collection cannot be embedded in a PDF file, because there is no way to
/// tell the reader which face is meant.
pub(super) fn single_face(font: &[u8], index: u32) -> Result<Vec<u8>> {
    let malformed = || FopError::Generic("damaged table directory in a font".to_string());
    if !font.starts_with(b"ttcf") {
        return Ok(font.to_vec());
    }
    let face = ttf_parser::RawFace::parse(font, index).map_err(|_| malformed())?;
    let records = face.table_records;
    let count = records.len();
    if count == 0 {
        return Err(malformed());
    }
    let floor = count.ilog2();
    let range = 16u16 << floor;
    let is_cff = face.table(ttf_parser::Tag::from_bytes(b"CFF ")).is_some();
    let version: &[u8] = if is_cff { b"OTTO" } else { &[0, 1, 0, 0] };

    let mut out = Vec::new();
    out.extend_from_slice(version);
    out.extend_from_slice(&count.to_be_bytes());
    out.extend_from_slice(&range.to_be_bytes());
    out.extend_from_slice(&(floor as u16).to_be_bytes());
    out.extend_from_slice(&(count * 16 - range).to_be_bytes());
    let mut data = Vec::new();
    let data_start = 12 + usize::from(count) * 16;
    let mut adjustment = None;
    for record in records {
        let table = face.table(record.tag).ok_or_else(malformed)?;
        let offset = data_start + data.len();
        if record.tag == ttf_parser::Tag::from_bytes(b"head") && table.len() >= 12 {
            adjustment = Some(offset + 8);
        }
        out.extend_from_slice(&record.tag.to_bytes());
        out.extend_from_slice(&record.check_sum.to_be_bytes());
        let offset = u32::try_from(offset).map_err(|_| malformed())?;
        out.extend_from_slice(&offset.to_be_bytes());
        out.extend_from_slice(&record.length.to_be_bytes());
        data.extend_from_slice(table);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    out.extend_from_slice(&data);
    // `head.checkSumAdjustment` covers the whole file, itself taken as zero.
    if let Some(at) = adjustment {
        out[at..at + 4].fill(0);
        let sum = out.chunks_exact(4).fold(0u32, |sum, word| {
            sum.wrapping_add(u32::from_be_bytes([word[0], word[1], word[2], word[3]]))
        });
        out[at..at + 4].copy_from_slice(&0xB1B0_AFBAu32.wrapping_sub(sum).to_be_bytes());
    }
    Ok(out)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use ttf_parser::{Face, GlyphId, OutlineBuilder};

    /// A standard DejaVu Sans install path on Debian / Ubuntu / CI Linux
    /// (`fonts-dejavu-core`). The repository's other font tests rely on the same
    /// file (see `crate::parallel` tests).
    const DEJAVU_SANS: &str = "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf";

    /// Counts the number of outline drawing operations for a glyph. A non-zero
    /// count means the glyph has a real, drawable outline; an empty glyph (such
    /// as `.notdef` in DejaVu, or a space) yields zero.
    #[derive(Default)]
    struct OutlineCounter {
        ops: usize,
    }

    impl OutlineBuilder for OutlineCounter {
        fn move_to(&mut self, _x: f32, _y: f32) {
            self.ops += 1;
        }
        fn line_to(&mut self, _x: f32, _y: f32) {
            self.ops += 1;
        }
        fn quad_to(&mut self, _x1: f32, _y1: f32, _x: f32, _y: f32) {
            self.ops += 1;
        }
        fn curve_to(&mut self, _x1: f32, _y1: f32, _x2: f32, _y2: f32, _x: f32, _y: f32) {
            self.ops += 1;
        }
        fn close(&mut self) {}
    }

    fn glyph(face: &Face, c: char) -> u16 {
        face.glyph_index(c).expect("test: glyph present").0
    }

    fn load_dejavu() -> Vec<u8> {
        assert!(
            std::path::Path::new(DEJAVU_SANS).exists(),
            "DejaVu Sans not found at {DEJAVU_SANS:?}; install fonts-dejavu-core",
        );
        std::fs::read(DEJAVU_SANS).expect("test: read DejaVu Sans")
    }

    /// (a) The subset of a tiny glyph set is strictly smaller than the original.
    #[test]
    fn subset_is_strictly_smaller_than_original() {
        let original = load_dejavu();
        let face = Face::parse(&original, 0).expect("test: parse DejaVu");

        let used = ['H', 'e', 'l', 'o'].map(|c| glyph(&face, c));
        let subset = subset_font(&original, 0, &used).expect("test: subset");

        assert!(
            subset.len() < original.len(),
            "subset ({} bytes) must be smaller than the original ({} bytes)",
            subset.len(),
            original.len(),
        );
        // A handful of glyphs out of a ~750 KB font should shrink dramatically;
        // guard against an accidental near-passthrough regression.
        assert!(
            subset.len() * 10 < original.len(),
            "subset ({} bytes) is suspiciously close to the original ({} bytes) — \
             did subsetting silently degrade to a passthrough?",
            subset.len(),
            original.len(),
        );
    }

    /// (b) The subset still parses and carries real outlines for the used glyphs,
    /// and composite glyphs keep their components (outline op-count is preserved).
    #[test]
    fn subset_parses_and_preserves_outlines_including_composites() {
        let original = load_dejavu();
        let face_full = Face::parse(&original, 0).expect("test: parse DejaVu");

        // 'H','i' are simple glyphs. The accented letters are composite glyphs in
        // DejaVu Sans (a base letter plus a combining accent component), which
        // exercises the subsetter's composite-closure + component-remap path.
        let chars = ['H', 'i', 'é', 'ñ', 'ü', 'à'];
        let used = chars.map(|c| glyph(&face_full, c));
        let subset = subset_font(&original, 0, &used).expect("test: subset");

        // Still a valid, parseable font (requirement (b)).
        let face_sub = Face::parse(&subset, 0).expect("test: subset must parse");

        for ((c, old_gid), new_gid) in chars.into_iter().zip(used).zip(1..) {
            // Outline in the subset (new glyph space).
            let mut sub_outline = OutlineCounter::default();
            let sub_bbox = face_sub.outline_glyph(GlyphId(new_gid), &mut sub_outline);

            // Outline in the original (old glyph space).
            let mut full_outline = OutlineCounter::default();
            let full_bbox = face_full.outline_glyph(GlyphId(old_gid), &mut full_outline);

            assert!(
                sub_bbox.is_some() && sub_outline.ops > 0,
                "subset glyph for {c:?} (new gid {new_gid}) has no drawable outline",
            );
            // If a composite component had been dropped, the subset glyph would
            // have fewer drawing ops (a missing accent) or none at all. Requiring
            // an exact match proves the closure pass and component remap worked.
            assert_eq!(
                sub_outline.ops, full_outline.ops,
                "outline op-count mismatch for {c:?}: subset={} original={} \
                 (composite component lost during subsetting?)",
                sub_outline.ops, full_outline.ops,
            );
            assert_eq!(
                sub_bbox, full_bbox,
                "outline bounding box mismatch for {c:?} between subset and original",
            );
        }
    }

    /// The order of the request decides the numbers, whatever the old ones are.
    #[test]
    fn glyphs_are_numbered_in_the_order_of_the_request() {
        let original = load_dejavu();
        let face = Face::parse(&original, 0).expect("test: parse DejaVu");
        let used = ['z', 'A'].map(|c| glyph(&face, c));
        assert!(used[0] > used[1]);
        let subset = subset_font(&original, 0, &used).expect("test: subset");
        let small = Face::parse(&subset, 0).expect("test: subset must parse");
        for (old, new) in [0, used[0], used[1]].into_iter().zip(0..) {
            let advance = |face: &Face, id| face.glyph_hor_advance(GlyphId(id));
            assert_eq!(advance(&small, new), advance(&face, old));
        }
        assert!(subset_font(&original, 0, &[used[0], used[0]]).is_err());
    }

    /// A collection of the given font files.
    pub(in crate::pdf) fn collection(fonts: &[Vec<u8>]) -> Vec<u8> {
        let mut out = b"ttcf\0\x01\0\0".to_vec();
        out.extend_from_slice(&(fonts.len() as u32).to_be_bytes());
        let mut base = (12 + fonts.len() * 4).next_multiple_of(4);
        let mut bodies = Vec::new();
        for font in fonts {
            out.extend_from_slice(&(base as u32).to_be_bytes());
            let mut body = font.clone();
            body.resize(body.len().next_multiple_of(4), 0);
            let tables = usize::from(u16::from_be_bytes([body[4], body[5]]));
            for record in body[12..12 + tables * 16].chunks_exact_mut(16) {
                let offset = u32::from_be_bytes([record[8], record[9], record[10], record[11]]);
                record[8..12].copy_from_slice(&(offset + base as u32).to_be_bytes());
            }
            base += body.len();
            bodies.extend(body);
        }
        out.extend(bodies);
        out
    }

    #[test]
    fn a_face_is_taken_out_of_a_collection_unchanged() {
        let regular = load_dejavu();
        let bold = std::fs::read(DEJAVU_SANS.replace(".ttf", "-Bold.ttf"))
            .expect("test: read DejaVu Sans Bold");
        let both = collection(&[regular, bold.clone()]);
        let face = single_face(&both, 1).expect("test: extract the face");
        assert!(ttf_parser::fonts_in_collection(&face).is_none());
        let (a, b) = (
            ttf_parser::RawFace::parse(&face, 0).expect("test: extracted face"),
            ttf_parser::RawFace::parse(&bold, 0).expect("test: original face"),
        );
        assert_eq!(a.table_records.len(), b.table_records.len());
        for record in b.table_records {
            assert_eq!(a.table(record.tag), b.table(record.tag), "{}", record.tag);
        }
        // The magic number that the words of every font file add up to
        let sum = face.chunks(4).fold(0u32, |sum, w| {
            sum.wrapping_add(u32::from_be_bytes([w[0], w[1], w[2], w[3]]))
        });
        assert_eq!(sum, 0xB1B0_AFBA);
    }
}
