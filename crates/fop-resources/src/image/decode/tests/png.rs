use super::*;
use crate::image::{ColorModel, Density, Orientation};
use oxiarc_png::chunk::{write_chunk, SIGNATURE};

/// A PNG file around rows that begin with their filter
fn file(header: (u32, u32, u8, u8, u8), before: &[(&[u8; 4], Vec<u8>)], rows: &[u8]) -> Vec<u8> {
    let (width, height, bits, color, interlace) = header;
    let mut ihdr = [width.to_be_bytes(), height.to_be_bytes()].concat();
    ihdr.extend([bits, color, 0, 0, interlace]);
    let mut file = SIGNATURE.to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        write_chunk(&mut file, oxiarc_png::chunk::ChunkType(*kind), data).expect("test: chunk");
    };
    chunk(b"IHDR", &ihdr);
    for (kind, data) in before {
        chunk(kind, data);
    }
    chunk(b"IDAT", &zlib(rows));
    chunk(b"IEND", &[]);
    file
}

/// RFC 1950 and 1951 with one block that is not compressed
fn zlib(data: &[u8]) -> Vec<u8> {
    let length = u16::try_from(data.len()).expect("test: a small picture");
    let (a, b) = data.iter().fold((1u32, 0u32), |(a, b), &byte| {
        let a = (a + u32::from(byte)) % 65521;
        (a, (b + a) % 65521)
    });
    let mut zlib = vec![0x78, 0x01, 0x01];
    zlib.extend(length.to_le_bytes());
    zlib.extend((!length).to_le_bytes());
    zlib.extend(data);
    zlib.extend((b << 16 | a).to_be_bytes());
    zlib
}

/// Rows of samples without a filter
fn rows(values: &[u16], per_row: usize, bits: u32) -> Vec<u8> {
    let packed = pack(values, per_row, bits);
    let length = (per_row * bits as usize).div_ceil(8);
    packed
        .chunks(length)
        .flat_map(|row| [&[0], row].concat())
        .collect()
}

/// `count` values that reach from 0 to the greatest one with these bits
fn ramp(count: usize, bits: u32) -> Vec<u16> {
    let greatest = (1u32 << bits) - 1;
    (0..count as u32)
        .map(|i| (i * greatest / (count as u32 - 1)) as u16)
        .collect()
}

fn values(raster: &Raster) -> Vec<u16> {
    match &raster.samples {
        Samples::U8(data) => data.iter().map(|&v| v.into()).collect(),
        Samples::U16(data) => data.clone(),
        Samples::Bits1(data) => {
            let width = raster.width as usize;
            let bit = |row: &[u8], x: usize| u16::from(row[x / 8] >> (7 - x % 8) & 1);
            data.chunks(width.div_ceil(8))
                .flat_map(|row| (0..width).map(move |x| bit(row, x)))
                .collect()
        }
    }
}

const PALETTE: [[u8; 3]; 4] = [[1, 2, 3], [40, 50, 60], [70, 80, 90], [255, 0, 128]];

fn plte() -> (&'static [u8; 4], Vec<u8>) {
    (b"PLTE", PALETTE.concat())
}

pub(super) fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let gray = rows(&ramp(35, 1), 7, 1);
    let rgba = rows(&ramp(48, 16), 16, 16);
    let indexed = rows(&[0, 1, 2, 3, 3, 2, 1, 0, 1], 3, 2);
    let trns = (b"tRNS", vec![0, 128]);
    vec![
        ("grey PNG", file((7, 5, 1, 0, 0), &[], &gray)),
        ("RGBA PNG", file((4, 3, 16, 6, 0), &[], &rgba)),
        (
            "indexed PNG",
            file((3, 3, 2, 3, 0), &[plte(), trns], &indexed),
        ),
        ("interlaced PNG", adam7().0),
    ]
}

/// A file with the right checksums that does not have the pixels it claims
pub(super) fn claiming(side: u32) -> Vec<u8> {
    file((side, side, 16, 6, 0), &[], &[0; 9])
}

