use super::*;

// -----------------------------------------------------------------------
// Helpers: single CMap entries, parsed as part of a whole CMap
// -----------------------------------------------------------------------

/// Parse a CMap in which every code stands for one character
fn parse_to_unicode(data: &[u8]) -> HashMap<u32, char> {
    super::parse_to_unicode(data, &Diagnostics::default())
        .into_iter()
        .map(|(code, text)| {
            let mut chars = text.chars();
            match (chars.next(), chars.next()) {
                (Some(character), None) => (code, character),
                _ => panic!("test: expected one character, got {text:?}"),
            }
        })
        .collect()
}

fn parse_bf_char_line(line: &str) -> Option<(u32, char)> {
    let cmap = format!("1 beginbfchar\n{line}\nendbfchar\n");
    parse_to_unicode(cmap.as_bytes()).into_iter().next()
}

fn parse_hex_u32(code: &str) -> Option<u32> {
    parse_bf_char_line(&format!("{code} <0041>")).map(|(code, _)| code)
}

fn decode_utf16be_hex_to_char(hex: &str) -> Option<char> {
    parse_bf_char_line(&format!("<01> <{hex}>")).map(|(_, character)| character)
}

// -----------------------------------------------------------------------
// parse_hex_u32
// -----------------------------------------------------------------------

#[test]
fn test_parse_hex_u32_simple() {
    let v = parse_hex_u32("<0041>");
    assert_eq!(v, Some(0x0041));
}

#[test]
fn test_parse_hex_u32_without_brackets() {
    // Hexadecimal strings are enclosed in angle brackets (ISO 32000-1 §7.3.4.3);
    // 0041 is the number 41. It used to be accepted as a code.
    let v = parse_hex_u32("0041");
    assert_eq!(v, None);
}

#[test]
fn test_parse_hex_u32_four_digit() {
    let v = parse_hex_u32("<30A2>");
    assert_eq!(v, Some(0x30A2));
}

#[test]
fn test_parse_hex_u32_zero() {
    let v = parse_hex_u32("<0000>");
    assert_eq!(v, Some(0));
}

#[test]
fn test_parse_hex_u32_ff() {
    let v = parse_hex_u32("<FF>");
    assert_eq!(v, Some(0xFF));
}

#[test]
fn test_parse_hex_u32_invalid_returns_none() {
    let v = parse_hex_u32("<GGGG>");
    assert!(v.is_none(), "Invalid hex should return None");
}

#[test]
fn test_parse_hex_u32_empty_returns_none() {
    let v = parse_hex_u32("<>");
    assert!(v.is_none(), "Empty hex should return None");
}

// -----------------------------------------------------------------------
// parse_bf_char_line
// -----------------------------------------------------------------------

#[test]
fn test_parse_bf_char_line_basic() {
    let result = parse_bf_char_line("<0041> <0041>");
    assert_eq!(result, Some((0x0041u32, 'A')));
}

#[test]
fn test_parse_bf_char_line_japanese() {
    // CID 1 → U+30A2 (カタカナ 'ア')
    let result = parse_bf_char_line("<0001> <30A2>");
    assert_eq!(result, Some((1u32, '\u{30A2}')));
}

#[test]
fn test_parse_bf_char_line_missing_second_token() {
    let result = parse_bf_char_line("<0041>");
    assert!(result.is_none(), "Should return None with only one token");
}

#[test]
fn test_parse_bf_char_line_space_char() {
    let result = parse_bf_char_line("<0020> <0020>");
    assert_eq!(result, Some((0x0020u32, ' ')));
}

#[test]
fn test_parse_bf_char_line_digit() {
    let result = parse_bf_char_line("<0030> <0030>");
    assert_eq!(result, Some((0x30u32, '0')));
}

// -----------------------------------------------------------------------
// parse_to_unicode — begincmap / endcmap
// -----------------------------------------------------------------------

#[test]
fn test_parse_to_unicode_empty_cmap() {
    let data = b"/CIDInit /ProcSet findresource begin\nbegincmap\nendcmap\n";
    let map = parse_to_unicode(data);
    assert!(map.is_empty(), "Empty cmap should produce empty mapping");
}

#[test]
fn test_parse_to_unicode_single_bfchar() {
    let cmap = b"begincmap\n1 beginbfchar\n<0001> <0041>\nendbfchar\nendcmap\n";
    let map = parse_to_unicode(cmap);
    assert_eq!(map.get(&1), Some(&'A'));
}

