use super::*;
use crate::image::{ColorModel, Density, Orientation};
use oxiarc_tiff::{
    ColorType, Compression, Encoder, Endian, ExtraSamples, ImageSpec, Layout,
    PhotometricInterpretation, PlanarConfiguration, Predictor, Rational, ResolutionUnit, Value,
};
use std::io::Cursor;

/// Pages written by `oxiarc-tiff`. Tests of what the pixels mean use [`by_hand`] or
/// files of Pillow.
fn encode(endian: Endian, pages: &[(ImageSpec, &[u8])]) -> Vec<u8> {
    let mut encoder = Encoder::new(Cursor::new(Vec::new()))
        .expect("test: encoder")
        .with_endian(endian);
    for (spec, data) in pages {
        encoder.write_image(spec, data).expect("test: encode");
    }
    encoder.finish().expect("test: finish").into_inner()
}

/// A little-endian file with one strip that is not compressed. The entries are a
/// tag and its values with 16 bits; those of the strip are added.
fn by_hand((width, height): (u16, u16), entries: &[(u16, &[u16])], pixels: &[u8]) -> Vec<u8> {
    let strip = [(273, vec![8]), (279, vec![pixels.len() as u16])];
    let size = [(256, vec![width]), (257, vec![height])];
    let mut entries: Vec<(u16, Vec<u16>)> = entries
        .iter()
        .map(|(tag, values)| (*tag, values.to_vec()))
        .chain(strip)
        .chain(size)
        .collect();
    entries.sort();

    let mut data = pixels.to_vec();
    if data.len() % 2 == 1 {
        data.push(0);
    }
    let directory = 8 + data.len();
    let mut after = directory + 2 + entries.len() * 12 + 4;
    let mut table = (entries.len() as u16).to_le_bytes().to_vec();
    let mut long = Vec::new();
    for (tag, values) in &entries {
        table.extend(tag.to_le_bytes());
        table.extend([3, 0]);
        table.extend((values.len() as u32).to_le_bytes());
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        if bytes.len() <= 4 {
            table.extend([&bytes[..], &[0; 4]].concat().iter().take(4));
        } else {
            table.extend((after as u32).to_le_bytes());
            after += bytes.len();
            long.extend(bytes);
        }
    }
    let mut file = b"II*\0".to_vec();
    file.extend((directory as u32).to_le_bytes());
    file.extend(data);
    file.extend(table);
    file.extend([0; 4]);
    file.extend(long);
    file
}

const BITS: u16 = 258;
const PHOTOMETRIC: u16 = 262;
const SAMPLES: u16 = 277;
const EXTRA: u16 = 338;

/// Written by Pillow 12.1.1 (libtiff): 12 x 4 pixels with CCITT group 4. The pixels
/// at (0,0) (3,0) (4,0) (11,1) (5,2) (6,2) (0,3) are white.
const PILLOW_GROUP_4: &str = "
49492a001400000026a8bf11539b26a860020020090000010300010000000c000000010103000100000004000000020103000100
00000100000003010300010000000400000006010300010000000100000011010400010000000800000016010300010000000400
000017010400010000000c0000001c010300010000000100000000000000";

/// Written by Pillow 12.1.1 (libtiff): 4 x 3 pixels with LZW and a predictor. The
/// pixel with the number n is (20 n, 255 - 20 n, 7 n).
const PILLOW_LZW: &str = "
49492a002200000080001fe000a3b00f0583c18a0af0e4221d065017c710f8481e020b0000010300010000000400000001010300
01000000030000000201030003000000ac0000000301030001000000050000000601030001000000020000001101040001000000
0800000015010300010000000300000016010300010000000300000017010400010000001a0000001c0103000100000001000000
3d010300010000000200000000000000080008000800";

