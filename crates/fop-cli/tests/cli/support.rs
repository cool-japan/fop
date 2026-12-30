//! Fonts and pictures made by the test

#[path = "../../../fop-fonts/tests/support/build_font.rs"]
#[allow(dead_code)]
pub mod build_font;

use crate::common::ONE_PAGE;
use build_font::FontBuilder;

/// A font whose letters are boxes, half an em wide
pub fn latin_font(family: &str) -> Vec<u8> {
    let letters: String = (' '..='~').collect();
    FontBuilder::new(family).chars(&letters, 500).build()
}

/// A file with several fonts
pub fn collection(fonts: &[Vec<u8>]) -> Vec<u8> {
    let number = |bytes: &[u8]| u32::from_be_bytes(bytes.try_into().expect("test: four bytes"));
    let mut file = b"ttcf\0\x01\0\0".to_vec();
    file.extend((fonts.len() as u32).to_be_bytes());
    let mut start = 12 + 4 * fonts.len() as u32;
    for font in fonts {
        file.extend(start.to_be_bytes());
        start += font.len() as u32;
    }
    for font in fonts {
        let start = file.len();
        file.extend(font);
        // The positions of the tables count from the start of the file.
        let tables = usize::from(u16::from_be_bytes([font[4], font[5]]));
        for table in 0..tables {
            let at = start + 12 + 16 * table + 8;
            let offset = number(&file[at..at + 4]) + start as u32;
            file[at..at + 4].copy_from_slice(&offset.to_be_bytes());
        }
    }
    file
}

/// A bitmap of one colour (red, green, blue), 24 bits per pixel
pub fn bmp(width: u32, height: u32, [r, g, b]: [u8; 3]) -> Vec<u8> {
    let row = (width as usize * 3).next_multiple_of(4);
    let size = row * height as usize;
    let mut file = b"BM".to_vec();
    let header = [54 + size as u32, 0, 54, 40, width, height, 24 << 16 | 1];
    let rest = [0, size as u32, 0, 0, 0, 0];
    for field in header.into_iter().chain(rest) {
        file.extend(field.to_le_bytes());
    }
    for _ in 0..height {
        let start = file.len();
        for _ in 0..width {
            file.extend([b, g, r]);
        }
        file.resize(start + row, 0);
    }
    file
}

/// `ONE_PAGE` with a picture after the text, in line 11 and column 7
pub fn picture_document(src: &str) -> String {
    let picture = format!(
        "</fo:block>\n      <fo:block><fo:external-graphic src=\"{src}\"/></fo:block>\n    "
    );
    ONE_PAGE.replace("</fo:block>\n    ", &picture)
}

/// A PNG picture of 9 x 9 red pixels with an ICC profile, of which only the header is there
pub fn png_with_profile() -> Vec<u8> {
    let chunk = |kind: &[u8; 4], data: &[u8]| {
        let content = [kind, data].concat();
        // The CRC of the PNG specification, annex D
        let crc = content.iter().fold(u32::MAX, |crc, byte| {
            (0..8).fold(crc ^ u32::from(*byte), |crc, _| {
                (crc >> 1) ^ if crc & 1 == 1 { 0xEDB8_8320 } else { 0 }
            })
        });
        let length = (data.len() as u32).to_be_bytes();
        [&length[..], &content, &(!crc).to_be_bytes()].concat()
    };
    let compressed = |data: &[u8]| oxiarc_deflate::zlib_compress(data, 6).expect("test: compress");
    let mut profile = vec![0; 132];
    profile[3] = 132;
    profile[8] = 2; // the version
    profile[12..24].copy_from_slice(b"mntrRGB XYZ ");
    profile[36..40].copy_from_slice(b"acsp");
    let rows = [vec![0], [255, 0, 0].repeat(9)].concat().repeat(9);
    [
        b"\x89PNG\r\n\x1A\n".to_vec(),
        chunk(b"IHDR", &[0, 0, 0, 9, 0, 0, 0, 9, 8, 2, 0, 0, 0]),
        chunk(b"iCCP", &[&b"p\0\0"[..], &compressed(&profile)].concat()),
        chunk(b"IDAT", &compressed(&rows)),
        chunk(b"IEND", &[]),
    ]
    .concat()
}