#[test]
fn every_colour_type_and_depth() {
    let (width, height) = (5, 3);
    let kinds: [(u8, usize, &[u32]); 5] = [
        (0, 1, &[1, 2, 4, 8, 16]),
        (2, 3, &[8, 16]),
        (3, 1, &[1, 2, 4, 8]),
        (4, 2, &[8, 16]),
        (6, 4, &[8, 16]),
    ];
    for (color, components, depths) in kinds {
        for &bits in depths {
            let what = format!("colour type {color} with {bits} bits");
            let per_row = width as usize * components;
            let stored = if color == 3 {
                (0..15).map(|i| i % (1 << bits.min(2))).collect()
            } else {
                ramp(per_row * height as usize, bits)
            };
            let before = if color == 3 { vec![plte()] } else { vec![] };
            let header = (width, height, bits as u8, color, 0);
            let file = file(header, &before, &rows(&stored, per_row, bits));

            let info = probe(&file).expect(&what);
            assert_eq!((info.width, info.height), (width, height), "{what}");
            assert_eq!(u32::from(info.bits), bits, "{what}");
            assert_eq!(info.alpha, color >= 4, "{what}");
            let raster = load(&file).expect(&what);

            // Fewer than 8 bits are brought to the range of 8, except for 1 bit.
            let out_bits = if matches!(bits, 2 | 4) { 8 } else { bits };
            assert_eq!(u32::from(raster.samples.bits()), out_bits, "{what}");
            let has_alpha = color >= 4;
            let is_alpha = |i: usize| has_alpha && i % components == components - 1;
            let factor = |bits| match bits {
                2 if color != 3 => 85,
                4 if color != 3 => 17,
                _ => 1,
            };
            let colors: Vec<u16> = (0..stored.len())
                .filter(|&i| !is_alpha(i))
                .map(|i| stored[i] * factor(bits))
                .collect();
            assert_eq!(values(&raster), colors, "{what}");
            let alpha: Vec<u8> = (0..stored.len())
                .filter(|&i| is_alpha(i))
                .map(|i| match bits {
                    8 => stored[i] as u8,
                    _ => (f64::from(stored[i]) / 257.0).round() as u8,
                })
                .collect();
            assert_eq!(raster.alpha.unwrap_or_default(), alpha, "{what}");
            let model = match (color, &raster.color) {
                (0 | 4, RasterColor::Gray) => ColorModel::Gray,
                (2 | 6, RasterColor::Rgb) => ColorModel::Rgb,
                (3, RasterColor::Indexed(table)) => {
                    assert_eq!(table[..], PALETTE, "{what}");
                    ColorModel::Indexed
                }
                (_, other) => panic!("{what}: {other:?}"),
            };
            assert_eq!(info.color, model, "{what}");
        }
    }
}

#[test]
fn filters_refer_to_the_pixels_around() {
    // The five filters of section 9.2, one for each row of three grey pixels
    let filtered = [
        [0, 10, 20, 30], // as it is
        [1, 5, 5, 5],    // plus the left one
        [2, 1, 1, 1],    // plus the upper one
        [3, 10, 10, 10], // plus the mean of both, rounded down
        [4, 1, 1, 255],  // plus the nearest of left, upper and upper left
    ];
    let file = file((3, 5, 8, 0, 0), &[], &filtered.concat());
    let expected = [
        10, 20, 30, //
        5, 10, 15, //
        6, 11, 16, //
        13, 22, 29, // 10 + 6/2, 10 + (13 + 11)/2, 10 + (22 + 16)/2
        14, 23, 28, // 1 + 13; 1 + 22, since 14 + 22 - 13 = 23; -1 + 29
    ];
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(expected.to_vec()));
}

/// A picture of 9 x 10 pixels in the seven passes of Adam7
fn adam7() -> (Vec<u8>, Vec<u8>) {
    let pixel = |x: u32, y: u32| (y * 16 + x) as u8;
    let passes = [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ];
    let mut data = Vec::new();
    for (left, top, dx, dy) in passes {
        for y in (top..10).step_by(dy) {
            data.push(0);
            data.extend((left..9).step_by(dx).map(|x| pixel(x, y)));
        }
    }
    let expected = (0..10).flat_map(|y| (0..9).map(move |x| pixel(x, y)));
    (file((9, 10, 8, 0, 1), &[], &data), expected.collect())
}

#[test]
fn interlacing() {
    let (file, expected) = adam7();
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(expected));

    // Four pixels of 2 bits in a row of 5: passes 1, 2, 4 and 6
    let data = [0, 0, 0, 0b1000_0000, 0, 0b0100_0000, 0, 0b1101_0000];
    let file = self::file((5, 1, 2, 0, 1), &[], &data);
    // Pixel 0 is in pass 1, 4 in pass 2, 2 in pass 4, 1 and 3 in pass 6.
    let expected = [0, 255, 85, 85, 170];
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(expected.to_vec()));
}