pub(super) fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let ramp: Vec<u8> = (0..=255).collect();
    let tiles = ImageSpec::new(8, 8, ColorType::Rgba(8))
        .with_compression(Compression::Deflate { level: 6 })
        .with_layout(Layout::Tiles {
            width: 16,
            length: 16,
        });
    let jpeg = ImageSpec::new(8, 8, ColorType::Gray(8)).with_compression(Compression::Jpeg {
        quality: 100,
        shared_tables: true,
    });
    vec![
        ("TIFF by hand", by_hand((3, 1), &[(BITS, &[8])], &[1, 2, 3])),
        ("TIFF with tiles", encode(Endian::Big, &[(tiles, &ramp)])),
        ("JPEG in TIFF", encode(Endian::Little, &[(jpeg, &[99; 64])])),
        ("TIFF by Pillow", from_hex(PILLOW_GROUP_4)),
        ("TIFF with LZW by Pillow", from_hex(PILLOW_LZW)),
    ]
}

/// A picture whose only strip has three bytes
pub(super) fn claiming(side: u16) -> Vec<u8> {
    by_hand((side, side), &[(BITS, &[8])], &[1, 2, 3])
}

/// The decoder of the crate makes the pixels black that are not there.
#[test]
fn missing_pixels_are_an_error() {
    let reason = |file: &[u8]| match load(file) {
        Err(ImageError::Damaged { reason, .. }) => reason,
        other => panic!("test: {other:?}"),
    };
    let short = by_hand((3, 2), &[(BITS, &[8])], &[1, 2, 3, 4, 5]);
    assert_eq!(reason(&short), "there is not enough data for its size");

    // The strip is a zlib stream or a JPEG image with fewer rows than the picture.
    let spec = |compression| {
        ImageSpec::new(4, 16, ColorType::Gray(8))
            .with_compression(compression)
            .with_layout(Layout::Strips { rows_per_strip: 8 })
    };
    let height = |file: &mut [u8], value: u8| {
        // The entry for the height: tag 257, type 4, one value
        let entry = [1, 1, 4, 0, 1, 0, 0, 0];
        let at = file.windows(8).position(|bytes| bytes == entry);
        file[at.expect("test: height") + 8] = value;
    };
    let deflate = Compression::Deflate { level: 6 };
    let mut file = encode(Endian::Little, &[(spec(deflate), &[7; 64])]);
    height(&mut file, 24);
    assert_eq!(reason(&file), "some of its parts are missing");
    // Rows 8 to 15 become 8 to 14, and that is fine.
    height(&mut file, 15);
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(vec![7; 60]));

    let whole = Compression::Deflate { level: 6 };
    let spec = ImageSpec::new(4, 16, ColorType::Gray(8)).with_compression(whole);
    let spec = spec.with_layout(Layout::Strips { rows_per_strip: 99 });
    let mut file = encode(Endian::Little, &[(spec, &[7; 64])]);
    height(&mut file, 17);
    assert_eq!(reason(&file), "there is not enough data for its size");
}

#[test]
fn jpeg_data_without_its_end() {
    let (_, mut file) = samples().swap_remove(2);
    assert!(load(&file).is_ok());
    // The tables, which are a JPEG file of their own, have an end too.
    let position = |marker| file.windows(2).position(|bytes| bytes == [0xff, marker]);
    let scan = position(0xda).expect("test: scan");
    let end = file[scan..].windows(2).position(|b| b == [0xff, 0xd9]);
    file[scan + end.expect("test: end of the JPEG data") + 1] = 0;
    let error = load(&file).expect_err("test: no end");
    assert_eq!(
        error.to_string(),
        "the TIFF image is damaged: the end of its JPEG data is missing"
    );
}

/// The size is known although decoding needs more than the 256 MiB that the
/// crate allows by default.
#[test]
fn a_large_picture_can_be_measured() {
    let entries = [(BITS, &[16; 4][..]), (PHOTOMETRIC, &[5]), (SAMPLES, &[4])];
    let info = probe(&by_hand((9000, 9000), &entries, &[0; 8])).expect("test: probe");
    assert_eq!((info.width, info.height, info.bits), (9000, 9000, 16));
}

