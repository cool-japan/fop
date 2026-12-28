//! Parts of the dictionaries of CID-keyed fonts: widths and mapping to Unicode.

use super::document::object::PdfValue;
use std::fmt::Write;

/// A width as an integer if it is one
pub(super) fn width_value(width: f64) -> PdfValue {
    if width.fract() == 0.0 && width.abs() <= f64::from(i32::MAX) {
        PdfValue::from(width as i32)
    } else {
        PdfValue::from(width)
    }
}

/// The value of `/W` in a CIDFont dictionary (ISO 32000-1, 9.7.4.3).
///
/// `widths` holds CIDs in ascending order with their advance in thousandths of
/// the font size. CIDs whose advance is `default`, the value of `/DW`, are left
/// out.
pub(super) fn width_array(widths: &[(u16, f64)], default: f64) -> Vec<PdfValue> {
    /// So many equal widths in a row are shorter as a range.
    const RANGE: usize = 4;

    let number = |value: u16| PdfValue::from(i32::from(value));
    let mut out = Vec::new();
    // The first CID of a list, and the widths in it
    let mut list: Option<(u16, Vec<PdfValue>)> = None;
    let mut rest: Vec<(u16, f64)> = widths.to_vec();
    rest.retain(|&(_, width)| width != default);
    let mut rest = rest.as_slice();
    while let Some(&(cid, width)) = rest.first() {
        let equal = rest
            .iter()
            .zip(u32::from(cid)..)
            .take_while(|&(&(c, w), expected)| u32::from(c) == expected && w == width)
            .count();
        if equal >= RANGE {
            if let Some((first, items)) = list.take() {
                out.extend([number(first), items.into()]);
            }
            out.extend([number(cid), number(rest[equal - 1].0), width_value(width)]);
            rest = &rest[equal..];
            continue;
        }
        match &mut list {
            Some((first, items)) if usize::from(*first) + items.len() == usize::from(cid) => {
                items.push(width_value(width));
            }
            _ => {
                if let Some((first, items)) = list.replace((cid, vec![width_value(width)])) {
                    out.extend([number(first), items.into()]);
                }
            }
        }
        rest = &rest[1..];
    }
    if let Some((first, items)) = list {
        out.extend([number(first), items.into()]);
    }
    out
}

/// `text` in UTF-16BE as hexadecimal digits: four for a character, or eight for a
/// surrogate pair.
pub(super) fn utf16_hex(text: &str) -> String {
    text.encode_utf16()
        .map(|unit| format!("{unit:04X}"))
        .collect()
}

/// A ToUnicode CMap (ISO 32000-1, 9.10.3) for codes of `code_length` bytes.
///
/// `entries` holds character codes in ascending order and what they stand for.
pub(super) fn to_unicode_cmap(entries: &[(u16, String)], code_length: usize) -> String {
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
        for (code, text) in block {
            let _ = writeln!(cmap, "<{code:0digits$X}> <{}>", utf16_hex(text));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn text((code, c): (u16, char)) -> (u16, String) {
        (code, c.to_string())
    }

    fn written(widths: &[(u16, i32)], default: i32) -> String {
        let widths = widths.iter().map(|&(cid, width)| (cid, width.into()));
        let widths: Vec<(u16, f64)> = widths.collect();
        let words: Vec<String> = width_array(&widths, default.into())
            .iter()
            .map(|value| match value.as_array() {
                Some(items) => {
                    let items = items.iter().filter_map(PdfValue::as_integer);
                    format!("{:?}", items.collect::<Vec<_>>()).replace(',', "")
                }
                None => format!("{}", value.as_integer().expect("test: integer")),
            })
            .collect();
        words.join(" ")
    }

    #[test]
    fn widths_are_listed_ranged_or_left_out() {
        let widths = [(1, 500), (2, 600), (3, 1000), (4, 250), (9, 250)];
        assert_eq!(written(&widths, 1000), "1 [500 600] 4 [250] 9 [250]");
        let widths = [(1, 7), (2, 5), (3, 5), (4, 5), (5, 5), (6, 7)];
        assert_eq!(written(&widths, 0), "1 [7] 2 5 5 6 [7]");
        assert_eq!(written(&[(0, 5), (1, 6)], 0), "0 [5 6]");
        assert_eq!(written(&[(3, 500)], 500), "");
        // The highest CID; there is none after it to compare with.
        assert_eq!(written(&[(65534, 5), (65535, 5)], 0), "65534 [5 5]");
    }

    /// Adobe Technical Note 5014: at most 100 mappings per block.
    #[test]
    fn unicode_mappings_come_in_blocks_of_a_hundred() {
        let entries: Vec<(u16, String)> = (1..=250).zip('\u{4E00}'..).map(text).collect();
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
        let cmap = to_unicode_cmap(
            &[(0x64, 'A'), (0xC8, '請'), (0xD80, '\u{1F600}')].map(text),
            2,
        );
        assert!(cmap.contains("<0064> <0041>"));
        assert!(cmap.contains("<00C8> <8ACB>"));
        assert!(cmap.contains("<0D80> <D83DDE00>"));
    }

    #[test]
    fn unicode_mappings_of_simple_fonts_have_single_byte_codes() {
        let cmap = to_unicode_cmap(&[(0x61, 'α')].map(text), 1);
        assert!(cmap.contains("<00> <FF>"));
        assert!(cmap.contains("<61> <03B1>"));
        assert!(!to_unicode_cmap(&[], 2).contains("beginbfchar"));
    }

    /// ISO 32000-1, 9.7.4.3: widths are numbers, not only integers.
    #[test]
    fn widths_with_a_fraction_are_kept() {
        let array = width_array(&[(1, 684.08), (2, 600.0)], 500.0);
        let expected = vec![PdfValue::from(684.08), PdfValue::from(600)];
        assert_eq!(array, [PdfValue::from(1), expected.into()]);
    }

    /// ISO 32000-1, 9.10.3: the text of a ligature has several characters.
    #[test]
    fn a_code_can_stand_for_several_characters() {
        let cmap = to_unicode_cmap(&[(5, "ffi".to_string())], 2);
        assert!(cmap.contains("<0005> <006600660069>\n"));
    }
}
