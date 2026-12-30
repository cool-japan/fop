//! Embedding: the licence, subsets, complete fonts, outlines and the text of
//! glyphs

mod build_outlines;
#[allow(dead_code)]
#[path = "../support/mod.rs"]
mod support;

#[path = "../../../../tests/support/cpu_time.rs"]
mod cpu_time;
mod hostile;
mod substitutes;
#[cfg(feature = "system-fonts")]
mod system;

use build_outlines::{cff2, charstring, composite, fvar, glyf, gvar, rectangle, Cff, Private};
use cpu_time::CpuTime;
use fop_fonts::{
    embedding, outline, postscript_name, EmbedError, EmbeddedProgram, Embedding, FontSetBuilder,
    FontSubset, GlyphId, LoadedFace, OutlinePen, ProgramKind, Restriction, UsedGlyph,
};
use read_fonts::model::Font;
use read_fonts::types::Tag;
use read_fonts::FontRef;
use std::fmt::Write;
use std::sync::Arc;
use support::build_font::{collection, FontBuilder};
use support::context;

/// The faces of a file
fn faces(file: Vec<u8>) -> Vec<Arc<LoadedFace>> {
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_bytes(file.into()).build(&ctx);
    let set = set.expect("test: not stopped");
    set.faces().filter_map(|(id, _)| set.face(id)).collect()
}

fn face(file: Vec<u8>) -> Arc<LoadedFace> {
    faces(file).pop().expect("test: a face")
}

/// Writes a path like SVG
#[derive(Default)]
struct Path(String);

impl OutlinePen for Path {
    fn move_to(&mut self, x: f32, y: f32) {
        let _ = write!(self.0, "M{x} {y}");
    }
    fn line_to(&mut self, x: f32, y: f32) {
        let _ = write!(self.0, "L{x} {y}");
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        let _ = write!(self.0, "Q{x1} {y1} {x} {y}");
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let _ = write!(self.0, "C{x1} {y1} {x2} {y2} {x} {y}");
    }
    fn close(&mut self) {
        self.0.push('Z');
    }
}

/// The outline by the function of this crate, `None` for an empty one
fn path(face: &LoadedFace, glyph: u16) -> Option<String> {
    let mut path = Path::default();
    let drawn = outline(face, GlyphId(glyph), &mut path);
    assert_eq!(drawn, !path.0.is_empty());
    drawn.then_some(path.0)
}

/// Reads an embedded program, which has no names and no characters and can be a
/// bare CFF program.
struct Program(Font);

impl Program {
    fn new(program: &EmbeddedProgram) -> Self {
        let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(program.data.clone());
        Self(Font::new(bytes, 0).expect("test: a font"))
    }

    fn path(&self, glyph: u16) -> Option<String> {
        self.draw(glyph).expect("test: a correct outline")
    }

    /// `None` for a damaged outline too
    fn any_path(&self, glyph: u16) -> Option<String> {
        self.draw(glyph).ok().flatten()
    }

    fn draw(&self, glyph: u16) -> Result<Option<String>, read_fonts::model::Error> {
        use read_fonts::model::glyph::outline::{DrawMemory, DrawOptions, PathElement as E};
        let Some(glyph) = self.0.outline_glyphs().get(glyph.into()) else {
            return Ok(None);
        };
        let mut elements: Vec<E> = Vec::new();
        glyph.draw(&DrawOptions::new(), DrawMemory::Scratch, &mut elements)?;
        let mut path = Path::default();
        for element in elements {
            match element {
                E::MoveTo { x, y } => path.move_to(x, y),
                E::LineTo { x, y } => path.line_to(x, y),
                E::QuadTo { cx0, cy0, x, y } => path.quad_to(cx0, cy0, x, y),
                #[rustfmt::skip]
                E::CurveTo { cx0, cy0, cx1, cy1, x, y } => path.curve_to(cx0, cy0, cx1, cy1, x, y),
                E::Close => path.close(),
            }
        }
        Ok(Some(path.0).filter(|path| !path.is_empty()))
    }

