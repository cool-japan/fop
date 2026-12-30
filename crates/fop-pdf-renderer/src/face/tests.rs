use super::*;
use tiny_skia::PathSegment::{Close, CubicTo, LineTo, MoveTo, QuadTo};
use tiny_skia::{PathSegment, Point as P};

fn be16(values: &[i32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|&value| (value as u16).to_be_bytes())
        .collect()
}

/// A font file with 1000 units per em and the given tables besides `head`,
/// `hhea` and `maxp`
fn font(sfnt: &[u8; 4], glyph_count: u16, tables: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut head = vec![0; 54];
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[51] = 1; // long offsets in loca
    let mut hhea = vec![0; 36];
    hhea[34..36].copy_from_slice(&glyph_count.to_be_bytes());
    let mut maxp = vec![0; 32];
    maxp[1] = 1;
    maxp[4..6].copy_from_slice(&glyph_count.to_be_bytes());
    let mut tables = tables.to_vec();
    tables.extend([(b"head", head), (b"hhea", hhea), (b"maxp", maxp)]);
    tables.sort_by_key(|(tag, _)| **tag);

    let mut out = sfnt.to_vec();
    out.extend(be16(&[tables.len() as i32, 0, 0, 0]));
    let mut offset = out.len() + 16 * tables.len();
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        for value in [0, offset, data.len()] {
            out.extend((value as u32).to_be_bytes());
        }
        offset += data.len();
    }
    out.extend(tables.into_iter().flat_map(|(_, data)| data));
    out
}

fn truetype(glyphs: &[Vec<u8>]) -> Vec<u8> {
    let mut loca = 0u32.to_be_bytes().to_vec();
    let mut glyf = Vec::new();
    for glyph in glyphs {
        glyf.extend_from_slice(glyph);
        loca.extend((glyf.len() as u32).to_be_bytes());
    }
    // Not a multiple of four, as in some fonts
    loca.push(0);
    font(
        &[0, 1, 0, 0],
        glyphs.len() as u16,
        &[(b"glyf", glyf), (b"loca", loca)],
    )
}

/// A glyph with one contour of points (x, y, on the curve)
fn contour(points: &[(i32, i32, bool)]) -> Vec<u8> {
    let mut out = be16(&[1, 0, 0, 0, 0, points.len() as i32 - 1, 0]);
    out.extend(points.iter().map(|&(.., on)| u8::from(on)));
    for coordinate in [|p: &(i32, i32, bool)| p.0, |p: &(i32, i32, bool)| p.1] {
        let mut previous = 0;
        for point in points {
            out.extend(be16(&[coordinate(point) - previous]));
            previous = coordinate(point);
        }
    }
    out
}

/// A composite glyph from components: flags, glyph and the words after them
fn composite(components: &[(i32, i32, &[i32])]) -> Vec<u8> {
    const MORE_COMPONENTS: i32 = 0x20;
    let mut out = be16(&[-1, 0, 0, 0, 0]);
    for (i, (flags, glyph, rest)) in components.iter().enumerate() {
        let more = if i + 1 < components.len() {
            MORE_COMPONENTS
        } else {
            0
        };
        out.extend(be16(&[flags | more, *glyph]));
        out.extend(be16(rest));
    }
    out
}

fn segments(data: &[u8], glyph: u16) -> Vec<PathSegment> {
    let face = Face::parse(data, 0).expect("test: parse font");
    let path = if face.has_truetype_outlines() {
        face.outline(glyph)
    } else {
        face.cff_outline(glyph).map(|outline| outline.path)
    };
    let path = path.expect("test: valid glyph");
    path.map_or(Vec::new(), |path| path.segments().collect())
}

/// Left, bottom, right and top of the points
fn bounds(data: &[u8], glyph: u16) -> [f32; 4] {
    let face = Face::parse(data, 0).expect("test: parse font");
    let path = face.outline(glyph).expect("test: valid glyph");
    let bounds = path.expect("test: outline").bounds();
    [bounds.left(), bounds.top(), bounds.right(), bounds.bottom()]
}

fn p(x: f32, y: f32) -> P {
    P::from_xy(x, y)
}

// ---------------------------------------------------------------------------
// Contours (OpenType, glyf: two control points in a row have an implied point
// in their middle)
// ---------------------------------------------------------------------------

