//! Fonts, pictures and documents made by the tests

#[path = "../../../fop-fonts/tests/support/build_font.rs"]
#[allow(dead_code)]
mod build_font;

/// A font of the family "Boxes", whose letters are boxes half an em wide
pub fn font() -> Vec<u8> {
    let letters: String = (' '..='~').collect();
    build_font::FontBuilder::new("Boxes")
        .chars(&letters, 500)
        .build()
}

/// A red bitmap with 24 bits per pixel, which is 54 bytes longer than its rows
pub fn bmp(width: u32, height: u32) -> Vec<u8> {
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
            file.extend([0, 0, 255]);
        }
        file.resize(start + row, 0);
    }
    file
}

/// A document whose content starts in line 7
pub fn document(content: &str) -> String {
    format!(
        r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
<fo:layout-master-set>
<fo:simple-page-master master-name="A" page-width="300pt" page-height="400pt">
<fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence master-reference="A"><fo:flow flow-name="xsl-region-body">
{content}
</fo:flow></fo:page-sequence></fo:root>"#
    )
}

/// The picture is in line 7 and column 11.
pub fn picture(src: &str) -> String {
    document(&format!(
        "<fo:block><fo:external-graphic src=\"{src}\"/></fo:block>"
    ))
}

pub fn contains(data: &[u8], part: &str) -> bool {
    data.windows(part.len())
        .any(|window| window == part.as_bytes())
}
