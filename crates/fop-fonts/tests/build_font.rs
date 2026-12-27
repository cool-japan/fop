//! The generated fonts are valid: `harfrust` and `read-fonts` find in them what
//! the builder was told

#[allow(dead_code)]
mod support;

use fop_fonts::{Decoration, FontKey, FontMetrics, FontSetBuilder, GlyphId, Slant, Stretch};
use harfrust::font::Font;
use harfrust::{shape, Buffer, Direction, ShapeOptions, ShaperFont};
use support::build_font::{collection, FontBuilder};
use support::context;

/// Glyph, cluster and advance of each glyph
fn shaped(font: &[u8], text: &str) -> Vec<(u32, u32, i32)> {
    let font = Font::new(font.to_vec(), 0).expect("test: a font");
    let mut buffer = Buffer::new();
    buffer.push_str(text);
    buffer.set_direction(Direction::LeftToRight);
    shape(
        &ShaperFont::new(&font),
        &mut buffer,
        ShapeOptions::default(),
    )
    .expect("test: shaping");
    let infos = buffer.glyph_infos().iter();
    infos
        .zip(buffer.glyph_positions())
        .map(|(info, position)| (info.glyph_id, info.cluster, position.x_advance))
        .collect()
}

#[test]
fn ligatures_and_kerning_work_in_a_shaper() {
    let builder = FontBuilder::new("Test")
        .char('A', 700)
        .char('V', 680)
        .char('f', 300)
        .char('i', 250)
        .ligature("fi", 520)
        .ligature("ffi", 790)
        .kern('A', 'V', -80)
        .kern('V', 'A', -70);
    let font = builder.build();
    let glyph = |c| u32::from(builder.glyph(c));
    assert_eq!(
        shaped(&font, "AVA"),
        [
            (glyph('A'), 0, 620),
            (glyph('V'), 1, 610),
            (glyph('A'), 2, 700)
        ]
    );
    let ligature = |number| u32::from(builder.ligature_glyph(number));
    assert_eq!(
        shaped(&font, "fifAffi"),
        [
            (ligature(0), 0, 520),
            (glyph('f'), 2, 300),
            (glyph('A'), 3, 700),
            (ligature(1), 4, 790)
        ]
    );
}

#[test]
fn a_loaded_face_has_the_glyphs_and_advances() {
    let builder = FontBuilder::new("Test").char('骨', 1000).char('a', 430);
    let (ctx, _) = context();
    let bytes = collection(&[FontBuilder::new("First").char('a', 100), builder.clone()]);
    let set = FontSetBuilder::new().add_bytes(bytes.into());
    let set = set.build(&ctx).expect("test: not stopped");
    let faces: Vec<_> = set.faces().map(|(id, _)| set.face(id)).collect();
    let [Some(first), Some(second)] = &faces[..] else {
        panic!("two faces expected: {faces:?}");
    };
    assert_eq!((first.index(), second.index()), (0, 1));
    assert!(std::sync::Arc::ptr_eq(first.data(), second.data()));
    assert_eq!(second.units_per_em(), 1000);
    assert_eq!(second.glyph('骨'), Some(GlyphId(builder.glyph('骨'))));
    assert_eq!(second.glyph('b'), None);
    assert_eq!(second.advance(GlyphId(builder.glyph('骨'))), 1000);
    assert_eq!(second.advance(GlyphId(builder.glyph('a'))), 430);
    assert_eq!(second.advance(GlyphId(9999)), 0);
    assert_eq!(first.advance(GlyphId(1)), 100);
}

/// The numbers are those that the builder writes; which line counts is told in
/// the OpenType specification at `USE_TYPO_METRICS`.
#[test]
fn metrics_come_from_the_tables() {
    let line = |builder: FontBuilder| {
        let (ctx, _) = context();
        let set = FontSetBuilder::new().add_bytes(builder.char('x', 500).build().into());
        let set = set.build(&ctx).expect("test: not stopped");
        let (id, _) = set.faces().next().expect("test: a face");
        set.metrics(FontKey::Face(id))
    };
    let font = FontBuilder::new("Test").typo_line([760, -240, 90]);
    let metrics = line(font.clone());
    let expected = FontMetrics {
        units_per_em: 1000,
        ascent: 900,
        descent: -300,
        line_gap: 50,
        x_height: 480,
        cap_height: 690,
        italic_angle: 0.0,
        underline: Decoration {
            position: -90,
            thickness: 60,
        },
        strikeout: Decoration {
            position: 300,
            thickness: 40,
        },
        bbox: [0, -200, 1000, 800],
        fixed_pitch: false,
    };
    assert_eq!(metrics, expected);

    let height = |metrics: FontMetrics| (metrics.ascent, metrics.descent, metrics.line_gap);
    let typo = line(font.clone().use_typo_metrics());
    assert_eq!(height(typo), (760, -240, 90));
    let without_hhea = font.clone().hhea_line([0, 0, 0]);
    assert_eq!(height(line(without_hhea.clone())), (760, -240, 90));
    let windows = without_hhea.typo_line([0, 0, 0]);
    assert_eq!(height(line(windows)), (1000, -400, 0));

    // Some fonts forget the sign of the descender.
    let unsigned = font.clone().hhea_line([900, 300, 50]);
    assert_eq!(height(line(unsigned)), (900, -300, 50));

    // Without OS/2 the height of the x is that of its box.
    let old = line(font.without(b"OS/2").without(b"post"));
    assert_eq!((old.x_height, old.cap_height), (700, 700));
    assert_eq!(old.underline.position, -75);
}

#[test]
fn styles_of_the_builder() {
    let (ctx, _) = context();
    let font = FontBuilder::new("Test")
        .weight(650)
        .width_class(3)
        .oblique();
    let set = FontSetBuilder::new().add_bytes(font.build().into());
    let set = set.build(&ctx).expect("test: not stopped");
    let (_, face) = set.faces().next().expect("test: a face");
    assert_eq!(
        (face.weight, face.stretch, face.slant),
        (650, Stretch::Condensed, Slant::Oblique)
    );
}