#[test]
fn contour_that_starts_on_the_curve() {
    let data = truetype(&[contour(&[
        (0, 0, true),
        (100, 0, false),
        (100, 100, false),
        (0, 100, true),
    ])]);
    let expected = [
        MoveTo(p(0.0, 0.0)),
        QuadTo(p(100.0, 0.0), p(100.0, 50.0)),
        QuadTo(p(100.0, 100.0), p(0.0, 100.0)),
        LineTo(p(0.0, 0.0)),
        Close,
    ];
    assert_eq!(segments(&data, 0), expected);
}

#[test]
fn contour_that_starts_with_a_control_point() {
    // The second point is on the curve: it is the origin.
    let data = truetype(&[contour(&[(0, 0, false), (100, 0, true), (0, 100, true)])]);
    let expected = [
        MoveTo(p(100.0, 0.0)),
        LineTo(p(0.0, 100.0)),
        QuadTo(p(0.0, 0.0), p(100.0, 0.0)),
        Close,
    ];
    assert_eq!(segments(&data, 0), expected);

    // No point is on the curve: four arcs between the middles of the sides.
    let square = [(0, 0), (100, 0), (100, 100), (0, 100)];
    let data = truetype(&[contour(&square.map(|(x, y)| (x, y, false)))]);
    let expected = [
        MoveTo(p(50.0, 0.0)),
        QuadTo(p(100.0, 0.0), p(100.0, 50.0)),
        QuadTo(p(100.0, 100.0), p(50.0, 100.0)),
        QuadTo(p(0.0, 100.0), p(0.0, 50.0)),
        QuadTo(p(0.0, 0.0), p(50.0, 0.0)),
        Close,
    ];
    assert_eq!(segments(&data, 0), expected);
}

// ---------------------------------------------------------------------------
// Composite glyphs
// ---------------------------------------------------------------------------

const WORDS: i32 = 0x0001;
const OFFSETS: i32 = 0x0002;
const SCALE: i32 = 0x0008;
const TWO_BY_TWO: i32 = 0x0080;
const SCALED_OFFSET: i32 = 0x0800;
/// 1.0 as F2DOT14
const ONE: i32 = 1 << 14;

/// Glyph 0: a triangle 100 wide and 200 high
fn triangle() -> Vec<u8> {
    contour(&[(0, 0, true), (100, 0, true), (0, 200, true)])
}

#[test]
fn components_are_moved_and_transformed() {
    let data = truetype(&[
        triangle(),
        composite(&[(WORDS | OFFSETS, 0, &[300, -40])]),
        // Half as large; the offset stays as it is.
        composite(&[(WORDS | OFFSETS | SCALE, 0, &[300, 40, ONE / 2])]),
        // The offset is scaled as well.
        composite(&[(
            WORDS | OFFSETS | SCALE | SCALED_OFFSET,
            0,
            &[300, 40, ONE / 2],
        )]),
        // Turned by 90 degrees counterclockwise: x' = -y, y' = x
        composite(&[(WORDS | OFFSETS | TWO_BY_TWO, 0, &[0, 0, 0, ONE, -ONE, 0])]),
        // Nested: twice 0.5 and once the offset of the inner glyph halved
        composite(&[(WORDS | OFFSETS | SCALE, 2, &[0, 0, ONE / 2])]),
    ]);
    assert_eq!(bounds(&data, 0), [0.0, 0.0, 100.0, 200.0]);
    assert_eq!(bounds(&data, 1), [300.0, -40.0, 400.0, 160.0]);
    assert_eq!(bounds(&data, 2), [300.0, 40.0, 350.0, 140.0]);
    assert_eq!(bounds(&data, 3), [150.0, 20.0, 200.0, 120.0]);
    assert_eq!(bounds(&data, 4), [-200.0, 0.0, 0.0, 100.0]);
    assert_eq!(bounds(&data, 5), [150.0, 20.0, 175.0, 70.0]);
}

