//! The frame around the pages: structuring comments, procedures and fonts.

use super::encoding::Encoding;
use super::page::font_name;
use super::PsPage;
use crate::paint::number;
use fop_types::font_metrics::StandardFont;
use std::collections::BTreeSet;
use std::fmt::{Display, Formatter, Result};

/// The operators of the pages, in a dictionary of their own so that they do not
/// disturb other programs.
const PROCEDURES: &str = "\
/FopProcs 32 dict def
FopProcs begin
/M { moveto } bind def
/L { lineto } bind def
/C { curveto } bind def
/NP { newpath } bind def
/CP { closepath } bind def
/RGB { setrgbcolor } bind def
/SH { show } bind def
% x y width height frect: fill a rectangle
/frect { rectfill } bind def
% /FontName size FN: select a font
/FN { selectfont } bind def
% /NewName /FontName encoding RE: define a font with another encoding vector
/RE {
  exch findfont dup length dict begin
    { 1 index /FID ne { def } { pop pop } ifelse } forall
    /Encoding exch def
    currentdict
  end
  definefont pop
} bind def
end
";

/// PostScript document builder - manages multiple pages
#[derive(Debug, Default)]
pub struct PsDocument {
    pages: Vec<PsPage>,
}

impl PsDocument {
    /// Create a new PostScript document
    pub fn new() -> Self {
        Self::default()
    }

    /// Add a page to the document
    pub fn add_page(&mut self, page: PsPage) {
        self.pages.push(page);
    }

    /// The characters that are printed as question marks, because the standard
    /// fonts do not have them.
    pub fn missing_characters(&self) -> String {
        let characters: BTreeSet<char> = self
            .pages
            .iter()
            .flat_map(|p| &p.missing)
            .copied()
            .collect();
        characters.into_iter().collect()
    }

    pub(super) fn has_transparency(&self) -> bool {
        self.pages.iter().any(|page| page.has_transparency)
    }

    fn fonts(&self) -> BTreeSet<(StandardFont, Encoding)> {
        self.pages.iter().flat_map(|p| &p.fonts).copied().collect()
    }

    fn write_header(&self, f: &mut Formatter<'_>) -> Result {
        writeln!(f, "%!PS-Adobe-3.0")?;
        writeln!(f, "%%Creator: FOP (Rust) {}", env!("CARGO_PKG_VERSION"))?;
        // FlateDecode came with Level 3.
        let level = if self.pages.iter().any(|page| page.has_images) {
            3
        } else {
            2
        };
        writeln!(f, "%%LanguageLevel: {level}")?;
        writeln!(f, "%%DocumentData: Clean7Bit")?;
        writeln!(f, "%%Pages: {}", self.pages.len())?;
        writeln!(f, "%%PageOrder: Ascend")?;
        let width = self.pages.iter().map(|p| p.width).fold(0.0, f64::max);
        let height = self.pages.iter().map(|p| p.height).fold(0.0, f64::max);
        write_bounding_box(f, "", width, height)?;

        let mut media: Vec<(String, f64, f64)> = Vec::new();
        for page in &self.pages {
            let name = media_name(page);
            if !media.iter().any(|(known, ..)| *known == name) {
                media.push((name, page.width, page.height));
            }
        }
        for (i, (name, width, height)) in media.iter().enumerate() {
            let keyword = if i == 0 { "%%DocumentMedia:" } else { "%%+" };
            let (width, height) = (number(*width), number(*height));
            writeln!(f, "{keyword} {name} {width} {height} 0 () ()")?;
        }

        write_fonts(f, "%%DocumentNeededResources:", &self.fonts())?;
        writeln!(f, "%%DocumentSuppliedResources: procset FopProcs 1.0 0")?;
        for name in self.encodings().into_iter().filter_map(Encoding::name) {
            writeln!(f, "%%+ encoding {name}")?;
        }
        writeln!(f, "%%EndComments")
    }

    fn encodings(&self) -> BTreeSet<Encoding> {
        self.fonts().into_iter().map(|(_, e)| e).collect()
    }