#[test]
fn transparency_of_one_colour() {
    let alpha = |header: (u32, u32, u8, u8, u8), stored: &[u16], key: &[u16]| {
        let trns = key.iter().flat_map(|v| v.to_be_bytes()).collect();
        let components = if header.3 == 2 { 3 } else { 1 };
        let per_row = header.0 as usize * components;
        let rows = rows(stored, per_row, header.2.into());
        let file = file(header, &[(b"tRNS", trns)], &rows);
        assert!(probe(&file).expect("test: probe").alpha);
        load(&file).expect("test: decode").alpha
    };
    let expected = Some(vec![255, 0, 255]);
    assert_eq!(alpha((3, 1, 1, 0, 0), &[0, 1, 0], &[1]), expected);
    assert_eq!(alpha((3, 1, 2, 0, 0), &[0, 2, 3], &[2]), expected);
    assert_eq!(alpha((3, 1, 8, 0, 0), &[7, 8, 9], &[8]), expected);
    // All 16 bits count.
    let words = [0x1234, 0x1235, 0x1236];
    assert_eq!(alpha((3, 1, 16, 0, 0), &words, &[0x1235]), expected);
    let rgb = [1, 2, 3, 1, 2, 4, 1, 2, 5];
    assert_eq!(alpha((3, 1, 8, 2, 0), &rgb, &[1, 2, 4]), expected);
    let rgb = [0x100, 2, 3, 0x101, 2, 3, 0x201, 2, 3];
    assert_eq!(alpha((3, 1, 16, 2, 0), &rgb, &[0x101, 2, 3]), expected);
    // Bits that the samples do not have do not count (11.3.1.1 of the
    // specification, third edition).
    assert_eq!(alpha((3, 1, 2, 0, 0), &[0, 2, 3], &[0xfffe]), expected);
    let rgb = [1, 2, 3, 1, 2, 4, 1, 2, 5];
    let key = [0x0101, 0xff02, 0x8004];
    assert_eq!(alpha((3, 1, 8, 2, 0), &rgb, &key), expected);
    // No pixel has the colour, so nothing is transparent.
    assert_eq!(alpha((3, 1, 8, 0, 0), &[7, 8, 9], &[10]), None);
}

#[test]
fn transparency_of_a_colour_table() {
    for bits in [2, 4, 8] {
        let rows = rows(&[0, 1, 2, 3], 4, bits);
        let trns = (b"tRNS", vec![0, 77]);
        let file = file((4, 1, bits as u8, 3, 0), &[plte(), trns], &rows);
        let raster = load(&file).expect("test: decode");
        assert_eq!(raster.alpha, Some(vec![0, 77, 255, 255]), "{bits} bits");
        assert_eq!(raster.samples, Samples::U8(vec![0, 1, 2, 3]));
    }
}

#[test]
fn resolution_orientation_and_profile() {
    let one_pixel = [0, 9];
    let header = (1, 1, 8, 0, 0);
    let phys = |x: u32, y: u32, unit: u8| {
        let data = [&x.to_be_bytes()[..], &y.to_be_bytes(), &[unit]].concat();
        file(header, &[(b"pHYs", data)], &one_pixel)
    };
    let density = |file: &[u8]| probe(file).expect("test: probe").density;
    // 10000 dots per metre are 254 per inch.
    let found = density(&phys(10_000, 5_000, 1)).expect("test: density");
    assert!((found.x - 254.0).abs() < 1e-9 && (found.y - 127.0).abs() < 1e-9);
    assert_eq!(density(&phys(2, 1, 0)), None, "only a ratio");
    assert_eq!(density(&phys(0, 0, 1)), None);

    let exif = exif::tests::exif(8, 300, 2);
    let info = probe(&file(header, &[(b"eXIf", exif)], &one_pixel)).expect("test: probe");
    assert_eq!(info.orientation, Orientation::Rotate270);
    assert_eq!(info.density, Density::per_inch(300.0, 300.0));

    let mut profile = vec![0; 200];
    profile[16..20].copy_from_slice(b"GRAY");
    profile[36..40].copy_from_slice(b"acsp");
    let iccp = [&b"name\0\0"[..], &zlib(&profile)].concat();
    let file = file(header, &[(b"iCCP", iccp)], &one_pixel);
    assert!(probe(&file).expect("test: probe").has_icc);
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.icc.as_deref(), Some(&profile[..]));
}

