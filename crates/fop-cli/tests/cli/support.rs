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