#[test]
fn test_parse_to_unicode_multiple_bfchar() {
    let cmap = b"begincmap\n3 beginbfchar\n<0001> <0041>\n<0002> <0042>\n<0003> <0043>\nendbfchar\nendcmap\n";
    let map = parse_to_unicode(cmap);
    assert_eq!(map.get(&1), Some(&'A'));
    assert_eq!(map.get(&2), Some(&'B'));
    assert_eq!(map.get(&3), Some(&'C'));
}

#[test]
fn test_parse_to_unicode_bfrange_simple() {
    // Range: CIDs 0x20..=0x22 → 'A', 'B', 'C' (U+0041..=0x0043)
    let cmap = b"begincmap\n1 beginbfrange\n<0020> <0022> <0041>\nendbfrange\nendcmap\n";
    let map = parse_to_unicode(cmap);
    assert_eq!(map.get(&0x20), Some(&'A'));
    assert_eq!(map.get(&0x21), Some(&'B'));
    assert_eq!(map.get(&0x22), Some(&'C'));
}

#[test]
fn test_parse_to_unicode_bfrange_single_element() {
    let cmap = b"begincmap\n1 beginbfrange\n<0005> <0005> <0041>\nendbfrange\nendcmap\n";
    let map = parse_to_unicode(cmap);
    assert_eq!(map.get(&5), Some(&'A'));
    assert_eq!(map.len(), 1);
}

#[test]
fn test_parse_to_unicode_bfchar_space() {
    let cmap = b"begincmap\n1 beginbfchar\n<0020> <0020>\nendbfchar\nendcmap\n";
    let map = parse_to_unicode(cmap);
    assert_eq!(map.get(&0x20), Some(&' '));
}

#[test]
fn test_parse_to_unicode_bfrange_digits() {
    // CIDs 0x10..=0x19 → '0'..'9' (0x30..=0x39)
    let cmap = b"begincmap\n1 beginbfrange\n<0010> <0019> <0030>\nendbfrange\nendcmap\n";
    let map = parse_to_unicode(cmap);
    assert_eq!(map.get(&0x10), Some(&'0'));
    assert_eq!(map.get(&0x19), Some(&'9'));
    assert_eq!(map.len(), 10);
}

#[test]
fn test_parse_to_unicode_bfchar_and_bfrange_combined() {
    let cmap = b"begincmap\n1 beginbfchar\n<0001> <0041>\nendbfchar\n1 beginbfrange\n<0010> <0011> <0042>\nendbfrange\nendcmap\n";
    let map = parse_to_unicode(cmap);
    assert_eq!(map.get(&1), Some(&'A'));
    assert_eq!(map.get(&0x10), Some(&'B'));
    assert_eq!(map.get(&0x11), Some(&'C'));
}

#[test]
fn test_parse_to_unicode_ignores_malformed_lines() {
    // Malformed entries should not panic or cause errors
    let cmap =
        b"begincmap\n1 beginbfchar\nmalformed line here\n<0001> <0041>\nendbfchar\nendcmap\n";
    let map = parse_to_unicode(cmap);
    assert_eq!(map, HashMap::from([(1, 'A')]));
}

// -----------------------------------------------------------------------
// decode_utf16be_hex_to_char — non-BMP surrogate-pair decoding
// -----------------------------------------------------------------------

/// BMP characters: 4-hex-digit destination → direct Unicode scalar.
#[test]
fn test_decode_utf16be_bmp_char() {
    assert_eq!(decode_utf16be_hex_to_char("0041"), Some('A'));
    assert_eq!(decode_utf16be_hex_to_char("30A2"), Some('\u{30A2}')); // ア
    assert_eq!(decode_utf16be_hex_to_char("0020"), Some(' '));
}

/// Astral characters: 8-hex-digit surrogate pair → supplementary scalar.
/// U+1F600 😀: high=D83D, low=DE00 → "D83DDE00"
#[test]
fn test_decode_utf16be_astral_char_emoji() {
    let result = decode_utf16be_hex_to_char("D83DDE00");
    assert_eq!(
        result,
        Some('\u{1F600}'),
        "D83DDE00 should decode to U+1F600 😀"
    );
}

