use super::*;
use crate::image::{ColorModel, Density};

const BLACK_RED_GREEN_BLUE: [u8; 16] = [0, 0, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0, 255, 0, 0, 0];
const PALETTE: [[u8; 3]; 4] = [[0; 3], [255, 0, 0], [0, 255, 0], [0, 0, 255]];

/// A file with the header of 40 bytes. `rest` is what follows it before the pixels.
fn file(
    (width, height): (i32, i32),
    (bits, compression, colors): (u16, u32, u32),
    rest: &[u8],
    pixels: &[u8],
) -> Vec<u8> {
    let mut dib = 40u32.to_le_bytes().to_vec();
    dib.extend(width.to_le_bytes());
    dib.extend(height.to_le_bytes());
    dib.extend(1u16.to_le_bytes());
    dib.extend(bits.to_le_bytes());
    dib.extend(compression.to_le_bytes());
    dib.extend(0u32.to_le_bytes());
    // 5000 and 10000 dots for a metre
    dib.extend(5_000u32.to_le_bytes());
    dib.extend(10_000u32.to_le_bytes());
    dib.extend(colors.to_le_bytes());
    dib.extend([0; 4]);
    dib.extend(rest);
    with_file_header(&dib, pixels)
}

fn with_file_header(dib: &[u8], pixels: &[u8]) -> Vec<u8> {
    let start = 14 + dib.len() as u32;
    let mut file = b"BM".to_vec();
    file.extend((start + pixels.len() as u32).to_le_bytes());
    file.extend([0; 4]);
    file.extend(start.to_le_bytes());
    file.extend(dib);
    file.extend(pixels);
    file
}

fn indexed(bits: u16, compression: u32, size: (i32, i32), pixels: &[u8]) -> Vec<u8> {
    file(size, (bits, compression, 4), &BLACK_RED_GREEN_BLUE, pixels)
}

/// Blue, green and red of three pixels, and three bytes to fill up the row
const ROW_24: [u8; 12] = [3, 2, 1, 6, 5, 4, 9, 8, 7, 0, 0, 0];

pub(super) fn samples() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("BMP", file((3, 1), (24, 0, 0), &[], &ROW_24)),
        ("indexed BMP", indexed(4, 0, (3, 1), &[0x12, 0x30, 0, 0])),
        (
            "RLE BMP",
            indexed(8, 1, (4, 2), &[4, 1, 0, 0, 0, 3, 1, 2, 3, 0, 0, 1]),
        ),
        (
            "BMP with masks",
            file(
                (1, 1),
                (32, 6, 0),
                &masks([0xff, 0xff00, 0xff_0000, 0xff00_0000]),
                &[1, 2, 3, 128],
            ),
        ),
    ]
}

fn masks<const N: usize>(masks: [u32; N]) -> Vec<u8> {
    masks.into_iter().flat_map(u32::to_le_bytes).collect()
}

#[test]
fn colours_in_a_table() {
    // Rows are filled up to 4 bytes, and the lowest one is the first.
    let cases: [(u16, &[u8]); 4] = [
        (1, &[0b10100000, 0, 0, 0, 0b01000000, 0, 0, 0]),
        (2, &[0b01000100, 0, 0, 0, 0b00010000, 0, 0, 0]),
        (4, &[0x10, 0x10, 0, 0, 0x01, 0x00, 0, 0]),
        (8, &[1, 0, 1, 0, 0, 1, 0, 0]),
    ];
    for (bits, pixels) in cases {
        let file = indexed(bits, 0, (3, 2), pixels);
        let info = probe(&file).expect("test: probe");
        assert_eq!((info.color, info.bits), (ColorModel::Indexed, bits as u8));
        let raster = load(&file).expect("test: decode");
        let expected = if bits == 1 {
            Samples::Bits1(vec![0b01000000, 0b10100000])
        } else {
            Samples::U8(vec![0, 1, 0, 1, 0, 1])
        };
        assert_eq!(raster.samples, expected, "{bits} bits");
        let used = 4.min(1 << bits);
        assert_eq!(raster.color, RasterColor::Indexed(PALETTE[..used].to_vec()));
    }
}

