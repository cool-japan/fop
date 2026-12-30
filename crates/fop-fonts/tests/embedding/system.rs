//! The fonts of this machine. The first test adds to those with generated fonts
//! and says so when it has nothing to check.

use super::*;
use fop_fonts::{standard_substitute, FontSet};
use fop_types::font_metrics::StandardFont;
use std::time::Instant;

fn system() -> Arc<FontSet> {
    let (ctx, _) = context();
    let set = FontSetBuilder::new().system_fonts(true);
    set.build(&ctx).expect("test: not stopped")
}

/// `glyf`, CFF without and with CIDs, the last one in a collection
#[test]
fn well_known_fonts() {
    let set = system();
    for family in ["DejaVu Sans", "Nimbus Sans", "Noto Sans CJK JP"] {
        let mut faces = set.faces();
        let found = faces.find(|(_, face)| face.families.iter().any(|name| **name == *family));
        let Some(face) = found.and_then(|(id, _)| set.face(id)) else {
            eprintln!("not checked: {family} is not installed");
            continue;
        };
        let glyphs = "Çédille & ﬁn, Ж骨語かな\u{1F600}".chars();
        let glyphs: Vec<u16> = glyphs.filter_map(|c| Some(face.glyph(c)?.0)).collect();
        assert!(glyphs.len() > 10, "{family}");
        let program = check(&face, &glyphs);
        assert!(
            program.data.len() < 60_000,
            "{family}: {}",
            program.data.len()
        );
        // Its shapes are those of the font, so 'C' with cedilla is not empty.
        assert!(path(&face, glyphs[0]).is_some());
    }
    for font in [StandardFont::Helvetica, StandardFont::Symbol] {
        println!(
            "{font:?}: {:?}",
            standard_substitute(&set, font).and_then(|id| set.record(id))
        );
    }
}

/// `cargo test --release -p fop-fonts --test embedding -- --ignored --nocapture`
#[test]
#[ignore = "takes long; reads all fonts"]
fn all_fonts() {
    let set = system();
    let (mut subsets, mut refused, mut damaged) = (0, 0, 0);
    let start = Instant::now();
    for (id, record) in set.faces() {
        let Some(face) = set.face(id) else {
            continue;
        };
        let name = postscript_name(&face);
        assert_eq!(
            record.embeddable,
            !matches!(embedding(&face), Embedding::Forbidden(_))
        );
        let mut subset = match FontSubset::new(Arc::clone(&face)) {
            Ok(subset) => subset,
            Err(error) => {
                println!("{name}: {error}");
                refused += 1;
                continue;
            }
        };
        // Every 97th glyph of a large font, all of a small one
        let mut count = 0;
        while subset.use_glyph(GlyphId(count), "x").cid != 0 || count == 0 {
            count += 1;
        }
        let all: Vec<GlyphId> = (1..count).map(GlyphId).collect();
        for (glyph, error) in subset.damaged_glyphs(&all).iter().take(3) {
            println!("{name}, glyph {}: {error}", glyph.0);
        }
        if let Err(error) = subset.finish() {
            println!("{name}, all glyphs: {error}");
            damaged += 1;
        }
        let step = usize::from(count / 500 + 1);
        let glyphs: Vec<u16> = (1..count).step_by(step).collect();
        check(&face, &glyphs);
        subsets += 1;
    }
    println!(
        "{subsets} subsets, {refused} refused, {damaged} damaged, {:?}",
        start.elapsed()
    );
}