    fn advance(&self, glyph: u16) -> f64 {
        f64::from(self.0.glyph_metrics().h_advance(glyph.into()))
    }
}

/// Embeds these glyphs, whose texts do not matter, and compares each with the
/// original.
fn check(face: &Arc<LoadedFace>, glyphs: &[u16]) -> EmbeddedProgram {
    let mut subset = FontSubset::new(Arc::clone(face)).expect("test: may be embedded");
    let used: Vec<_> = glyphs
        .iter()
        .map(|&glyph| (glyph, subset.use_glyph(GlyphId(glyph), "x").cid))
        .collect();
    let program = subset.finish().expect("test: a program");
    let embedded = Program::new(&program);
    for (glyph, cid) in used.into_iter().chain([(0, 0)]) {
        // The glyph of a CID in a program with CIDs of its own
        let number = match embedded.0.glyph_by_cid(cid.into()) {
            Some(number) if program.kind == ProgramKind::CffCid => number.to_u32() as u16,
            _ => cid,
        };
        assert_eq!(embedded.path(number), path(face, glyph), "glyph {glyph}");
        let width =
            f64::from(face.advance(GlyphId(glyph))) * 1000.0 / f64::from(face.units_per_em());
        assert_eq!(program.widths[usize::from(cid)], width, "glyph {glyph}");
        if program.kind == ProgramKind::TrueType {
            assert_eq!(
                embedded.advance(number),
                f64::from(face.advance(GlyphId(glyph)))
            );
        }
    }
    program
}

fn has_table(program: &EmbeddedProgram, tag: &[u8; 4]) -> bool {
    let font = FontRef::new(&program.data).expect("test: a font file");
    font.table_data(Tag::new(tag)).is_some()
}

fn word_sum(data: &[u8]) -> u32 {
    data.chunks(4).fold(0, |sum: u32, chunk| {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        sum.wrapping_add(u32::from_be_bytes(word))
    })
}

const BOX_600: &str = "M50 0L550 0L550 700L50 700Z";
const BOX_400: &str = "M50 0L350 0L350 700L50 700Z";

/// 'a' (1) and 'b' (2) are rectangles, 'c' (3) is made of both, 'd' (4) of 'c'
/// and 'a'.
fn composites() -> FontBuilder {
    let font = FontBuilder::new("Composites")
        .chars("ad", 600)
        .chars("bc", 400);
    let (glyphs, offsets) = glyf(&[
        Vec::new(),
        rectangle(50, 0, 550, 700),
        rectangle(10, 20, 30, 40),
        composite(&[(2, 100, 5), (1, 0, -50)]),
        composite(&[(3, 0, 1000), (1, 0, 0)]),
    ]);
    font.table(b"glyf", glyphs).table(b"loca", offsets)
}

/// The glyphs 1 to 3: a rectangle with hints that needs a local and a global
/// subroutine, a curve, and a mask after hints that no operator announces
fn cff() -> Cff {
    let mut cff = Cff::new(vec![
        charstring(&[(&[], &[14])]),
        charstring(&[
            (&[0, 20, 680, 20], &[18]),        // hstemhm
            (&[50, 20, 460, 20], &[19, 0xF0]), // hintmask, vertical hints first
            (&[50, 0], &[21]),                 // rmoveto
            (&[-107], &[10]),                  // callsubr
        ]),
        charstring(&[
            (&[100, 0], &[21]),
            (&[0, 100, 100, 100, 100, 0], &[8]), // rrcurveto
            (&[], &[14]),
        ]),
        charstring(&[(&[50], &[22]), (&[300], &[6]), (&[-107], &[29])]),
    ]);
    cff.private[0].subroutines = vec![charstring(&[(&[500], &[6]), (&[-106], &[29])])];
    cff.global = vec![
        charstring(&[(&[700], &[7]), (&[-300], &[6]), (&[], &[14])]),
        charstring(&[(&[700], &[7]), (&[-500], &[6]), (&[], &[14])]),
    ];
    cff
}