/// What does not belong to the pixels may be damaged, too long, in the wrong place
/// or there twice.
#[test]
fn mistakes_beside_the_pixels_do_not_matter() {
    let header = (1, 1, 8, 6, 0);
    let pixel = [0, 1, 2, 3, 4];
    let whole = load(&file(header, &[], &pixel)).expect("test: decode");
    let phys = |dots: u32| [&dots.to_be_bytes()[..], &dots.to_be_bytes(), &[1]].concat();
    let extras: [&[(&[u8; 4], Vec<u8>)]; 6] = [
        &[(b"iCCP", b"name\0\0this is not compressed".to_vec())],
        &[(b"sRGB", vec![9]), (b"gAMA", vec![0; 4])],
        &[(b"eXIf", vec![0; 9 << 20])],
        &[(b"tRNS", vec![0; 6])],
        &[(b"zTXt", b"key\0\0?".to_vec()), (b"tEXt", vec![])],
        &[(b"pHYs", phys(10_000)), (b"pHYs", phys(1))],
    ];
    for extra in extras {
        let file = file(header, extra, &pixel);
        let kind = String::from_utf8_lossy(extra[0].0);
        assert_eq!(load(&file).as_ref(), Ok(&whole), "{kind}");
        let density = probe(&file).expect("test: probe").density;
        assert_eq!(density.is_some(), &*kind == "pHYs", "{kind}");
        assert!(density.is_none_or(|density| (density.x - 254.0).abs() < 1e-9));
    }

    // A part that says itself that it is necessary cannot be left out.
    let unknown = file(header, &[(b"ABCD", vec![1])], &pixel);
    assert!(is_damaged(load(&unknown)));
}

#[test]
fn a_damaged_chunk_has_no_effect() {
    let phys = [&10_000u32.to_be_bytes()[..], &10_000u32.to_be_bytes(), &[1]].concat();
    let mut file = file((1, 1, 8, 0, 0), &[(b"pHYs", phys)], &[0, 9]);
    assert!(probe(&file).expect("test: probe").density.is_some());
    // After the signature, the header (25 bytes), length and kind
    file[8 + 25 + 8] ^= 1;
    assert_eq!(probe(&file).expect("test: probe").density, None);
    assert_eq!(
        load(&file).expect("test: decode").samples,
        Samples::U8(vec![9])
    );
    // The header itself: the width would be 257.
    file[8 + 8 + 2] ^= 1;
    let error = probe(&file).expect_err("test: header");
    assert_eq!(
        error.to_string(),
        "the PNG image is damaged: the checksum of the header is wrong"
    );
}

#[test]
fn the_orientation_can_follow_the_pixels() {
    let mut file = file((1, 1, 8, 0, 0), &[], &[0, 9]);
    file.truncate(file.len() - 12);
    let exif = exif::tests::exif(6, 300, 2);
    for (kind, data) in [(b"eXIf", &exif[..]), (b"IEND", &[])] {
        let kind = oxiarc_png::chunk::ChunkType(*kind);
        write_chunk(&mut file, kind, data).expect("test: chunk");
    }
    let info = probe(&file).expect("test: probe");
    assert_eq!(info.orientation, Orientation::Rotate90);
    assert_eq!(info.density, Density::per_inch(300.0, 300.0));
    assert_eq!(
        load(&file).expect("test: decode").samples,
        Samples::U8(vec![9])
    );
}

#[test]
fn files_that_are_not_valid() {
    let rows = [0, 9];
    for header in [
        (0, 1, 8, 0, 0),
        (1, 0, 8, 0, 0),
        (1 << 31, 1, 8, 0, 0),
        (1, 1, 3, 0, 0),
        (1, 1, 4, 2, 0),
        (1, 1, 16, 3, 0),
        (1, 1, 8, 1, 0),
    ] {
        assert!(is_damaged(load(&file(header, &[], &rows))), "{header:?}");
    }
    let no_table = file((1, 1, 8, 3, 0), &[], &rows);
    assert!(is_damaged(load(&no_table)));
    // One changed bit in the pixels
    let mut changed = file((1, 1, 8, 0, 0), &[], &rows);
    let at = changed.len() - 21;
    changed[at] ^= 1;
    assert!(is_damaged(load(&changed)));
}

#[test]
fn a_number_without_a_colour_is_black() {
    let file = file((3, 1, 8, 3, 0), &[plte()], &[0, 0, 3, 200]);
    let raster = load(&file).expect("test: decode");
    let RasterColor::Indexed(table) = raster.color else {
        panic!("test: a colour table is expected");
    };
    assert_eq!(
        (table.len(), table[3], table[200]),
        (201, PALETTE[3], [0; 3])
    );
}
