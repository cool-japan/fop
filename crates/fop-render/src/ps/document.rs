//! The frame around the pages: structuring comments, procedures and fonts.

use super::encoding::Encoding;
use super::fonts::{EmbeddedFont, PsFont};
use super::page::{encoded_name, font_name};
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
% (s) width SQ: show one glyph, made narrow enough for the width
/SQ {
  gsave currentpoint translate
  1 index stringwidth pop 2 copy lt { div } { pop pop 1 } ifelse 1 scale
  0 0 moveto show
  grestore
} bind def
% width left bottom right top CD: begin a glyph, which can be kept as pixels
/CD { 5 -1 roll 0 6 2 roll setcachedevice newpath } bind def
% /FontName unitsPerEm [bounds] [encoding] <<procedures>> T3: define a font
/T3 {
  9 dict begin
    /CharProcs exch def
    /Encoding exch def
    /FontBBox exch def
    /FontMatrix exch 1 exch div dup matrix scale def
    /FontType 3 def
    /FopProcs FopProcs def
    /BuildGlyph {
      1 index /FopProcs get begin
      exch /CharProcs get exch
      2 copy known not { pop /.notdef } if
      get exec
      end
    } bind def
    /BuildChar { 1 index /Encoding get exch get 1 index /BuildGlyph get exec } bind def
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
    pub(super) embedded: Vec<EmbeddedFont>,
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

    /// The characters that are printed as boxes, because no font has them.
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

    fn fonts(&self) -> BTreeSet<PsFont> {
        self.pages.iter().flat_map(|p| &p.fonts).copied().collect()
    }

    /// The fonts that the document contains
    fn embedded(&self) -> impl Iterator<Item = &EmbeddedFont> {
        let fonts = self.fonts();
        let is_used = move |index: usize| fonts.contains(&PsFont::Embedded(index));
        // Of a font that must not be divided, all parts are in the document.
        let fonts = self.embedded.iter().enumerate();
        fonts.filter_map(move |(index, font)| {
            (font.is_part_of_whole || is_used(index)).then_some(font)
        })
    }

    /// The standard fonts with their encodings
    fn standard(&self) -> StandardFonts {
        standard_fonts(&self.fonts())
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

        let standard = self.standard().into_iter().map(|(font, _)| font.name());
        write_fonts(f, "%%DocumentNeededResources:", standard)?;
        writeln!(f, "%%DocumentSuppliedResources: procset FopProcs 1.0 0")?;
        for name in self.encodings().into_iter().filter_map(Encoding::name) {
            writeln!(f, "%%+ encoding {name}")?;
        }
        for font in self.embedded() {
            writeln!(f, "%%+ font {}", font.name)?;
        }
        writeln!(f, "%%EndComments")
    }

    fn encodings(&self) -> BTreeSet<Encoding> {
        self.standard().into_iter().map(|(_, e)| e).collect()
    }

    fn write_setup(&self, f: &mut Formatter<'_>) -> Result {
        writeln!(f, "%%BeginSetup")?;
        for encoding in self.encodings() {
            write_encoding(f, encoding)?;
        }
        let standard = self.standard();
        write_included(f, &standard)?;
        writeln!(f, "FopProcs begin")?;
        write_font_setup(f, &standard, self.embedded())?;
        writeln!(f, "end")?;
        writeln!(f, "%%EndSetup")
    }

    fn write_page(&self, f: &mut Formatter<'_>, page_number: usize, page: &PsPage) -> Result {
        write_page_comments(f, page_number, page)?;
        writeln!(f, "%%PageMedia: {}", media_name(page))?;
        let names = page.fonts.iter().map(|font| match font {
            PsFont::Standard(font, _) => font.name().to_string(),
            embedded @ PsFont::Embedded(_) => font_name(*embedded, &self.embedded),
        });
        write_fonts(f, "%%PageResources:", names)?;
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
        write_prolog(f)?;
        self.write_setup(f)?;
        for (index, page) in self.pages.iter().enumerate() {
            self.write_page(f, index + 1, page)?;
        }
        writeln!(f, "%%Trailer")?;
        writeln!(f, "%%EOF")
    }
}