const CURVE: &str = "M100 0C100 100 200 200 300 200Z";

fn with_cff(font: FontBuilder, cff: &Cff) -> FontBuilder {
    font.without(b"glyf")
        .without(b"loca")
        .table(b"CFF ", cff.build())
}

fn cff_font() -> FontBuilder {
    with_cff(
        FontBuilder::new("Outlines").chars("ab", 600).char('c', 400),
        &cff(),
    )
}

/// Marks a font file, or all in a collection, as one with CFF outlines.
fn otto(mut file: Vec<u8>) -> Vec<u8> {
    let starts = if file.starts_with(b"ttcf") {
        file[12..].chunks(4).take(usize::from(file[11])).collect()
    } else {
        vec![&[0; 4][..]]
    };
    let starts: Vec<usize> = starts
        .into_iter()
        .map(|at| u32::from_be_bytes([at[0], at[1], at[2], at[3]]) as usize)
        .collect();
    for start in starts {
        file[start..start + 4].copy_from_slice(b"OTTO");
    }
    file
}

/// The Private dictionaries differ in their subroutine 0: the same call gives a
/// wide and a narrow rectangle.
fn cid_keyed() -> Cff {
    let glyph = charstring(&[(&[50, 0], &[21]), (&[-107], &[10])]);
    let mut cff = Cff::new(vec![charstring(&[(&[], &[14])]), glyph.clone(), glyph]);
    let local = |width: i16| Private {
        entries: Vec::new(),
        subroutines: vec![charstring(&[
            (&[width], &[6]),
            (&[700], &[7]),
            (&[-width], &[6]),
            (&[], &[14]),
        ])],
    };
    cff.private = vec![local(500), local(300)];
    cff.cids = Some(vec![(0, 0), (0, 10), (1, 7)]);
    cff
}

fn cid_font() -> FontBuilder {
    with_cff(
        FontBuilder::new("Cid").char('a', 600).char('b', 400),
        &cid_keyed(),
    )
}

#[test]
fn outlines_of_glyf_and_cff() {
    let glyf = face(composites().build());
    assert_eq!(path(&glyf, 0), None);
    assert_eq!(path(&glyf, 1).as_deref(), Some(BOX_600));
    let parts = "M110 25L130 25L130 45L110 45ZM50 -50L550 -50L550 650L50 650Z";
    assert_eq!(path(&glyf, 3).as_deref(), Some(parts));
    assert_eq!(path(&glyf, 5), None);
    assert_eq!(path(&glyf, u16::MAX), None);

    let cff = face(otto(cff_font().build()));
    let paths = [0, 1, 2, 3].map(|glyph| path(&cff, glyph));
    let expected = [None, Some(BOX_600), Some(CURVE), Some(BOX_400)];
    assert_eq!(paths.each_ref().map(Option::as_deref), expected);

    let cid = face(otto(cid_font().build()));
    let paths = [1, 2].map(|glyph| path(&cid, glyph));
    assert_eq!(
        paths.each_ref().map(Option::as_deref),
        [Some(BOX_600), Some(BOX_400)]
    );
}

/// CIDs follow the first use; the parts of 'c' and 'd' come after them.
#[test]
fn subset_of_glyf() {
    let face = face(composites().build());
    let program = check(&face, &[4, 2, 4]);
    assert_eq!(program.kind, ProgramKind::TrueType);
    // .notdef, 'd', 'b', then 'c' and 'a'
    assert_eq!(program.widths, [500.0, 600.0, 400.0, 400.0, 600.0]);
    assert_eq!(Program::new(&program).0.num_glyphs(), 5);
    assert!(!has_table(&program, b"cmap"));
    // OpenType, "head": checkSumAdjustment
    assert_eq!(word_sum(&program.data), 0xB1B0_AFBA);
    assert!(program.data.len() < face.data().len());
}