/// Without ARGS_ARE_XY_VALUES the arguments are the numbers of two points that
/// have to coincide.
#[test]
fn components_are_attached_at_points() {
    let data = truetype(&[
        triangle(),
        // The first point of the second triangle lies on the top of the first.
        composite(&[(WORDS | OFFSETS, 0, &[10, 0]), (WORDS, 0, &[2, 0])]),
        // There is no point 9.
        composite(&[(WORDS | OFFSETS, 0, &[0, 0]), (WORDS, 0, &[9, 0])]),
    ]);
    // 10 + 100 wide; 200 + 200 high
    assert_eq!(bounds(&data, 1), [10.0, 0.0, 110.0, 400.0]);
    let face = Face::parse(&data, 0).expect("test: parse font");
    assert_eq!(face.outline(2), Err(InvalidGlyph));
}

/// A composite glyph whose data ends before its last component is not drawn in
/// part.
#[test]
fn composite_glyphs_that_are_cut_off() {
    let whole = composite(&[
        (WORDS | OFFSETS, 0, &[10, 0]),
        (WORDS | OFFSETS | SCALE, 0, &[0, 5, ONE]),
    ]);
    // Ten bytes of header, eight for the first component, ten for the second
    assert_eq!(whole.len(), 28);
    let mut glyphs = vec![triangle()];
    glyphs.extend((10..=28).map(|length| whole[..length].to_vec()));
    let data = truetype(&glyphs);
    let face = Face::parse(&data, 0).expect("test: parse font");
    for glyph in 1..=18 {
        assert_eq!(face.outline(glyph), Err(InvalidGlyph), "{glyph}");
        assert_eq!(crate::font::ttf_glyph_bbox(&data, glyph), None);
    }
    assert_eq!(bounds(&data, 19), [0.0, 0.0, 110.0, 205.0]);
}

/// 25 glyphs, each of which contains the one before twice, stand for 2^25
/// triangles.
#[test]
fn box_of_a_glyph_is_limited() {
    let mut glyphs = vec![triangle()];
    for i in 0..25 {
        glyphs.push(composite(&[
            (WORDS | OFFSETS, i, &[0, 0]),
            (WORDS | OFFSETS, i, &[10, -5]),
        ]));
    }
    let data = truetype(&glyphs);
    let bbox = |glyph| crate::font::ttf_glyph_bbox(&data, glyph);
    assert_eq!(bbox(0), Some([0.0, 0.0, 100.0, 200.0]));
    assert_eq!(bbox(2), Some([0.0, -10.0, 120.0, 200.0]));
    assert_eq!(bbox(25), None);
}

#[test]
fn empty_and_damaged_glyphs() {
    let mut truncated = triangle();
    truncated.truncate(20);
    let data = truetype(&[
        Vec::new(),
        be16(&[0, 0, 0, 0, 0]),
        truncated,
        composite(&[(WORDS | OFFSETS, 3, &[0, 0])]),
        composite(&[(WORDS | OFFSETS, 77, &[0, 0])]),
        contour(&[(5, 5, true)]),
    ]);
    let face = Face::parse(&data, 0).expect("test: parse font");
    let empty = |glyph| face.outline(glyph).map(|path| path.is_none());
    assert_eq!(empty(0), Ok(true));
    assert_eq!(empty(1), Ok(true));
    assert_eq!(empty(2), Err(InvalidGlyph)); // data ends early
    assert_eq!(empty(3), Err(InvalidGlyph)); // contains itself
    assert_eq!(empty(4), Err(InvalidGlyph)); // no such component
    assert_eq!(empty(5), Ok(true)); // a single point has no area
    assert_eq!(empty(6), Err(InvalidGlyph)); // no such glyph
}

// ---------------------------------------------------------------------------
// CFF
// ---------------------------------------------------------------------------

/// CFF INDEX with one-byte offsets (Adobe Technical Note 5176, section 5)
fn index(entries: &[&[u8]]) -> Vec<u8> {
    let mut out = be16(&[entries.len() as i32]);
    if entries.is_empty() {
        return out;
    }
    let mut offset = 1;
    out.extend([1, offset]);
    for entry in entries {
        offset += entry.len() as u8;
        out.push(offset);
    }
    out.extend(entries.concat());
    out
}