#[test]
fn pages_are_counted_up_to_the_first_mistake() {
    // More directories than the crate reads, each on top of the one before: no
    // entries, and the position of the next one
    let mut file = by_hand((1, 1), &[(BITS, &[8])], &[9]);
    let first = u32::from_le_bytes([file[4], file[5], file[6], file[7]]) as usize;
    let link = first + 2 + 12 * usize::from(file[first]);
    let start = file.len();
    file[link..link + 4].copy_from_slice(&(start as u32).to_le_bytes());
    for page in 1..=2000 {
        let next = if page == 2000 { 0 } else { start + 6 * page };
        file.extend([0, 0]);
        file.extend((next as u32).to_le_bytes());
    }
    let pages = |file: &[u8]| probe(file).expect("test: probe").pages;
    assert_eq!(pages(&file), 2001);
    // The last one is cut off, and one that leads back
    assert_eq!(pages(&file[..file.len() - 1]), 2000);
    let last = file.len() - 4;
    file[last..].copy_from_slice(&(start as u32).to_le_bytes());
    assert_eq!(pages(&file), 2001);
}

#[test]
fn grey_with_both_meanings_of_0() {
    let decoded = |bits: u16, photometric: u16, pixels: &[u8]| {
        let entries = [(BITS, &[bits][..]), (PHOTOMETRIC, &[photometric])];
        let file = by_hand((3, 1), &entries, pixels);
        let info = probe(&file).expect("test: probe");
        assert_eq!((info.color, info.bits), (ColorModel::Gray, bits as u8));
        load(&file).expect("test: decode").samples
    };
    assert_eq!(decoded(8, 1, &[0, 7, 255]), Samples::U8(vec![0, 7, 255]));
    assert_eq!(decoded(8, 0, &[0, 7, 255]), Samples::U8(vec![255, 248, 0]));
    // 0, 5 and 15 of 15
    assert_eq!(decoded(4, 1, &[0x05, 0xf0]), Samples::U8(vec![0, 85, 255]));
    assert_eq!(decoded(4, 0, &[0x05, 0xf0]), Samples::U8(vec![255, 170, 0]));
    let words = [0, 0, 0x34, 0x12, 0xff, 0xff];
    let expected = vec![0, 0x1234, 0xffff];
    assert_eq!(decoded(16, 1, &words), Samples::U16(expected));
    // White, black, white; bits after the end of the row do not matter.
    for (photometric, stored) in [(1, 0b1010_0000), (0, 0b0101_1111)] {
        let Samples::Bits1(row) = decoded(1, photometric, &[stored]) else {
            panic!("test: one bit is expected");
        };
        assert_eq!((row.len(), row[0] >> 5), (1, 0b101));
    }
}