#[test]
fn subset_of_cff() {
    let program = check(&face(otto(cff_font().build())), &[3, 1, 2]);
    assert_eq!(program.kind, ProgramKind::CffCid);
    assert!(program.data.starts_with(&[1, 0]), "a bare CFF program");
    assert!(Program::new(&program).0.is_cid_keyed());
    assert_eq!(program.widths, [500.0, 400.0, 600.0, 600.0]);
    // Only one of them, so the subroutines of the other glyphs are not needed
    check(&face(otto(cff_font().build())), &[2]);
}

#[test]
fn subset_of_a_cid_keyed_font() {
    for glyphs in [&[1, 2][..], &[2, 1], &[2]] {
        let program = check(&face(otto(cid_font().build())), glyphs);
        assert_eq!(program.widths.len(), glyphs.len() + 1);
    }
}

#[test]
fn subsets_of_collections() {
    let file = collection(&[
        FontBuilder::new("First").chars("ab", 600),
        composites().weight(700),
    ]);
    let both = faces(file);
    assert_eq!(both.len(), 2);
    check(&both[0], &[2, 1]);
    check(&both[1], &[3, 1]);
    // `FontBuilder` starts upwards.
    let upwards = "M50 0L50 700L550 700L550 0Z";
    assert_eq!(path(&both[0], 2).as_deref(), Some(upwards));

    let both = faces(otto(collection(&[cid_font(), cff_font()])));
    assert_eq!(both.len(), 2);
    check(&both[0], &[2]);
    check(&both[1], &[2, 3]);
}

#[test]
fn a_font_without_used_glyphs_has_notdef() {
    for file in [composites().build(), otto(cff_font().build())] {
        let program = check(&face(file), &[]);
        assert_eq!(program.widths, [500.0]);
        assert!(program.to_unicode.is_empty());
    }
}

