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
    writeln!(f, "%%PageOrientation: {orientation}")?;
    writeln!(f, "%%PageMedia: {}", medium(page).0)
}

/// The name of the paper of a page, which follows from its size, and that size in points
fn medium(page: &PsPage) -> (String, String) {
    let (width, height) = (number(page.width), number(page.height));
    (format!("w{width}h{height}"), format!("{width} {height}"))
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
        writeln!(f, "%%DocumentMedia: (atend)")?;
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
    /// The sizes of the paper by their names, in the order of the pages
    media: Vec<(String, String)>,
    needed: BTreeSet<StandardFont>,
    supplied: Vec<String>,
}

impl StreamTrailer {
    pub fn add(&mut self, page: &StreamPage<'_>) {
        self.pages += 1;
        self.width = self.width.max(page.page.width);
        self.height = self.height.max(page.page.height);
        let medium = medium(page.page);
        if !self.media.contains(&medium) {
            self.media.push(medium);
        }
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
        // DSC 3.0, 5.2: name, width, height, weight, colour and type; what is not known is 0 or
        // empty.
        for (index, (name, size)) in self.media.iter().enumerate() {
            let keyword = if index == 0 { "DocumentMedia:" } else { "+" };
            writeln!(f, "%%{keyword} {name} {size} 0 () ()")?;
        }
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