    fn write_setup(&self, f: &mut Formatter<'_>) -> Result {
        writeln!(f, "%%BeginSetup")?;
        for encoding in self.encodings() {
            let Some(name) = encoding.name() else {
                continue;
            };
            let glyphs = encoding.glyphs();
            writeln!(f, "%%BeginResource: encoding {name}")?;
            writeln!(f, "/{name} [ 32 {{ /.notdef }} repeat")?;
            for line in glyphs.chunks(8) {
                writeln!(f, "/{}", line.join(" /"))?;
            }
            writeln!(f, "{} {{ /.notdef }} repeat ] def", 224 - glyphs.len())?;
            writeln!(f, "%%EndResource")?;
        }
        let faces: BTreeSet<StandardFont> =
            self.fonts().into_iter().map(|(face, _)| face).collect();
        for face in faces {
            writeln!(f, "%%IncludeResource: font {}", face.name())?;
        }
        writeln!(f, "FopProcs begin")?;
        for (face, encoding) in self.fonts() {
            let Some(name) = encoding.name() else {
                continue;
            };
            let new_name = font_name(face, encoding);
            writeln!(f, "/{new_name} /{} {name} RE", face.name())?;
        }
        writeln!(f, "end")?;
        writeln!(f, "%%EndSetup")
    }

    fn write_page(f: &mut Formatter<'_>, page_number: usize, page: &PsPage) -> Result {
        writeln!(f, "%%Page: {page_number} {page_number}")?;
        write_bounding_box(f, "Page", page.width, page.height)?;
        let orientation = if page.width > page.height {
            "Landscape"
        } else {
            "Portrait"
        };
        writeln!(f, "%%PageOrientation: {orientation}")?;
        writeln!(f, "%%PageMedia: {}", media_name(page))?;
        write_fonts(f, "%%PageResources:", &page.fonts)?;
        writeln!(f, "%%BeginPageSetup")?;
        writeln!(
            f,
            "<< /PageSize [{} {}] >> setpagedevice",
            number(page.width),
            number(page.height)
        )?;
        writeln!(f, "FopProcs begin")?;
        writeln!(f, "%%EndPageSetup")?;
        write!(f, "{page}")?;
        writeln!(f, "%%PageTrailer")?;
        writeln!(f, "end")?;
        writeln!(f, "showpage")
    }
}

impl Display for PsDocument {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        self.write_header(f)?;
        writeln!(f, "%%BeginProlog")?;
        writeln!(f, "%%BeginResource: procset FopProcs 1.0 0")?;
        f.write_str(PROCEDURES)?;
        writeln!(f, "%%EndResource")?;
        writeln!(f, "%%EndProlog")?;
        self.write_setup(f)?;
        for (index, page) in self.pages.iter().enumerate() {
            Self::write_page(f, index + 1, page)?;
        }
        writeln!(f, "%%Trailer")?;
        writeln!(f, "%%EOF")
    }
}

/// The bounding box in whole points, which must not cut anything off, and the
/// exact one.
fn write_bounding_box(f: &mut Formatter<'_>, prefix: &str, width: f64, height: f64) -> Result {
    // A size like 200.0000001 is 200.
    let up = |value: f64| (value - 0.001).ceil().max(0.0);
    writeln!(f, "%%{prefix}BoundingBox: 0 0 {} {}", up(width), up(height))?;
    writeln!(
        f,
        "%%{prefix}HiResBoundingBox: 0 0 {} {}",
        number(width),
        number(height)
    )
}

fn write_fonts(
    f: &mut Formatter<'_>,
    keyword: &str,
    fonts: &BTreeSet<(StandardFont, Encoding)>,
) -> Result {
    let faces: BTreeSet<StandardFont> = fonts.iter().map(|(face, _)| *face).collect();
    for (i, face) in faces.into_iter().enumerate() {
        let keyword = if i == 0 { keyword } else { "%%+" };
        writeln!(f, "{keyword} font {}", face.name())?;
    }
    Ok(())
}

fn media_name(page: &PsPage) -> String {
    format!("{}x{}", number(page.width), number(page.height))
}