#[test]
fn colours() {
    let eight = |count: usize| vec![8; count];
    // Red, green, blue, and a fourth sample of three kinds
    let rgba = |extra: u16, pixels: &[u8]| {
        let entries = [
            (BITS, &eight(4)[..]),
            (PHOTOMETRIC, &[2]),
            (SAMPLES, &[4]),
            (EXTRA, &[extra]),
        ];
        let raster = load(&by_hand((1, 1), &entries, pixels)).expect("test: decode");
        assert_eq!(raster.color, RasterColor::Rgb);
        (raster.samples, raster.alpha)
    };
    let straight = (Samples::U8(vec![40, 20, 10]), Some(vec![51]));
    assert_eq!(rgba(2, &[40, 20, 10, 51]), straight);
    // Multiplied by 51 / 255
    assert_eq!(rgba(1, &[8, 4, 2, 51]), straight);
    // Something else, not transparency
    assert_eq!(rgba(0, &[40, 20, 10, 51]).1, None);

    let entries = [(BITS, &eight(4)[..]), (PHOTOMETRIC, &[5]), (SAMPLES, &[4])];
    let file = by_hand((1, 1), &entries, &[200, 100, 50, 25]);
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.color, RasterColor::Cmyk);
    assert_eq!(raster.samples, Samples::U8(vec![200, 100, 50, 25]));
    // Other inks than CMYK
    let mut entries = entries.to_vec();
    entries.push((332, &[2]));
    let error = load(&by_hand((1, 1), &entries, &[0; 4])).expect_err("test: inks");
    assert!(matches!(error, ImageError::UnsupportedFeature { .. }));

    // YCbCr without subsampling: 100 + 70.1; 100 - 35.7; 100, as in JFIF
    let entries = [
        (BITS, &eight(3)[..]),
        (PHOTOMETRIC, &[6]),
        (SAMPLES, &[3]),
        (530, &[1, 1]),
    ];
    let raster = load(&by_hand((1, 1), &entries, &[100, 128, 178])).expect("test: decode");
    let Samples::U8(rgb) = raster.samples else {
        panic!("test: 8 bits are expected");
    };
    for (value, expected) in rgb.into_iter().zip([170.1f64, 64.3, 100.0]) {
        assert!((f64::from(value) - expected).abs() <= 1.0);
    }
}

#[test]
fn colour_tables() {
    let decoded = |table: &[u16]| {
        let entries = [(BITS, &[2][..]), (PHOTOMETRIC, &[3]), (320, table)];
        load(&by_hand((4, 1), &entries, &[0b0001_1011]))
    };
    let color = |table: &[u16]| decoded(table).expect("test: decode").color;
    let expected = RasterColor::Indexed(vec![[1, 5, 9], [2, 6, 10], [3, 7, 11], [4, 8, 12]]);
    let small: Vec<u16> = (1..=12).collect();
    assert_eq!(color(&small), expected, "values with 8 bits");
    let large: Vec<u16> = small.iter().map(|value| value * 257).collect();
    assert_eq!(color(&large), expected);
    let raster = decoded(&large).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(vec![0, 1, 2, 3]));
    assert!(is_damaged(decoded(&large[..11])));
}

#[test]
fn every_way_to_store_the_pixels() {
    let (width, height) = (20u32, 18u32);
    let pixels: Vec<u8> = (0..width * height * 3)
        .map(|i| (i * 7 % 251) as u8)
        .collect();
    let spec = || ImageSpec::new(width, height, ColorType::Rgb(8));
    let strips = Layout::Strips { rows_per_strip: 5 };
    let tiles = Layout::Tiles {
        width: 16,
        length: 16,
    };
    for compression in [
        Compression::None,
        Compression::PackBits,
        Compression::Lzw,
        Compression::Deflate { level: 6 },
    ] {
        for layout in [strips, tiles] {
            for planar in [PlanarConfiguration::Chunky, PlanarConfiguration::Planar] {
                for endian in [Endian::Little, Endian::Big] {
                    let spec = spec()
                        .with_compression(compression)
                        .with_layout(layout)
                        .with_planar(planar);
                    let what = format!("{compression:?} {layout:?} {planar:?} {endian:?}");
                    let raster = load(&encode(endian, &[(spec, &pixels)])).expect(&what);
                    assert_eq!(raster.samples, Samples::U8(pixels.clone()), "{what}");
                }
            }
        }
    }
    let spec = spec()
        .with_compression(Compression::Lzw)
        .with_predictor(Predictor::Horizontal);
    let raster = load(&encode(Endian::Little, &[(spec, &pixels)])).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(pixels));
}