#[test]
fn true_colour() {
    let expected = Samples::U8(vec![1, 2, 3, 4, 5, 6, 7, 8, 9]);
    let decoded = |file: &[u8]| {
        let raster = load(file).expect("test: decode");
        assert_eq!(raster.color, RasterColor::Rgb);
        (raster.samples, raster.alpha)
    };
    let rgb = file((3, 1), (24, 0, 0), &[], &ROW_24);
    assert_eq!(decoded(&rgb), (expected.clone(), None));
    let info = probe(&rgb).expect("test: probe");
    let density = info.density.expect("test: density");
    assert_eq!(Some(density), Density::per_metre(5_000.0, 10_000.0));
    assert!((density.x - 127.0).abs() < 1e-9);

    // The fourth byte has no meaning without a mask.
    let pixels = [3, 2, 1, 50, 6, 5, 4, 60, 9, 8, 7, 70];
    let rgbx = file((3, 1), (32, 0, 0), &[], &pixels);
    assert_eq!(decoded(&rgbx), (expected, None));

    // Two rows; with a negative height the upper one is the first.
    let two = [1, 1, 1, 0, 2, 2, 2, 0];
    let upwards = file((1, 2), (24, 0, 0), &[], &two);
    assert_eq!(decoded(&upwards).0, Samples::U8(vec![2, 2, 2, 1, 1, 1]));
    let downwards = file((1, -2), (24, 0, 0), &[], &two);
    assert_eq!(decoded(&downwards).0, Samples::U8(vec![1, 1, 1, 2, 2, 2]));
}

#[test]
fn sixteen_bits_and_masks() {
    let word = |value: u16| [&value.to_le_bytes()[..], &[0, 0]].concat();
    let color = |file: &[u8]| {
        let raster = load(file).expect("test: decode");
        (raster.samples, raster.alpha)
    };
    let opaque = |rgb: [u8; 3]| (Samples::U8(rgb.to_vec()), None);
    // 5 bits each: 31, 16 and 1 of 31, so 255, 131.6 and 8.2 of 255
    let value = 31 << 10 | 16 << 5 | 1;
    let file_16 = file((1, 1), (16, 0, 0), &[], &word(value));
    assert_eq!(color(&file_16), opaque([255, 132, 8]));
    // 5, 6 and 5 bits: 31, 32 of 63 and 1
    let value = 31 << 11 | 32 << 5 | 1;
    let rest = masks([0xf800, 0x07e0, 0x001f]);
    let file_565 = file((1, 1), (16, 3, 0), &rest, &word(value));
    assert_eq!(color(&file_565), opaque([255, 130, 8]));

    // Red in the lowest byte, and transparency
    let rest = masks([0xff, 0xff00, 0xff_0000, 0xff00_0000]);
    let rgba = |alpha: [u8; 2]| {
        let pixels = [1, 2, 3, alpha[0], 4, 5, 6, alpha[1]];
        color(&file((2, 1), (32, 6, 0), &rest, &pixels))
    };
    let colors = Samples::U8(vec![1, 2, 3, 4, 5, 6]);
    assert_eq!(rgba([0, 128]), (colors.clone(), Some(vec![0, 128])));
    assert_eq!(rgba([0, 0]), (colors, None), "nobody wants to see nothing");

    let gaps = masks([0b101, 0xff00, 0xff_0000]);
    assert!(is_damaged(load(&file((1, 1), (32, 3, 0), &gaps, &[0; 4]))));
}