/// An installed font may have CFF outlines, such as the URW base 35 fonts.
#[test]
fn cff_outline() {
    // Type 2 charstring (Technical Note 5177): numbers are -107..=107 as one
    // byte with the bias 139.
    let number = |value: i32| (value + 139) as u8;
    let glyph: Vec<u8> = [
        &[number(10), number(20), 21][..], // 10 20 rmoveto
        &[number(100), 6],                 // 100 hlineto
        &[
            number(0),
            number(50),
            number(-20),
            number(30),
            number(-30),
            number(10),
            8,
        ], // rrcurveto
        &[14],                             // endchar
    ]
    .concat();
    let charstrings = index(&[&[14], &glyph]);
    let header = [1, 0, 4, 1];
    let names = index(&[b"T"]);
    let after_top_dict = [index(&[]), index(&[])].concat();
    // CharStrings is operator 17 and Private 18; both offsets are 16-bit
    // numbers with the prefix 28, so the Top DICT has 11 bytes.
    let top_dict_index = 2 + 1 + 2 + 11;
    let offset = header.len() + names.len() + top_dict_index + after_top_dict.len();
    let private = offset + charstrings.len();
    let mut top_dict = vec![28];
    top_dict.extend(be16(&[offset as i32]));
    top_dict.extend([17, 28]);
    top_dict.extend(be16(&[0]));
    top_dict.push(28);
    top_dict.extend(be16(&[private as i32]));
    top_dict.push(18);
    let top_dict = index(&[&top_dict]);
    assert_eq!(top_dict.len(), top_dict_index);
    let cff = [
        header.to_vec(),
        names,
        top_dict,
        after_top_dict,
        charstrings,
    ]
    .concat();
    let data = font(b"OTTO", 2, &[(b"CFF ", cff)]);

    let face = Face::parse(&data, 0).expect("test: parse font");
    assert!(!face.has_truetype_outlines());
    let path = |glyph| face.cff_outline(glyph).map(|outline| outline.path);
    assert_eq!(path(0), Ok(None));
    assert_eq!(path(2), Err(InvalidGlyph));
    // One for each charstring, and its bytes
    let work = |glyph| face.cff_outline(glyph).map(|outline| outline.work);
    assert_eq!((work(0), work(1)), (Ok(2), Ok(glyph.len() + 1)));
    let expected = [
        MoveTo(p(10.0, 20.0)),
        LineTo(p(110.0, 20.0)),
        // Each point relative to the one before
        CubicTo(p(110.0, 70.0), p(90.0, 100.0), p(60.0, 110.0)),
        Close,
    ];
    assert_eq!(segments(&data, 1), expected);
}

// ---------------------------------------------------------------------------
// cmap, name, OS/2, post, hmtx
// ---------------------------------------------------------------------------

/// A subtable of format 6 that maps consecutive codes
fn cmap_subtable(first: i32, glyphs: &[i32]) -> Vec<u8> {
    let count = glyphs.len() as i32;
    let mut out = be16(&[6, 10 + 2 * count, 0, first, count]);
    out.extend(be16(glyphs));
    out
}

/// `cmap` with subtables (platform, encoding, data)
fn cmap(subtables: &[(i32, i32, Vec<u8>)]) -> Vec<u8> {
    let mut out = be16(&[0, subtables.len() as i32]);
    let mut offset = 4 + 8 * subtables.len();
    for (platform, encoding, data) in subtables {
        out.extend(be16(&[*platform, *encoding]));
        out.extend((offset as u32).to_be_bytes());
        offset += data.len();
    }
    out.extend(subtables.iter().flat_map(|(.., data)| data.clone()));
    out
}

#[test]
fn cmap_selection() {
    let data = font(
        &[0, 1, 0, 0],
        9,
        &[(
            b"cmap",
            cmap(&[
                (1, 0, cmap_subtable(0x41, &[1])),
                (3, 0, cmap_subtable(0xF042, &[2])),
                // Not Unicode: Shift-JIS, and the wrong format for (3, 10)
                (3, 2, cmap_subtable(0x43, &[3])),
                (3, 10, cmap_subtable(0x43, &[4])),
                // Glyph 0 is the one for missing characters.
                (0, 3, cmap_subtable(0x44, &[0, 5])),
                (3, 1, cmap_subtable(0x44, &[6, 7])),
            ]),
        )],
    );
    let face = Face::parse(&data, 0).expect("test: parse font");
    assert_eq!(face.cmap_count(), 6);
    let unicode = ['A', 'B', 'C', 'D', 'E', 'F'].map(|c| face.glyph_index(c));
    assert_eq!(unicode, [None, None, None, Some(6), Some(5), None]);
    let symbolic = [0x41, 0x42, 0xF042, 0x43].map(|code| face.symbolic_glyph_index(code));
    assert_eq!(symbolic, [Some(1), Some(2), Some(2), None]);
}