fn write_prolog(f: &mut Formatter<'_>) -> Result {
    writeln!(f, "%%BeginProlog")?;
    writeln!(f, "%%BeginResource: procset FopProcs 1.0 0")?;
    f.write_str(PROCEDURES)?;
    writeln!(f, "%%EndResource")?;
    writeln!(f, "%%EndProlog")
}

fn write_encoding(f: &mut Formatter<'_>, encoding: Encoding) -> Result {
    let Some(name) = encoding.name() else {
        return Ok(());
    };
    let glyphs = encoding.glyphs();
    writeln!(f, "%%BeginResource: encoding {name}")?;
    writeln!(f, "/{name} [ 32 {{ /.notdef }} repeat")?;
    for line in glyphs.chunks(8) {
        writeln!(f, "/{}", line.join(" /"))?;
    }
    writeln!(f, "{} {{ /.notdef }} repeat ] def", 224 - glyphs.len())?;
    writeln!(f, "%%EndResource")
}

/// Standard fonts with their encodings
type StandardFonts = BTreeSet<(StandardFont, Encoding)>;

fn standard_fonts<'a>(fonts: impl IntoIterator<Item = &'a PsFont>) -> StandardFonts {
    let fonts = fonts.into_iter();
    fonts
        .filter_map(|font| match font {
            PsFont::Standard(font, encoding) => Some((*font, *encoding)),
            PsFont::Embedded(_) => None,
        })
        .collect()
}

fn write_included(f: &mut Formatter<'_>, standard: &StandardFonts) -> Result {
    let faces: BTreeSet<StandardFont> = standard.iter().map(|(face, _)| *face).collect();
    for face in faces {
        writeln!(f, "%%IncludeResource: font {}", face.name())?;
    }
    Ok(())
}

/// Makes the fonts ready for use.
fn write_font_setup<'a>(
    f: &mut Formatter<'_>,
    standard: &StandardFonts,
    embedded: impl Iterator<Item = &'a EmbeddedFont>,
) -> Result {
    for &(face, encoding) in standard {
        let Some(name) = encoding.name() else {
            continue;
        };
        let new_name = encoded_name(face, encoding);
        writeln!(f, "/{new_name} /{} {name} RE", face.name())?;
    }
    for font in embedded {
        writeln!(f, "%%BeginResource: font {}", font.name)?;
        write!(f, "{font}")?;
        writeln!(f, "%%EndResource")?;
    }
    Ok(())
}

fn write_page_comments(f: &mut Formatter<'_>, page_number: usize, page: &PsPage) -> Result {
    writeln!(f, "%%Page: {page_number} {page_number}")?;
    write_bounding_box(f, "Page", page.width, page.height)?;
    let orientation = if page.width > page.height {
        "Landscape"
    } else {
        "Portrait"
    };
    writeln!(f, "%%PageOrientation: {orientation}")
}

/// The beginning of a document whose pages are not known yet
///
/// Everything that depends on them is at the end. As every page has to be complete on its
/// own, its fonts are in its setup.
pub(super) struct StreamHeader;

impl Display for StreamHeader {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        writeln!(f, "%!PS-Adobe-3.0")?;
        writeln!(f, "%%Creator: FOP (Rust) {}", env!("CARGO_PKG_VERSION"))?;
        // Images need it, and whether there are any is not known.
        writeln!(f, "%%LanguageLevel: 3")?;
        writeln!(f, "%%DocumentData: Clean7Bit")?;
        writeln!(f, "%%Pages: (atend)")?;
        writeln!(f, "%%PageOrder: Ascend")?;
        writeln!(f, "%%BoundingBox: (atend)")?;
        writeln!(f, "%%HiResBoundingBox: (atend)")?;
        writeln!(f, "%%DocumentNeededResources: (atend)")?;
        writeln!(f, "%%DocumentSuppliedResources: (atend)")?;
        writeln!(f, "%%EndComments")?;
        write_prolog(f)?;
        writeln!(f, "%%BeginSetup")?;
        for encoding in ENCODINGS {
            write_encoding(f, encoding)?;
        }
        writeln!(f, "%%EndSetup")
    }
}