/// U+10300 𐌀 (Old Italic A): high=D800, low=DF00 → "D800DF00"
#[test]
fn test_decode_utf16be_astral_char_old_italic() {
    let result = decode_utf16be_hex_to_char("D800DF00");
    assert_eq!(
        result,
        Some('\u{10300}'),
        "D800DF00 should decode to U+10300 𐌀"
    );
}

/// An isolated high surrogate must not produce a char (invalid UTF-16).
#[test]
fn test_decode_utf16be_isolated_high_surrogate_returns_none() {
    // "D83D" is a valid high surrogate when paired, but invalid alone.
    let result = decode_utf16be_hex_to_char("D83D");
    // The 4-digit path tries to parse 0xD83D as a Unicode scalar,
    // which fails because surrogates are not valid scalars in Rust.
    assert!(
        result.is_none(),
        "Isolated high surrogate must not produce a char"
    );
}

/// Mismatched surrogates must not produce a char.
#[test]
fn test_decode_utf16be_mismatched_surrogates_returns_none() {
    // 0001 is not a valid low surrogate (0xDC00..=0xDFFF).
    let result = decode_utf16be_hex_to_char("D83D0001");
    assert!(
        result.is_none(),
        "Mismatched surrogates must not produce a char"
    );
}

/// parse_bf_char_line must correctly parse an 8-hex-digit surrogate-pair dest.
#[test]
fn test_parse_bf_char_line_astral_surrogate_pair() {
    // CID 0x14FD (GID 5373, U+10300 in DejaVu) → U+10300 encoded as D800DF00
    let result = parse_bf_char_line("<14FD> <D800DF00>");
    assert_eq!(
        result,
        Some((0x14FDu32, '\u{10300}')),
        "parse_bf_char_line must decode 8-digit surrogate-pair destination",
    );
}

/// parse_to_unicode must handle a CMap stream that uses surrogate-pair dests.
#[test]
fn test_parse_to_unicode_with_surrogate_pair_dest() {
    // A ToUnicode CMap as generated by generate_to_unicode_cmap for U+1F600:
    //   CID 0x0D80 → <D83DDE00> (UTF-16BE surrogate pair for U+1F600)
    let cmap = b"begincmap\n2 beginbfchar\n<0041> <0041>\n<0D80> <D83DDE00>\nendbfchar\nendcmap\n";
    let map = parse_to_unicode(cmap);
    assert_eq!(map.get(&0x0041), Some(&'A'), "BMP char must still parse");
    assert_eq!(
        map.get(&0x0D80),
        Some(&'\u{1F600}'),
        "CID 0x0D80 must map to U+1F600 😀 via surrogate pair",
    );
}

// -----------------------------------------------------------------------
// LoadedFont
// -----------------------------------------------------------------------

#[test]
fn test_loaded_font_cid_to_text_known_cid() {
    let mut cid_to_unicode = HashMap::new();
    cid_to_unicode.insert(65u32, 'A'.to_string());
    let font = LoadedFont {
        subtype: "TrueType".to_string(),
        base_font: String::new(),
        encoding: SimpleEncoding::WinAnsi,
        cid_to_unicode,
        cid_to_gid: CidToGid::Identity,
        font_data: None,
        widths: HashMap::new(),
        default_width: 1000.0,
        units_per_em: 1000,
        ..LoadedFont::default()
    };
    assert_eq!(font.cid_to_text(65), Some("A"));
}

#[test]
fn test_loaded_font_cid_to_text_unknown_cid() {
    let font = LoadedFont {
        subtype: "TrueType".to_string(),
        base_font: String::new(),
        encoding: SimpleEncoding::WinAnsi,
        cid_to_unicode: HashMap::new(),
        cid_to_gid: CidToGid::Identity,
        font_data: None,
        widths: HashMap::new(),
        default_width: 1000.0,
        units_per_em: 1000,
        ..LoadedFont::default()
    };
    assert_eq!(font.cid_to_text(99), None);
}

#[test]
fn test_loaded_font_advance_width_from_widths_table() {
    let mut widths = HashMap::new();
    widths.insert(65u32, 750.0f32);
    let font = LoadedFont {
        subtype: "TrueType".to_string(),
        base_font: String::new(),
        encoding: SimpleEncoding::WinAnsi,
        cid_to_unicode: HashMap::new(),
        cid_to_gid: CidToGid::Identity,
        font_data: None,
        widths,
        default_width: 1000.0,
        units_per_em: 1000,
        ..LoadedFont::default()
    };
    assert!((font.advance_width(65) - 750.0).abs() < 1e-3);
}

