use super::*;
use oxiarc_lzw::gif_compress;

const COLORS: [[u8; 3]; 4] = [[1, 2, 3], [4, 5, 6], [7, 8, 9], [10, 11, 12]];

fn blocks(bits: u8, codes: &[u8]) -> Vec<u8> {
    let mut data = vec![bits];
    for block in codes.chunks(255) {
        data.push(block.len() as u8);
        data.extend(block);
    }
    data.push(0);
    data
}

/// The descriptor of a picture and its pixels
fn picture((left, top, width, height): (u16, u16, u16, u16), flags: u8, pixels: &[u8]) -> Vec<u8> {
    let mut data = vec![0x2c];
    for value in [left, top, width, height] {
        data.extend(value.to_le_bytes());
    }
    data.push(flags);
    data.extend(blocks(2, &gif_compress(pixels, 2).expect("test: compress")));
    data
}

/// A file with a colour table for all pictures
fn file((width, height): (u16, u16), contents: &[&[u8]]) -> Vec<u8> {
    let mut file = b"GIF89a".to_vec();
    file.extend(width.to_le_bytes());
    file.extend(height.to_le_bytes());
    file.extend([0x81, 0, 0]);
    file.extend(COLORS.concat());
    file.extend(contents.concat());
    file.push(0x3b);
    file
}

/// Says that the colour 2 is transparent
const TRANSPARENT_2: &[u8] = &[0x21, 0xf9, 4, 1, 0, 0, 2, 0];

/// Written by Pillow 12.1.1: 5 x 9 pixels, interlaced. The pixel at (x, y) has the
/// colour (x + 3 y) mod 8, and the colour n is (30 n, 20 n, 10 n).
const PILLOW: &str = "
474946383761050009008200000000001e140a3c28145a3c1e785028966432b4783cd28c462c0000000005000900000821000104
10308040c102060e24142860e04102080f0090e8902044031105322c1810003b";

pub(super) fn samples() -> Vec<(&'static str, Vec<u8>)> {
    let part = picture((1, 1, 2, 1), 0, &[1, 2]);
    vec![
        (
            "GIF",
            file((2, 2), &[&picture((0, 0, 2, 2), 0, &[0, 1, 2, 3])]),
        ),
        (
            "GIF with transparency",
            file((4, 3), &[TRANSPARENT_2, &part]),
        ),
        ("GIF by Pillow", from_hex(PILLOW)),
    ]
}

#[test]
fn the_first_picture_is_used() {
    let first = picture((0, 0, 2, 2), 0, &[0, 1, 2, 3]);
    let second = picture((0, 0, 2, 2), 0, &[3; 4]);
    let comment = b"\x21\xfe\x03abc\x02de\0";
    let file = file((2, 2), &[comment, &first, TRANSPARENT_2, &second]);
    let info = probe(&file).expect("test: probe");
    assert_eq!((info.bits, info.alpha, info.pages), (2, false, 1));
    let raster = load(&file).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(vec![0, 1, 2, 3]));
    assert_eq!(raster.color, RasterColor::Indexed(COLORS.to_vec()));
    assert_eq!(raster.alpha, None);
}

#[test]
fn what_is_not_covered_is_transparent() {
    let part = picture((1, 1, 2, 1), 0, &[1, 2]);
    let raster = load(&file((4, 3), &[TRANSPARENT_2, &part])).expect("test: decode");
    let samples = vec![0, 0, 0, 0, 0, 1, 2, 0, 0, 0, 0, 0];
    let alpha = vec![0, 0, 0, 0, 0, 255, 0, 0, 0, 0, 0, 0];
    assert_eq!(raster.samples, Samples::U8(samples));
    assert_eq!(raster.alpha, Some(alpha));

    // The canvas grows with the picture where the file declares less.
    let raster = load(&file((0, 0), &[&part])).expect("test: decode");
    assert_eq!((raster.width, raster.height), (3, 2));
    assert_eq!(raster.alpha, Some(vec![0, 0, 0, 0, 255, 255]));
}

#[test]
fn a_picture_can_have_its_own_colours() {
    let mut own = picture((0, 0, 1, 1), 0x80, &[1]);
    own.splice(10..10, [9, 9, 9, 8, 7, 6]);
    let raster = load(&file((1, 1), &[&own])).expect("test: decode");
    assert_eq!(raster.color, RasterColor::Indexed(vec![[9; 3], [8, 7, 6]]));
}