#[test]
fn run_lengths() {
    // 4 x 1; a jump by 1 and 1 and end of the row; literal 1 2 3 with a byte to
    // fill up; end
    let pixels = [4, 1, 0, 0, 0, 2, 1, 1, 2, 2, 0, 0, 0, 3, 1, 2, 3, 0, 0, 1];
    let raster = load(&indexed(8, 1, (4, 4), &pixels)).expect("test: decode");
    let expected = vec![
        1, 2, 3, 0, // the last row that is stored
        0, 2, 2, 0, //
        0, 0, 0, 0, // left out by the jump
        1, 1, 1, 1,
    ];
    assert_eq!(raster.samples, Samples::U8(expected));

    // With 4 bits, a run repeats two colours.
    let pixels = [5, 0x12, 0, 0, 0, 5, 0x12, 0x31, 0x20, 0, 0, 1];
    let raster = load(&indexed(4, 2, (5, 2), &pixels)).expect("test: decode");
    let expected = vec![1, 2, 3, 1, 2, 1, 2, 1, 2, 1];
    assert_eq!(raster.samples, Samples::U8(expected));

    // Runs beyond the row and rows beyond the picture have no effect.
    let pixels = [255, 1, 0, 0, 255, 2, 0, 0, 255, 3, 0, 1];
    let raster = load(&indexed(8, 1, (2, 2), &pixels)).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(vec![2, 2, 1, 1]));

    let unfinished = [4, 1, 0, 0, 2, 1];
    assert!(is_damaged(load(&indexed(8, 1, (4, 2), &unfinished))));
}

#[test]
fn headers_of_other_lengths() {
    // OS/2: 16 bits for the size, 3 bytes for a colour
    let mut dib = 12u32.to_le_bytes().to_vec();
    dib.extend([2, 0, 1, 0, 1, 0, 1, 0]);
    dib.extend([30, 20, 10, 60, 50, 40]);
    let raster = load(&with_file_header(&dib, &[0b0100_0000, 0, 0, 0])).expect("test: decode");
    assert_eq!(raster.samples, Samples::Bits1(vec![0b0100_0000]));
    let table = vec![[10, 20, 30], [40, 50, 60]];
    assert_eq!(raster.color, RasterColor::Indexed(table));

    // Version 5: masks inside of the header, and a profile after the pixels
    let mut profile = vec![1; 140];
    profile[16..20].copy_from_slice(b"RGB ");
    profile[36..40].copy_from_slice(b"acsp");
    let short = file((1, 1), (32, 3, 0), &[], &[]);
    let mut dib = short[14..54].to_vec();
    dib[0] = 124;
    dib.extend(masks([0xff, 0xff00, 0xff_0000, 0xff00_0000]));
    dib.extend(b"DEBM");
    dib.resize(112, 0);
    dib.extend(128u32.to_le_bytes());
    dib.extend(140u32.to_le_bytes());
    dib.resize(124, 0);
    let pixels = [&[1, 2, 3, 4][..], &profile].concat();
    let file = with_file_header(&dib, &pixels);
    let info = probe(&file).expect("test: probe");
    assert!(info.alpha && info.has_icc);
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(vec![1, 2, 3]));
    assert_eq!(raster.alpha, Some(vec![4]));
    assert_eq!(raster.icc.as_deref(), Some(&profile[..]));
}

#[test]
fn what_cannot_be_read() {
    let png_inside = file((1, 1), (0, 5, 0), &[], &[]);
    let error = probe(&png_inside).expect_err("test: compression 5");
    assert_eq!(
        error.to_string(),
        "this kind of BMP image is not supported: compression 5 with 0 bits"
    );
    for size in [(0, 1), (-1, 1), (1, 0)] {
        assert!(is_damaged(load(&file(size, (24, 0, 0), &[], &[0; 8]))));
    }
    // The smallest number has no positive counterpart.
    let huge = file((1, i32::MIN), (24, 0, 0), &[], &[0; 8]);
    assert_eq!(probe(&huge).expect("test: probe").height, 1 << 31);
    assert!(is_damaged(load(&huge)));
}