#[test]
fn test_loaded_font_advance_width_default_for_unknown_cid() {
    let font = LoadedFont {
        subtype: "TrueType".to_string(),
        base_font: String::new(),
        encoding: SimpleEncoding::WinAnsi,
        cid_to_unicode: HashMap::new(),
        cid_to_gid: CidToGid::Identity,
        font_data: None,
        widths: HashMap::new(),
        default_width: 500.0,
        units_per_em: 1000,
        ..LoadedFont::default()
    };
    assert!((font.advance_width(9999) - 500.0).abs() < 1e-3);
}

#[test]
fn test_loaded_font_subtype_type0_detection() {
    let font = LoadedFont {
        subtype: "Type0".to_string(),
        base_font: String::new(),
        encoding: SimpleEncoding::WinAnsi,
        cid_to_unicode: HashMap::new(),
        cid_to_gid: CidToGid::Identity,
        font_data: None,
        widths: HashMap::new(),
        default_width: 1000.0,
        units_per_em: 1000,
        ..LoadedFont::default()
    };
    assert_eq!(font.subtype, "Type0");
}

#[test]
fn test_loaded_font_no_font_data() {
    let font = LoadedFont {
        subtype: "Type1".to_string(),
        base_font: String::new(),
        encoding: SimpleEncoding::WinAnsi,
        cid_to_unicode: HashMap::new(),
        cid_to_gid: CidToGid::Identity,
        font_data: None,
        widths: HashMap::new(),
        default_width: 1000.0,
        units_per_em: 1000,
        ..LoadedFont::default()
    };
    assert!(font.font_data.is_none());
}

#[test]
fn test_loaded_font_with_embedded_data() {
    let font = LoadedFont {
        subtype: "TrueType".to_string(),
        base_font: String::new(),
        encoding: SimpleEncoding::WinAnsi,
        cid_to_unicode: HashMap::new(),
        cid_to_gid: CidToGid::Identity,
        font_data: Some(vec![0u8; 100]),
        widths: HashMap::new(),
        default_width: 1000.0,
        units_per_em: 1000,
        ..LoadedFont::default()
    };
    assert!(font.font_data.is_some());
    assert_eq!(
        font.font_data.as_ref().expect("test: should succeed").len(),
        100
    );
}

// -----------------------------------------------------------------------
// parse_widths_array — PDF "W" format
// -----------------------------------------------------------------------

#[test]
fn test_parse_widths_array_range_form() {
    use crate::parser::PdfObject;
    // [10 12 750] means CIDs 10, 11, 12 all have width 750
    let arr = vec![
        PdfObject::Integer(10),
        PdfObject::Integer(12),
        PdfObject::Real(750.0),
    ];
    let map = parse_widths_array(&Objects::default(), &arr, &Diagnostics::default());
    assert!((map[&10] - 750.0).abs() < 1e-3);
    assert!((map[&11] - 750.0).abs() < 1e-3);
    assert!((map[&12] - 750.0).abs() < 1e-3);
    assert_eq!(map.len(), 3);
}

#[test]
fn test_parse_widths_array_individual_form() {
    use crate::parser::PdfObject;
    // [10 [600 700 800]] means CID 10→600, 11→700, 12→800
    let inner = vec![
        PdfObject::Real(600.0),
        PdfObject::Real(700.0),
        PdfObject::Real(800.0),
    ];
    let arr = vec![PdfObject::Integer(10), PdfObject::Array(inner)];
    let map = parse_widths_array(&Objects::default(), &arr, &Diagnostics::default());
    assert!((map[&10] - 600.0).abs() < 1e-3);
    assert!((map[&11] - 700.0).abs() < 1e-3);
    assert!((map[&12] - 800.0).abs() < 1e-3);
}

#[test]
fn test_parse_widths_array_empty() {
    let map = parse_widths_array(&Objects::default(), &[], &Diagnostics::default());
    assert!(map.is_empty());
}

