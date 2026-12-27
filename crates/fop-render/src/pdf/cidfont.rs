//! Parts of the dictionaries of CID-keyed fonts: widths and mapping to Unicode.

use std::collections::HashMap;
use std::fmt::Write;

/// The value of `/W` in a CIDFont dictionary (ISO 32000-1, 9.7.4.3) without the
/// outer brackets.
///
/// `widths` holds CIDs in ascending order with their advance in thousandths of
/// the font size. CIDs whose advance is `default`, the value of `/DW`, are left
/// out.
pub(super) fn width_array(widths: &[(u16, u16)], default: u16) -> String {
    /// So many equal widths in a row are shorter as a range.
    const RANGE: usize = 4;

    let mut out = String::new();
    let mut listed = None;
    let mut rest: Vec<(u16, u16)> = widths.to_vec();
    rest.retain(|&(_, width)| width != default);
    let mut rest = rest.as_slice();
    while let Some(&(cid, width)) = rest.first() {
        let equal = rest
            .iter()
            .zip(u32::from(cid)..)
            .take_while(|&(&(c, w), expected)| u32::from(c) == expected && w == width)
            .count();
        if equal >= RANGE {
            if listed.take().is_some() {
                out.push_str("] ");
            }
            let last = rest[equal - 1].0;
            let _ = write!(out, "{cid} {last} {width} ");
            rest = &rest[equal..];
            continue;
        }
        if listed == cid.checked_sub(1) && listed.is_some() {
            let _ = write!(out, " {width}");
        } else {
            if listed.is_some() {
                out.push_str("] ");
            }
            let _ = write!(out, "{cid} [{width}");
        }
        listed = Some(cid);
        rest = &rest[1..];
    }
    if listed.is_some() {
        out.push(']');
    }
    out.trim_end().to_string()
}

/// `c` in UTF-16BE as hexadecimal digits: four, or eight for a surrogate pair.
pub(super) fn utf16_hex(c: char) -> String {
    let mut units = [0; 2];
    c.encode_utf16(&mut units)
        .iter()
        .map(|unit| format!("{unit:04X}"))
        .collect()
}

/// A ToUnicode CMap (ISO 32000-1, 9.10.3) for codes of `code_length` bytes.
///
/// `entries` holds character codes in ascending order and what they stand for.
pub(super) fn to_unicode_cmap(entries: &[(u16, char)], code_length: usize) -> String {
    /// Adobe Technical Note 5014 allows no more mappings in one block.
    const BLOCK: usize = 100;

    let digits = code_length * 2;
    let highest = "F".repeat(digits);
    let mut cmap = format!(
        "/CIDInit /ProcSet findresource begin\n\
         12 dict begin\n\
         begincmap\n\
         /CIDSystemInfo << /Registry (Adobe) /Ordering (UCS) /Supplement 0 >> def\n\
         /CMapName /Adobe-Identity-UCS def\n\
         /CMapType 2 def\n\
         1 begincodespacerange\n\
         <{:0digits$X}> <{highest}>\n\
         endcodespacerange\n",
        0
    );
    for block in entries.chunks(BLOCK) {
        let _ = writeln!(cmap, "{} beginbfchar", block.len());
        for &(code, c) in block {
            let _ = writeln!(cmap, "<{code:0digits$X}> <{}>", utf16_hex(c));
        }
        cmap.push_str("endbfchar\n");
    }
    cmap.push_str(
        "endcmap\n\
         CMapName currentdict /CMap defineresource pop\n\
         end\n\
         end\n",
    );
    cmap
}