#[test]
fn names_and_style() {
    let utf16 =
        |text: &str| -> Vec<u8> { text.encode_utf16().flat_map(u16::to_be_bytes).collect() };
    let [family, japanese] = ["Test", "\u{30C6}\u{30B9}\u{30C8}"].map(utf16);
    let mut name = be16(&[0, 4, 6 + 4 * 12]);
    let lengths = [family.len(), japanese.len()].map(|length| length as i32);
    name.extend(be16(&[1, 0, 0, 1, lengths[0], 0])); // Mac OS Roman: ignored
    name.extend(be16(&[3, 1, 0x409, 1, lengths[0], 0]));
    name.extend(be16(&[3, 1, 0x409, 4, lengths[0], 0])); // the full name
    name.extend(be16(&[3, 1, 0x411, 1, lengths[1], lengths[0]]));
    name.extend([family, japanese].concat());

    let style = |version: i32, selection: i32, italic_angle: i32| {
        let mut os2 = vec![0; 96];
        os2[0..2].copy_from_slice(&be16(&[version]));
        os2[62..64].copy_from_slice(&be16(&[selection]));
        let mut post = vec![0; 32];
        post[1] = 3;
        post[4..8].copy_from_slice(&(italic_angle << 16).to_be_bytes());
        let tables = [(b"name", name.clone()), (b"OS/2", os2), (b"post", post)];
        let data = font(&[0, 1, 0, 0], 1, &tables);
        let face = Face::parse(&data, 0).expect("test: parse font");
        assert_eq!(face.families(), ["Test", "\u{30C6}\u{30B9}\u{30C8}"]);
        (face.is_bold(), face.is_italic())
    };
    assert_eq!(style(4, 0, 0), (false, false));
    assert_eq!(style(4, 1 << 5, 0), (true, false));
    assert_eq!(style(4, 1, 0), (false, true));
    assert_eq!(style(4, 1 << 9, 0), (false, true));
    assert_eq!(style(3, 1 << 9, 0), (false, false)); // reserved before version 4
    assert_eq!(style(4, 1 << 5, -12), (true, true));
}

#[test]
fn advance_widths() {
    let hmtx = be16(&[250, 0, 600, 0]);
    let mut data = font(&[0, 1, 0, 0], 2, &[(b"hmtx", hmtx)]);
    let widths = |data: &[u8]| {
        let face = Face::parse(data, 0).expect("test: parse font");
        [0, 1, 2].map(|glyph| face.advance(glyph))
    };
    assert_eq!(widths(&data), [Some(250), Some(600), None]);
    assert_eq!(crate::font::ttf_advance_width(&data, 0, 500), 500.0);
    // One metric only: the last one applies to all further glyphs.
    let hhea = data
        .windows(4)
        .position(|tag| tag == b"hhea")
        .expect("test: hhea");
    let offset = u32::from_be_bytes([
        data[hhea + 8],
        data[hhea + 9],
        data[hhea + 10],
        data[hhea + 11],
    ]) as usize;
    data[offset + 35] = 1;
    assert_eq!(widths(&data), [Some(250), Some(250), None]);
}

#[test]
fn unusable_fonts() {
    let error = |data: &[u8], index| Face::parse(data, index).err();
    let good = truetype(&[Vec::new()]);
    assert_eq!(error(&good, 0), None);
    assert_eq!(error(&good, 1), Some(ReadError::InvalidCollectionIndex(1)));
    assert!(error(&good[..11], 0).is_some());
    assert!(error(b"%!PS-AdobeFont-1.0", 0).is_some());
    let no_glyphs = truetype(&[]);
    assert_eq!(
        error(&no_glyphs, 0),
        Some(ReadError::MalformedData("the font has no glyphs"))
    );
}