#[test]
fn widths_are_thousandths_of_an_em() {
    // 'a' is 600 of 2048 units wide.
    let mut head = vec![0; 54];
    for (at, value) in [(0, 1u16), (12, 0x5F0F), (14, 0x3CF5), (18, 2048), (50, 1)] {
        head[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }
    let font = FontBuilder::new("Units")
        .char('a', 600)
        .table(b"head", head);
    let program = check(&face(font.build()), &[1]);
    assert_eq!(program.widths, [500.0 / 2.048, 292.96875]);
}

/// The same uses give the same bytes; the tag names the glyphs.
#[test]
fn subsets_are_reproducible() {
    for file in [composites().build(), otto(cid_font().build())] {
        let first = check(&face(file.clone()), &[1, 2]);
        assert_eq!(check(&face(file.clone()), &[1, 2, 1]), first);
        let other = check(&face(file), &[2]);
        let tags = [first.tag, other.tag].map(|tag| tag.expect("test: a subset"));
        assert_ne!(tags[0], tags[1]);
        assert!(tags.concat().iter().all(u8::is_ascii_uppercase));
    }
}

#[test]
fn text_of_glyphs() {
    let font = FontBuilder::new("Text")
        .chars("Aefi", 600)
        .ligature("ffi", 800);
    let (a, f, ffi) = (font.glyph('A'), font.glyph('f'), font.ligature_glyph(0));
    let mut subset = FontSubset::new(face(font.build())).expect("test: may be embedded");
    let mut show = |glyph, text| {
        let used = subset.use_glyph(GlyphId(glyph), text);
        (used.cid, used.needs_actual_text)
    };
    assert_eq!(show(ffi, "ffi"), (1, false));
    assert_eq!(show(a, "A"), (2, false));
    assert_eq!(show(ffi, "ffi"), (1, false));
    // The same picture for a Greek letter
    assert_eq!(show(a, "\u{391}"), (2, true));
    assert_eq!(show(a, "A"), (2, false));
    // A part of a cluster of several glyphs does not decide about the text.
    assert_eq!(show(f, ""), (3, true));
    assert_eq!(show(f, "f"), (3, false));
    // .notdef and a glyph that does not exist
    assert_eq!(show(0, "Ж"), (0, true));
    assert_eq!(show(999, "x"), (0, true));
    let program = subset.finish().expect("test: a program");
    let texts: Vec<_> = program
        .to_unicode
        .iter()
        .map(|(&cid, text)| (cid, &**text))
        .collect();
    assert_eq!(texts, [(1, "ffi"), (2, "A"), (3, "f")]);
    assert_eq!(program.widths, [500.0, 800.0, 600.0, 600.0]);
}

/// The licence of the generated fonts, and what the index says about the same
#[test]
fn fs_type_agrees_with_the_index() {
    use Embedding::{CompleteOnly, Forbidden, Subset};
    for (bits, expected) in [
        (0x0000, Subset),
        (0x0002, Forbidden(Restriction::License)),
        (0x0004, Subset),
        (0x0006, Subset),
        (0x0008, Subset),
        (0x0100, CompleteOnly),
        (0x0200, Forbidden(Restriction::BitmapsOnly)),
    ] {
        let font = composites().fs_type(bits).build();
        assert_eq!(embedding(&face(font)), expected, "{bits:#06x}");
    }
    assert_eq!(
        embedding(&face(composites().without(b"OS/2").build())),
        Subset
    );

    // All values and versions in one collection each
    for version in 0..=5u16 {
        let fonts: Vec<_> = (0..64u16)
            .map(|n| {
                let bits = (n & 15) | (n & 0x30) << 4;
                let mut os2 = vec![0; 96];
                os2[..2].copy_from_slice(&version.to_be_bytes());
                os2[8..10].copy_from_slice(&bits.to_be_bytes());
                composites().table(b"OS/2", os2)
            })
            .collect();
        let (ctx, _) = context();
        let set = FontSetBuilder::new().add_bytes(collection(&fonts).into());
        let set = set.build(&ctx).expect("test: not stopped");
        assert_eq!(set.faces().len(), 64);
        for (id, record) in set.faces() {
            let face = set.face(id).expect("test: a face");
            let forbidden = matches!(embedding(&face), Forbidden(_));
            assert_eq!(record.embeddable, !forbidden, "{version} {}", record.index);
            let refused = matches!(FontSubset::new(face), Err(EmbedError::Forbidden(_)));
            assert_eq!(refused, forbidden);
        }
    }
}

/// `fsType` 0x0100: the file as it is, with the numbers of its glyphs
#[test]
fn complete_fonts() {
    let file = composites().fs_type(0x0100).build();
    let program = check(&face(file.clone()), &[4, 1]);
    assert_eq!((program.tag, &program.data), (None, &file));
    assert_eq!(program.widths, [500.0, 600.0, 400.0, 400.0, 600.0]);
    let keys: Vec<_> = program.to_unicode.into_keys().collect();
    assert_eq!(keys, [1, 4]);

    // A face of a collection as a file of its own
    let file = collection(&[cid_font(), composites().fs_type(0x0100)]);
    let program = check(&faces(file)[1], &[3]);
    assert!(program.data.starts_with(&[0, 1, 0, 0]));
    assert_eq!(word_sum(&program.data), 0xB1B0_AFBA);
    for tag in [b"cmap", b"OS/2", b"name", b"loca"] {
        assert!(has_table(&program, tag));
    }

    // Without CIDs, the CID is the number of the glyph.
    let program = check(&face(otto(cff_font().fs_type(0x0100).build())), &[3, 1]);
    assert_eq!((program.tag, program.data), (None, cff().build()));
}

/// The CIDs are those of the CFF program, 10 and 7.
#[test]
fn a_complete_cid_keyed_font_keeps_its_cids() {
    let face = face(otto(cid_font().fs_type(0x0100).build()));
    let mut subset = FontSubset::new(Arc::clone(&face)).expect("test: may be embedded");
    let cids = [1, 2].map(|glyph| subset.use_glyph(GlyphId(glyph), "x").cid);
    assert_eq!(cids, [10, 7]);
    let program = check(&face, &[1, 2]);
    assert_eq!(program.data, cid_keyed().build());
    let mut widths = [500.0; 11];
    (widths[7], widths[10]) = (400.0, 600.0);
    assert_eq!(program.widths, widths);
}

fn variable() -> FontBuilder {
    composites()
        .table(b"fvar", fvar())
        .table(b"gvar", gvar(&[false, true, true, false, false]))
}

/// The default instance is embedded, as static outlines.
#[test]
fn a_variable_font_gives_its_default_instance() {
    let file = variable().build();
    // The variations of the test are real: they move 'a' by 10 units.
    let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> = Arc::new(file.clone());
    let font = Font::new(bytes, 0).expect("test: a font");
    let heavy = font
        .instance_builder()
        .variations([("wght", 900.0)])
        .build();
    let moved = "M60 0L560 0L560 700L60 700Z";
    assert_eq!(Program(heavy).path(1).as_deref(), Some(moved));

    let face = face(file);
    assert_eq!(path(&face, 1).as_deref(), Some(BOX_600));
    let program = check(&face, &[1, 3]);
    assert_eq!(Program::new(&program).path(1).as_deref(), Some(BOX_600));
    for tag in [b"fvar", b"gvar"] {
        assert!(!has_table(&program, tag));
    }
}

/// CFF2 is not a format of PDF (ISO 32000-2, table 124). The outlines are there
/// for the output of pixels.
#[test]
fn cff2_can_be_drawn_but_not_embedded() {
    let glyph = charstring(&[
        (&[50, 0], &[21]),
        (&[500], &[6]),
        (&[700], &[7]),
        (&[-500], &[6]),
    ]);
    let font = FontBuilder::new("Two").char('a', 600);
    let font = font.without(b"glyf").without(b"loca");
    let font = font.table(b"CFF2", cff2(&[Vec::new(), glyph]));
    let two = face(otto(font.build()));
    assert_eq!(path(&two, 1).as_deref(), Some(BOX_600));
    let error = FontSubset::new(two).expect_err("test: refused");
    let message = "the font cannot be embedded, because it has variable outlines in the table CFF2";
    assert_eq!(error.to_string(), message);

    // Beside CFF, which is used then
    let font = font.table(b"CFF ", cff().build());
    let program = check(&face(otto(font.build())), &[1]);
    assert_eq!(program.kind, ProgramKind::CffCid);
}

/// The index says the same, so that such a font is not chosen for a PDF file.
#[test]
fn fonts_without_static_outlines_are_not_embeddable() {
    let two = |name: &str| {
        let font = FontBuilder::new(name).char('a', 600);
        font.table(b"CFF2", cff2(&[Vec::new(), Vec::new()]))
    };
    let only = two("Only").without(b"glyf").without(b"loca");
    let fonts = [
        only.clone(),
        only.table(b"CFF ", cff().build()),
        two("Glyf"),
        two("Parts").table(b"VARC", vec![0; 24]),
    ];
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_bytes(collection(&fonts).into());
    let set = set.build(&ctx).expect("test: not stopped");
    let embeddable: Vec<_> = set.faces().map(|(_, face)| face.embeddable).collect();
    assert_eq!(embeddable, [false, true, true, false]);
    let accepted = set.faces().take(3).map(|(id, _)| {
        let face = set.face(id).expect("test: a face");
        FontSubset::new(face).is_ok()
    });
    assert_eq!(accepted.collect::<Vec<_>>(), embeddable[..3]);
}

#[test]
fn postscript_names() {
    let name = |font: FontBuilder| postscript_name(&face(font.build()));
    assert_eq!(name(composites().name(6, "Test-Regular")), "Test-Regular");
    assert_eq!(
        name(FontBuilder::new("My (Font) 1").char('a', 500)),
        "MyFont1"
    );
    assert_eq!(name(FontBuilder::new("明朝").char('a', 500)), "UnnamedFont");
}

#[test]
fn numbers_are_plain_data() {
    let used = UsedGlyph {
        cid: 1,
        needs_actual_text: false,
    };
    fn shared<T: Send + Sync>(_: T) {}
    shared(used);
    shared(FontSubset::new(face(composites().build())));
}