#[test]
fn interlacing() {
    // Rows 0 and 8, then 4, then 2 and 6, then all odd ones
    let order = [0, 8, 4, 2, 6, 1, 3, 5, 7];
    let stored: Vec<u8> = order.iter().map(|row| row % 4).collect();
    let file = file((1, 9), &[&picture((0, 0, 1, 9), 0x40, &stored)]);
    let raster = load(&file).expect("test: decode");
    let expected = vec![0, 1, 2, 3, 0, 1, 2, 3, 0];
    assert_eq!(raster.samples, Samples::U8(expected));

    let raster = load(&from_hex(PILLOW)).expect("test: decode");
    let expected = (0..9).flat_map(|y| (0..5).map(move |x| (x + 3 * y) % 8));
    assert_eq!(raster.samples, Samples::U8(expected.collect()));
    let table = (0..8).map(|n| [30 * n, 20 * n, 10 * n]).collect();
    assert_eq!(raster.color, RasterColor::Indexed(table));
}

/// Long codes, a full table that is cleared, and one that is not
#[test]
fn many_pixels() {
    let mut state = 1u32;
    let mut random = || {
        state = state.wrapping_mul(1_103_515_245).wrapping_add(12345);
        (state >> 16) as u8
    };
    for bits in [2, 8] {
        let mask = u8::MAX >> (8 - bits);
        let pixels: Vec<u8> = (0..120 * 100).map(|_| random() & mask).collect();
        let codes = gif_compress(&pixels, bits).expect("test: compress");
        let mut picture = vec![0x2c, 0, 0, 0, 0, 120, 0, 100, 0, 0];
        picture.extend(blocks(bits, &codes));
        let raster = load(&file((120, 100), &[&picture])).expect("test: decode");
        assert_eq!(raster.samples, Samples::U8(pixels), "{bits} bits");
    }
}

/// Codes of 12 bits that each stand for the string of the one before and one
/// pixel more, without a code that clears the table: 4096 codes make 8 million
/// pixels.
#[test]
fn a_small_file_cannot_make_more_pixels_than_the_picture_has() {
    let (mut bits, mut used, mut codes) = (0u64, 0, Vec::new());
    let mut put = |code: u32, width: u32| {
        bits |= u64::from(code) << used;
        used += width;
        while used >= 8 {
            codes.push(bits as u8);
            bits >>= 8;
            used -= 8;
        }
    };
    put(256, 9);
    put(1, 9);
    let mut width = 9;
    for code in 258..4096 {
        put(code, width);
        if code + 1 == 1 << width && width < 12 {
            width += 1;
        }
    }
    (0..1000).for_each(|_| put(4095, 12));

    let of_size = |width: u16, height: u16| {
        let mut picture = vec![0x2c, 0, 0, 0, 0];
        picture.extend(width.to_le_bytes());
        picture.extend(height.to_le_bytes());
        picture.push(0);
        picture.extend(blocks(8, &codes));
        file((width, height), &[&picture])
    };
    // One, then strings of 2 to 3839 pixels, then 1000 times the longest
    let all = 3839 * 3840 / 2 + 1000 * 3839;
    let raster = load(&of_size(100, 100)).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(vec![1; 10_000]));
    assert!(all < 5000 * 5000);
    assert!(is_damaged(load(&of_size(5000, 5000))));
    let raster = load(&of_size(4000, (all / 4000) as u16)).expect("test: decode");
    assert_eq!(raster.samples, Samples::U8(vec![1; all / 4000 * 4000]));
}

#[test]
fn files_that_are_not_valid() {
    let too_few = picture((0, 0, 3, 3), 0, &[1; 8]);
    assert!(is_damaged(load(&file((3, 3), &[&too_few]))));
    assert!(is_damaged(load(&file((3, 3), &[]))), "no picture");
    let empty = picture((0, 0, 0, 1), 0, &[]);
    assert!(is_damaged(load(&file((1, 1), &[&empty]))));
    assert!(is_damaged(load(&file((1, 1), &[&[0x99]]))));
    let mut no_colors = file((1, 1), &[&picture((0, 0, 1, 1), 0, &[0])]);
    no_colors[10] = 0;
    no_colors.drain(13..25);
    assert!(is_damaged(load(&no_colors)));
}