#[test]
fn files_of_libtiff() {
    let raster = load(&from_hex(PILLOW_GROUP_4)).expect("test: decode");
    let expected = [
        0b1001_1000,
        0b0000, //
        0b0000_0000,
        0b0001, //
        0b0000_0110,
        0b0000, //
        0b1000_0000,
        0b0000,
    ];
    let Samples::Bits1(rows) = raster.samples else {
        panic!("test: one bit is expected");
    };
    let without_padding: Vec<u8> = rows.chunks(2).flat_map(|r| [r[0], r[1] >> 4]).collect();
    assert_eq!(without_padding, expected);

    let raster = load(&from_hex(PILLOW_LZW)).expect("test: decode");
    let expected = (0..12)
        .flat_map(|n| [20 * n, 255 - 20 * n, 7 * n])
        .collect();
    assert_eq!(raster.samples, Samples::U8(expected));
}

#[test]
fn resolution_orientation_profile_and_pages() {
    let mut profile = vec![3; 5000];
    profile[16..20].copy_from_slice(b"GRAY");
    profile[36..40].copy_from_slice(b"acsp");
    let spec = |unit| {
        let dots = |num| Rational { num, den: 2 };
        ImageSpec::new(1, 1, ColorType::Gray(8))
            .with_resolution(dots(600), dots(200), unit)
            .with_extra_tag(274, Value::Short(vec![5]))
            .with_extra_tag(34675, Value::Undefined(profile.clone()))
    };
    let pages = [
        (spec(ResolutionUnit::Inch), &[9][..]),
        (spec(ResolutionUnit::Inch), &[8]),
        (spec(ResolutionUnit::Inch), &[7]),
    ];
    let file = encode(Endian::Big, &pages);
    let info = probe(&file).expect("test: probe");
    assert_eq!(info.density, Density::per_inch(300.0, 100.0));
    assert_eq!(info.orientation, Orientation::Transpose);
    assert_eq!(info.pages, 3);
    assert!(info.has_icc);
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(vec![9]), "the first page");
    assert_eq!(raster.icc.as_deref(), Some(&profile[..]));

    let density = |unit| {
        let file = encode(Endian::Little, &[(spec(unit), &[9])]);
        probe(&file).expect("test: probe").density
    };
    let metric = density(ResolutionUnit::Centimeter).expect("test: density");
    assert!((metric.x - 762.0).abs() < 1e-9 && (metric.y - 254.0).abs() < 1e-9);
    assert_eq!(density(ResolutionUnit::None), None);
}

#[test]
fn samples_that_no_output_can_show() {
    let floats = by_hand((1, 1), &[(BITS, &[32]), (339, &[3])], &[0; 4]);
    let error = probe(&floats).expect_err("test: floating point");
    assert!(matches!(error, ImageError::UnsupportedFeature { .. }));
}

#[test]
fn transparency_with_16_bits() {
    let spec = ImageSpec::new(1, 1, ColorType::GrayA(16))
        .with_photometric(PhotometricInterpretation::BlackIsZero)
        .with_extra_samples(vec![ExtraSamples::AssociatedAlpha]);
    let pixel = [0x1000u16, 0x4000].map(u16::to_ne_bytes).concat();
    let raster = load(&encode(Endian::Big, &[(spec, &pixel)])).expect("test: decode");
    // 0x1000 * 0xffff / 0x4000 = 16383.75, and 0x4000 / 257 = 63.75
    assert_eq!(raster.samples, Samples::U16(vec![16384]));
    assert_eq!(raster.alpha, Some(vec![64]));
}

/// The tile is as large as the picture may be, and there is one for every column.
#[test]
fn tiles_that_are_much_larger_than_the_picture() {
    let entries = [
        (BITS, &[8][..]),
        (322, &[16]),
        (323, &[65520]),
        (324, &[8; 1000]),
        (325, &[1; 1000]),
    ];
    let error = load(&by_hand((16000, 1), &entries, &[0])).expect_err("test: tiles");
    assert_eq!(
        error.to_string(),
        "the TIFF image is damaged: its tiles are much larger than the picture"
    );
}