/// The contents of a `/CIDToGIDMap` stream: the glyph number of every CID as two
/// bytes, up to the highest CID in use.
///
/// # Arguments
/// * `char_to_new_glyph` - the glyph in the embedded font program by character
/// * `char_to_orig_glyph` - the CID by character; when empty, CIDs are glyph
///   numbers
///
/// The fonts of [`FontManager`](super::font::FontManager) have CIDs equal to
/// glyph numbers and do not refer to such a stream.
pub fn generate_cidtogidmap_stream(
    char_to_new_glyph: &HashMap<char, u16>,
    char_to_orig_glyph: &HashMap<char, u16>,
) -> Vec<u8> {
    let cids = if char_to_orig_glyph.is_empty() {
        char_to_new_glyph
    } else {
        char_to_orig_glyph
    };
    let highest = cids.values().copied().max().unwrap_or(0);
    let mut stream = vec![0; (usize::from(highest) + 1) * 2];
    for (c, &cid) in cids {
        if let Some(glyph) = char_to_new_glyph.get(c) {
            let at = usize::from(cid) * 2;
            stream[at..at + 2].copy_from_slice(&glyph.to_be_bytes());
        }
    }
    stream
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths_are_listed_ranged_or_left_out() {
        let widths = [(1, 500), (2, 600), (3, 1000), (4, 250), (9, 250)];
        assert_eq!(width_array(&widths, 1000), "1 [500 600] 4 [250] 9 [250]");
        let widths = [(1, 7), (2, 5), (3, 5), (4, 5), (5, 5), (6, 7)];
        assert_eq!(width_array(&widths, 0), "1 [7] 2 5 5 6 [7]");
        assert_eq!(width_array(&[(0, 5), (1, 6)], 0), "0 [5 6]");
        assert_eq!(width_array(&[(3, 500)], 500), "");
        // The highest CID; there is none after it to compare with.
        assert_eq!(width_array(&[(65534, 5), (65535, 5)], 0), "65534 [5 5]");
    }

    /// Adobe Technical Note 5014: at most 100 mappings per block.
    #[test]
    fn unicode_mappings_come_in_blocks_of_a_hundred() {
        let entries: Vec<(u16, char)> = (1..=250).zip('\u{4E00}'..).collect();
        let cmap = to_unicode_cmap(&entries, 2);
        let counts: Vec<&str> = cmap
            .lines()
            .filter_map(|line| line.strip_suffix(" beginbfchar"))
            .collect();
        assert_eq!(counts, ["100", "100", "50"]);
        assert!(cmap.contains("<0000> <FFFF>"));
        assert!(cmap.contains("<0001> <4E00>\n"));
        assert!(cmap.contains("<00FA> <4EF9>\n"));
    }

    /// ISO 32000-1, 9.10.3: characters beyond the BMP are surrogate pairs.
    #[test]
    fn unicode_mappings_use_surrogate_pairs() {
        let cmap = to_unicode_cmap(&[(0x64, 'A'), (0xC8, '請'), (0xD80, '\u{1F600}')], 2);
        assert!(cmap.contains("<0064> <0041>"));
        assert!(cmap.contains("<00C8> <8ACB>"));
        assert!(cmap.contains("<0D80> <D83DDE00>"));
    }

    #[test]
    fn unicode_mappings_of_simple_fonts_have_single_byte_codes() {
        let cmap = to_unicode_cmap(&[(0x61, 'α')], 1);
        assert!(cmap.contains("<00> <FF>"));
        assert!(cmap.contains("<61> <03B1>"));
        assert!(!to_unicode_cmap(&[], 2).contains("beginbfchar"));
    }

    #[test]
    fn test_generate_cidtogidmap_stream_empty() {
        let map = generate_cidtogidmap_stream(&HashMap::new(), &HashMap::new());
        assert_eq!(map, [0, 0]);
    }

    #[test]
    fn test_generate_cidtogidmap_stream_single_char() {
        // CIDToGIDMap[36] = 1
        let map =
            generate_cidtogidmap_stream(&HashMap::from([('A', 1)]), &HashMap::from([('A', 36)]));
        assert_eq!(map.len(), 74);
        assert_eq!(map[72..], [0, 1]);
    }

    /// The stream is indexed by CID, not by code point, so its size stays small
    /// for characters beyond the BMP.
    #[test]
    fn test_generate_cidtogidmap_stream_astral_char() {
        let map = generate_cidtogidmap_stream(
            &HashMap::from([('\u{1F600}', 0x105)]),
            &HashMap::from([('\u{1F600}', 3456)]),
        );
        assert_eq!(map.len(), (3456 + 1) * 2);
        assert_eq!(map[3456 * 2..], [1, 5]);
    }
}