#[test]
fn test_loaded_font_cid_to_text_multiple_mappings() {
    let mut cid_to_unicode = HashMap::new();
    cid_to_unicode.insert(32u32, ' '.to_string());
    cid_to_unicode.insert(65u32, 'A'.to_string());
    cid_to_unicode.insert(97u32, 'a'.to_string());
    let font = LoadedFont {
        subtype: "TrueType".to_string(),
        base_font: String::new(),
        encoding: SimpleEncoding::WinAnsi,
        cid_to_unicode,
        cid_to_gid: CidToGid::Identity,
        font_data: None,
        widths: HashMap::new(),
        default_width: 1000.0,
        units_per_em: 1000,
        ..LoadedFont::default()
    };
    assert_eq!(font.cid_to_text(32), Some(" "));
    assert_eq!(font.cid_to_text(65), Some("A"));
    assert_eq!(font.cid_to_text(97), Some("a"));
    assert_eq!(font.cid_to_text(0), None);
}

#[test]
fn test_loaded_font_with_embedded_data_length() {
    let font = LoadedFont {
        subtype: "TrueType".to_string(),
        base_font: String::new(),
        encoding: SimpleEncoding::WinAnsi,
        cid_to_unicode: HashMap::new(),
        cid_to_gid: CidToGid::Identity,
        font_data: Some(vec![0u8; 100]),
        widths: HashMap::new(),
        default_width: 1000.0,
        units_per_em: 1000,
        ..LoadedFont::default()
    };
    assert!(font.font_data.is_some());
    assert_eq!(
        font.font_data.as_ref().expect("test: should succeed").len(),
        100
    );
}

// -----------------------------------------------------------------------
// ToUnicode: forms that real files use
// -----------------------------------------------------------------------

/// Several entries on one line, ligatures, and arrays of destinations
/// (ISO 32000-1 §9.10.3)
#[test]
fn test_to_unicode_accepts_all_forms() {
    let cmap = b"2 beginbfchar <01> <006600660069> <02> <0041> endbfchar\n\
        2 beginbfrange <0010> <0012> [<0058> <00590059> <005A>]\n\
        <20><21><D83DDE00> endbfrange";
    let diagnostics = Diagnostics::default();
    let map = super::parse_to_unicode(cmap, &diagnostics);
    let expected = [
        (0x01, "ffi"),
        (0x02, "A"),
        (0x10, "X"),
        (0x11, "YY"),
        (0x12, "Z"),
        (0x20, "\u{1F600}"),
        (0x21, "\u{1F601}"),
    ];
    assert_eq!(map, expected.map(|(k, v)| (k, v.to_string())).into());
    assert!(diagnostics.is_empty());
}

/// A range of 2^32 codes used to be expanded.
#[test]
fn test_to_unicode_huge_range_is_reported_not_expanded() {
    let cmap = b"3 beginbfrange <00000000> <FFFFFFFF> <0041>\n\
        <0005> <0001> <0041> <0001> <0001> <0042> endbfrange";
    let diagnostics = Diagnostics::default();
    let map = super::parse_to_unicode(cmap, &diagnostics);
    assert_eq!(map, HashMap::from([(1, "B".to_string())]));
    assert!(!diagnostics.is_empty());
}

// -----------------------------------------------------------------------
// Widths and encodings
// -----------------------------------------------------------------------

/// `[0 4294967295 500]` used to fill the memory. CIDs end at 65535.
#[test]
fn test_widths_array_ignores_impossible_ranges() {
    let array = [0, 4_294_967_295, 500, -3, 5, 1, 7, 7, 250].map(PdfObject::Integer);
    let diagnostics = Diagnostics::default();
    let map = parse_widths_array(&Objects::default(), &array, &diagnostics);
    assert_eq!(map.get(&7), Some(&250.0));
    assert_eq!(map.get(&0), None);
    assert!(!diagnostics.is_empty());
}

#[test]
fn test_cid_to_gid() {
    assert_eq!(CidToGid::Identity.gid(77), 77);
    assert_eq!(CidToGid::Identity.gid(70_000), 0);
    let map = CidToGid::Map(vec![0, 5]);
    assert_eq!([map.gid(0), map.gid(1), map.gid(2)], [0, 5, 0]);
}

#[test]
fn test_glyph_names() {
    assert_eq!(glyph_name_to_char("A"), Some('A'));
    assert_eq!(glyph_name_to_char("space"), Some(' '));
    assert_eq!(glyph_name_to_char("uni20AC"), Some('\u{20AC}'));
    assert_eq!(glyph_name_to_char("u1F600"), Some('\u{1F600}'));
    for unknown in ["", "1", "eacute", "uniD800", "u+041", "ug12"] {
        assert_eq!(glyph_name_to_char(unknown), None, "{unknown}");
    }
}