const ENCODINGS: [Encoding; 2] = [Encoding::WinAnsi, Encoding::Extended];

/// A page that needs nothing from others
pub(super) struct StreamPage<'a> {
    pub number: usize,
    pub page: &'a PsPage,
    pub embedded: &'a [EmbeddedFont],
}

impl Display for StreamPage<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        let page = self.page;
        write_page_comments(f, self.number, page)?;
        let standard = standard_fonts(&page.fonts);
        let names = page.fonts.iter().map(|font| match font {
            PsFont::Standard(font, _) => font.name().to_string(),
            embedded @ PsFont::Embedded(_) => font_name(*embedded, self.embedded),
        });
        write_fonts(f, "%%PageResources:", names)?;
        writeln!(f, "%%BeginPageSetup")?;
        let (width, height) = (number(page.width), number(page.height));
        writeln!(f, "<< /PageSize [{width} {height}] >> setpagedevice")?;
        // The fonts are forgotten after the page.
        writeln!(f, "/FopPage save def")?;
        write_included(f, &standard)?;
        writeln!(f, "FopProcs begin")?;
        write_font_setup(f, &standard, self.embedded.iter())?;
        writeln!(f, "%%EndPageSetup")?;
        write!(f, "{page}")?;
        writeln!(f, "%%PageTrailer")?;
        writeln!(f, "end")?;
        writeln!(f, "showpage")?;
        writeln!(f, "FopPage restore")
    }
}

/// What the end of a document says about all of its pages
#[derive(Debug, Default)]
pub(super) struct StreamTrailer {
    pages: usize,
    width: f64,
    height: f64,
    needed: BTreeSet<StandardFont>,
    supplied: Vec<String>,
}

impl StreamTrailer {
    pub fn add(&mut self, page: &StreamPage<'_>) {
        self.pages += 1;
        self.width = self.width.max(page.page.width);
        self.height = self.height.max(page.page.height);
        let standard = standard_fonts(&page.page.fonts);
        self.needed
            .extend(standard.into_iter().map(|(face, _)| face));
        let names = page.embedded.iter().map(|font| font.name.clone());
        self.supplied.extend(names);
    }
}

impl Display for StreamTrailer {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        writeln!(f, "%%Trailer")?;
        writeln!(f, "%%Pages: {}", self.pages)?;
        write_bounding_box(f, "", self.width, self.height)?;
        let needed = self.needed.iter().map(|font| font.name());
        write_fonts(f, "%%DocumentNeededResources:", needed)?;
        writeln!(f, "%%DocumentSuppliedResources: procset FopProcs 1.0 0")?;
        for name in ENCODINGS.into_iter().filter_map(Encoding::name) {
            writeln!(f, "%%+ encoding {name}")?;
        }
        for name in &self.supplied {
            writeln!(f, "%%+ font {name}")?;
        }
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

/// The names are sorted. The same font with two encodings counts once.
fn write_fonts(
    f: &mut Formatter<'_>,
    keyword: &str,
    names: impl Iterator<Item = impl AsRef<str>>,
) -> Result {
    let mut last: Option<String> = None;
    for name in names {
        let name = name.as_ref();
        if last.as_deref() == Some(name) {
            continue;
        }
        let keyword = if last.is_none() { keyword } else { "%%+" };
        writeln!(f, "{keyword} font {name}")?;
        last = Some(name.to_string());
    }
    Ok(())
}

fn media_name(page: &PsPage) -> String {
    format!("{}x{}", number(page.width), number(page.height))
}
