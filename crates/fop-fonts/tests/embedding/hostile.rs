//! Damaged and malicious fonts give errors, without a panic and without much
//! time or memory.

use super::build_outlines::{charstring, composite, glyf, rectangle, Cff, Private};
use super::*;
use std::time::{Duration, Instant};

/// Embeds the first glyphs of the font.
fn embed(face: Arc<LoadedFace>) -> Result<EmbeddedProgram, EmbedError> {
    let mut subset = FontSubset::new(face)?;
    for glyph in 0..8 {
        subset.use_glyph(GlyphId(glyph), "x");
    }
    subset.finish()
}

fn error_of(file: Vec<u8>) -> String {
    let start = Instant::now();
    let error = embed(face(file)).expect_err("test: a damaged font");
    assert!(start.elapsed() < Duration::from_secs(10), "{error}");
    error.to_string()
}

fn cff_error(cff: &Cff) -> String {
    error_of(otto(
        with_cff(FontBuilder::new("Bad").char('a', 600), cff).build(),
    ))
}

fn glyf_error(glyphs: &[Vec<u8>]) -> String {
    let (glyphs, offsets) = glyf(glyphs);
    let font = FontBuilder::new("Bad").chars("abc", 600);
    error_of(font.table(b"glyf", glyphs).table(b"loca", offsets).build())
}

#[test]
fn parts_of_glyphs() {
    let itself = [Vec::new(), composite(&[(1, 0, 0)]), Vec::new(), Vec::new()];
    assert_eq!(
        glyf_error(&itself),
        "the font is damaged: glyph 1 is a part of itself"
    );
    let circle = [
        Vec::new(),
        composite(&[(2, 0, 0)]),
        composite(&[(3, 0, 0), (3, 0, 0)]),
        composite(&[(1, 0, 0)]),
    ];
    assert_eq!(
        glyf_error(&circle),
        "the font is damaged: glyph 1 is a part of itself"
    );
    let missing = [Vec::new(), composite(&[(4, 0, 0)]), Vec::new(), Vec::new()];
    let message = "the font is damaged: glyph 1 has a part that does not exist";
    assert_eq!(glyf_error(&missing), message);
}

/// Each glyph names the next one 10,000 times. Reading a glyph again for each
/// place would take 100 million steps per level.
#[test]
fn many_parts() {
    let mut glyphs = vec![Vec::new()];
    glyphs.extend((2..=20).map(|next| composite(&vec![(next, 0, 0); 10_000])));
    glyphs.push(rectangle(0, 0, 10, 10));
    let chars: String = ('a'..='t').collect();
    let (glyphs, offsets) = glyf(&glyphs);
    let font = FontBuilder::new("Many").chars(&chars, 600);
    let font = font.table(b"glyf", glyphs).table(b"loca", offsets);
    let start = Instant::now();
    let program = embed(face(font.build())).expect("test: a correct font");
    assert_eq!(program.widths.len(), 21);
    assert!(start.elapsed() < Duration::from_secs(10));
}

/// Nine levels, each calling the next one 100 times: 10^18 numbers
#[test]
fn subroutines_that_multiply() {
    let mut cff = Cff::new(vec![vec![14], charstring(&[(&[-107], &[29])])]);
    for next in 1..9 {
        let next = [-107 + next];
        let calls = vec![(&next[..], &[29][..]); 100];
        cff.global.push(charstring(&calls));
    }
    cff.global
        .push(charstring(&[(&[1, 1][..], &[21][..]); 100]));
    assert_eq!(
        cff_error(&cff),
        "the font is damaged: its outlines are too large"
    );
}

/// 200 masks of 1000 bytes each, in a subroutine that is called 1000 times
#[test]
fn masks_that_multiply() {
    let hints = [(&[1; 32][..], &[18][..]); 500];
    let mask = [&[19][..], &[0xFF; 1000]].concat();
    let glyph = [
        charstring(&hints),
        charstring(&[(&[-107][..], &[29][..]); 1000]),
    ];
    let mut cff = Cff::new(vec![vec![14], glyph.concat()]);
    cff.global = vec![mask.repeat(200)];
    assert_eq!(
        cff_error(&cff),
        "the font is damaged: its outlines are too large"
    );
}

/// The offsets go up and down, so that each second glyph is the whole table.
#[test]
fn glyphs_and_tables_that_overlap() {
    let glyphs = rectangle(0, 0, 10, 10);
    let end = glyphs.len() as u32;
    let offsets = [0, end, 0, end, 0].map(u32::to_be_bytes).concat();
    let font = FontBuilder::new("Bad").chars("abc", 600);
    let font = font.table(b"glyf", glyphs).table(b"loca", offsets);
    let mut subset = FontSubset::new(face(font.build())).expect("test: may be embedded");
    subset.use_glyph(GlyphId(2), "b");
    let error = subset.finish().expect_err("test: a damaged font");
    let message = "the font is damaged: the outlines of glyphs overlap";
    assert_eq!(error.to_string(), message);

    // The first table reaches over all others.
    let mut file = collection(&[composites().fs_type(0x0100)]);
    let record = 16 + 12;
    let offset = &file[record + 8..record + 12];
    let offset = u32::from_be_bytes([offset[0], offset[1], offset[2], offset[3]]);
    let length = (file.len() as u32 - offset).to_be_bytes();
    file[record + 12..record + 16].copy_from_slice(&length);
    assert_eq!(error_of(file), "the font is damaged: its tables overlap");
}

#[test]
fn outlines_of_cff() {
    let glyph = |code: Vec<u8>| Cff::new(vec![vec![14], code]);
    let damaged = |what: &str| format!("the font is damaged: glyph 1: {what}");
    for (code, message) in [
        (charstring(&[(&[0], &[10])]), "a subroutine is missing"),
        (vec![10], "a subroutine is missing"),
        (vec![28, 1], "its outline is cut off"),
        (
            charstring(&[(&[1; 16], &[18, 19])]),
            "its outline is cut off",
        ),
        (
            charstring(&[(&[1; 49], &[5])]),
            "its outline has too many operands",
        ),
        // "add" and a reserved operator
        (
            vec![140, 140, 12, 10],
            "its outline has an unknown operator",
        ),
        (vec![2], "its outline has an unknown operator"),
    ] {
        assert_eq!(cff_error(&glyph(code)), damaged(message));
    }
    let mut cff = glyph(charstring(&[(&[-107], &[10])]));
    cff.private[0].subroutines = vec![charstring(&[(&[-107], &[10])])];
    assert_eq!(
        cff_error(&cff),
        damaged("its subroutines are nested too deeply")
    );
    // 65536 hints
    let hints = vec![(&[1; 48][..], &[1][..]); 2731];
    assert_eq!(
        cff_error(&glyph(charstring(&hints))),
        damaged("its outline has too many hints")
    );

    let seac = glyph(charstring(&[(&[0, 0, 65, 66], &[14])]));
    let message = "the font cannot be embedded, because it has a glyph made of two others by \
                   \"endchar\"";
    assert_eq!(cff_error(&seac), message);
}

/// A subset cannot contain the damaged glyphs, but all others: a document that uses
/// one of them loses this glyph and not its font.
#[test]
fn damaged_glyphs_are_found() {
    // 1 and 6 are good, 2 is its own part, 3 needs 2, 4 has a part that does not
    // exist, 5 needs 1.
    let outline = rectangle(10, 0, 500, 700);
    let (glyphs, offsets) = glyf(&[
        Vec::new(),
        outline.clone(),
        composite(&[(2, 0, 0)]),
        composite(&[(2, 5, 0)]),
        composite(&[(9, 0, 0)]),
        composite(&[(1, 20, 0)]),
        outline,
    ]);
    let font = FontBuilder::new("Partly").chars("abcdef", 600);
    let truetype = font.table(b"glyf", glyphs).table(b"loca", offsets).build();
    let good = charstring(&[(&[100, 0], &[21]), (&[300], &[6]), (&[], &[14])]);
    let cff = Cff::new(vec![
        vec![14],
        good.clone(),
        vec![2],
        vec![10],
        vec![28, 1],
        good.clone(),
        good,
    ]);
    let font = FontBuilder::new("Partly").chars("abcdef", 600);
    let cff = otto(with_cff(font, &cff).build());
    for file in [truetype, cff] {
        let font = face(file);
        let all: Vec<GlyphId> = (0..7).map(GlyphId).collect();
        let mut subset = FontSubset::new(Arc::clone(&font)).expect("test: a font");
        // In two calls, as for two pages
        let mut found = subset.damaged_glyphs(&all[..3]);
        found.extend(subset.damaged_glyphs(&all[3..]));
        found.sort_by_key(|(glyph, _)| glyph.0);
        let numbers: Vec<u16> = found.iter().map(|(glyph, _)| glyph.0).collect();
        assert_eq!(numbers, [2, 3, 4], "{found:?}");
        assert!(found
            .iter()
            .all(|(_, e)| matches!(e, EmbedError::Damaged(_))));
        // The others are as they were.
        check(&font, &[1, 5, 6]);
        subset.use_glyph(GlyphId(2), "b");
        assert!(subset.finish().is_err());
    }
}

/// 30,000 glyphs that are all the same megabyte: parts without end, the last one of
/// which does not exist. Reading it for each of them would take 5 billion steps.
#[test]
fn a_large_damaged_outline_for_every_glyph() {
    const COUNT: u16 = 30_000;
    let mut parts = vec![(0, 0, 0); 160_000];
    parts.push((u16::MAX, 0, 0));
    let outline = composite(&parts);
    let length = outline.len().next_multiple_of(4) as u32;
    // The offsets go up and down, and begin at the end.
    let offsets = (0..=COUNT).flat_map(|at| (u32::from(at % 2 == 0) * length).to_be_bytes());
    let mut data = outline;
    data.resize(length as usize, 0);
    let chars: String = ('\u{3400}'..).take(usize::from(COUNT) - 1).collect();
    let font = FontBuilder::new("Same").chars(&chars, 600);
    let mut head = table_of(&font.build(), b"head");
    head[50..52].copy_from_slice(&[0, 1]);
    let font = font.table(b"head", head).table(b"glyf", data);
    let font = font.table(b"loca", offsets.collect());
    let mut subset = FontSubset::new(face(font.build())).expect("test: a font");
    let all: Vec<GlyphId> = (1..COUNT).map(GlyphId).collect();
    let start = Instant::now();
    assert_eq!(subset.damaged_glyphs(&all).len(), all.len());
    let time = start.elapsed();
    assert!(time < Duration::from_secs(10), "{time:?}");
}

/// A triangle whose last coordinate is missing, and a part without its place
#[test]
fn outlines_that_are_cut_off() {
    // One contour, a box, three points, no instructions, their flags, and x and y of
    // each with two bytes
    let mut triangle: Vec<u8> = [1u16, 0, 0, 500, 700, 2, 0]
        .iter()
        .flat_map(|word| word.to_be_bytes())
        .collect();
    triangle.extend([1, 1, 1]);
    for change in [0i16, 500, -250, 0, 0, 700] {
        triangle.extend(change.to_be_bytes());
    }
    assert_eq!(triangle.len(), 29);
    // The same with one flag for all three points
    let mut repeated = triangle.clone();
    repeated.splice(14..17, [0x09, 2]);
    let part = composite(&[(1, 0, 0)]);
    for (outline, short) in [(&triangle, 27), (&repeated, 26), (&part, part.len() - 4)] {
        // The next glyph begins at once, so nothing else fills the place.
        let cut = outline[..short].to_vec();
        for (outline, is_whole) in [(outline.clone(), true), (cut, false)] {
            let filler = vec![0; (4 - outline.len() % 4) % 4];
            let mut offsets = vec![0, triangle.len() + 3, triangle.len() + 3 + outline.len()];
            offsets.insert(0, 0);
            let data = [&triangle[..], &[0; 3], &outline, &filler].concat();
            let offsets: Vec<u8> = offsets
                .iter()
                .flat_map(|&at| (at as u32).to_be_bytes())
                .collect();
            let font = FontBuilder::new("Short").chars("ab", 600);
            let font = font.table(b"glyf", data).table(b"loca", offsets);
            let head = {
                let file = font.build();
                let mut head = table_of(&file, b"head");
                head[50..52].copy_from_slice(&[0, 1]);
                head
            };
            let font = face(font.table(b"head", head).build());
            let mut subset = FontSubset::new(font).expect("test: a font");
            let found = subset.damaged_glyphs(&[GlyphId(1), GlyphId(2)]);
            let expected = EmbedError::Damaged("the outline of glyph 2 is cut off".to_string());
            let expected = (!is_whole).then_some((GlyphId(2), expected));
            assert_eq!(found, Vec::from_iter(expected), "{short}");
        }
    }
}

/// Each second one of 20,000 glyphs is damaged. If the good ones were checked again for
/// each of them, this would be 100 million outlines.
#[test]
fn many_damaged_glyphs() {
    const COUNT: u16 = 20_000;
    let chars: String = ('\u{3400}'..).take(usize::from(COUNT) - 1).collect();
    let pick = |good: Vec<u8>, bad: &dyn Fn(u16) -> Vec<u8>| -> Vec<Vec<u8>> {
        let glyph = |number| match number {
            0 => good.clone(),
            _ if number % 2 == 0 => bad(number),
            _ => good.clone(),
        };
        (0..COUNT).map(glyph).collect()
    };
    let glyphs = pick(rectangle(10, 0, 500, 700), &|own| composite(&[(own, 0, 0)]));
    let (glyphs, offsets) = glyf(&glyphs);
    let font = FontBuilder::new("Half").chars(&chars, 600);
    let truetype = font.table(b"glyf", glyphs).table(b"loca", offsets).build();
    let good = charstring(&[(&[100, 0], &[21]), (&[300], &[6]), (&[], &[14])]);
    let cff = Cff::new(pick(good, &|_| vec![2]));
    let cff = otto(with_cff(FontBuilder::new("Half").chars(&chars, 600), &cff).build());
    for file in [truetype, cff] {
        let mut subset = FontSubset::new(face(file)).expect("test: a font");
        let all: Vec<GlyphId> = (1..COUNT).map(GlyphId).collect();
        let start = Instant::now();
        let mut found: Vec<u16> = subset
            .damaged_glyphs(&all)
            .iter()
            .map(|(glyph, _)| glyph.0)
            .collect();
        assert!(
            start.elapsed() < Duration::from_secs(10),
            "{:?}",
            start.elapsed()
        );
        found.sort_unstable();
        assert!(found.into_iter().eq((2..COUNT).step_by(2)));
    }
}

/// A glyph that takes all steps of the check does not take them from the others. A font
/// with many of them must not take long, though.
#[test]
fn a_glyph_that_is_too_large_is_alone() {
    let good = charstring(&[(&[100, 0], &[21]), (&[300], &[6]), (&[], &[14])]);
    let huge = charstring(&[(&[-107], &[29])]);
    for (count, others) in [(1, true), (200, false)] {
        let mut glyphs = vec![vec![14]];
        glyphs.extend(vec![huge.clone(); count]);
        glyphs.push(good.clone());
        let mut cff = Cff::new(glyphs);
        // Nine levels, each calling the next one 100 times
        for next in 1..9 {
            let next = [-107 + next];
            cff.global
                .push(charstring(&vec![(&next[..], &[29][..]); 100]));
        }
        cff.global
            .push(charstring(&[(&[1, 1][..], &[21][..]); 100]));
        let chars: String = ('\u{3400}'..).take(count + 1).collect();
        let font = otto(with_cff(FontBuilder::new("Huge").chars(&chars, 600), &cff).build());
        let mut subset = FontSubset::new(face(font)).expect("test: a font");
        let last = GlyphId(count as u16 + 1);
        let all: Vec<GlyphId> = (1..=last.0).map(GlyphId).collect();
        let start = Instant::now();
        let found = subset.damaged_glyphs(&all);
        assert!(start.elapsed() < Duration::from_secs(10));
        assert_eq!(found.len(), count + usize::from(!others));
        assert_eq!(found.iter().all(|(glyph, _)| *glyph != last), others);
        if others {
            subset.use_glyph(last, "x");
            assert_eq!(subset.finish().map(|program| program.widths.len()), Ok(2));
        }
    }
}

/// Every subset contains `.notdef`, although no text shows it.
#[test]
fn a_damaged_notdef_does_no_harm() {
    let (glyphs, offsets) = glyf(&[composite(&[(0, 0, 0)]), rectangle(0, 0, 500, 700)]);
    let font = FontBuilder::new("Bad").char('a', 600);
    let truetype = font.table(b"glyf", glyphs).table(b"loca", offsets).build();
    let good = charstring(&[(&[100, 0], &[21]), (&[300], &[6]), (&[], &[14])]);
    let cff = Cff::new(vec![vec![2], good]);
    let cff = otto(with_cff(FontBuilder::new("Bad").char('a', 600), &cff).build());
    for file in [truetype, cff] {
        let font = face(file);
        let mut subset = FontSubset::new(Arc::clone(&font)).expect("test: a font");
        assert!(subset.damaged_glyphs(&[GlyphId(0), GlyphId(1)]).is_empty());
        subset.use_glyph(GlyphId(1), "a");
        let program = subset.finish().expect("test: a subset");
        let embedded = Program::new(&program);
        assert_eq!(embedded.path(1), path(&font, 1));
        assert_eq!(embedded.path(0), None);
    }
}

/// `subsetter` 0.2.6 panics for the first two, and for the last one if a document
/// uses a glyph of each dictionary.
#[test]
fn dictionaries_of_cff() {
    let message = "the font is damaged: a dictionary of the CFF program is not correct";
    // 1E99 as StdHW and as an element of FontMatrix
    let huge = [30, 0x1B, 0x99, 0xFF];
    let mut cff = cff();
    cff.private[0].entries = [&huge[..], &[10]].concat();
    assert_eq!(cff_error(&cff), message);
    let mut cff = super::cff();
    cff.top = [&huge[..], &[139, 139, 140, 139, 139, 12, 7]].concat();
    assert_eq!(cff_error(&cff), message);

    let mut cff = Cff::new(vec![vec![14]; 257]);
    cff.private = vec![Private::default(); 256];
    cff.cids = Some((0..257).map(|glyph| (glyph as u8, glyph)).collect());
    let message = "the font is damaged: the CFF program has too many font dictionaries";
    assert_eq!(cff_error(&cff), message);
}

/// Strings beyond the reach of 16 bits, where sums would overflow. The subset is
/// made without the names.
#[test]
fn names_that_overflow() {
    for (count, length, offset) in [(1u16, 0xFFFFu16, 0xFFFFu16), (6000, 0, 0), (1, 9, 9)] {
        let mut name = Vec::new();
        for value in [0, count, 6] {
            name.extend(u16::to_be_bytes(value));
        }
        for _ in 0..count {
            for value in [3, 1, 0x0409, 0, length, offset] {
                name.extend(value.to_be_bytes());
            }
        }
        let program = check(&face(composites().table(b"name", name).build()), &[1]);
        assert!(!has_table(&program, b"name"));
    }
    assert!(has_table(
        &check(&face(composites().build()), &[1]),
        b"name"
    ));
}

fn words(values: &[(usize, u16)], length: usize) -> Vec<u8> {
    let mut table = vec![0; length];
    for &(at, value) in values {
        table[at..at + 2].copy_from_slice(&value.to_be_bytes());
    }
    table
}

/// An advance and a side bearing for each of the five glyphs of `composites`
const METRICS: [u16; 10] = [500, 0, 600, 50, 400, 50, 400, 50, 600, 50];

#[test]
fn metrics_that_are_too_long_or_too_short() {
    let hmtx = METRICS.map(u16::to_be_bytes).concat();
    // Bytes after the last field of `hhea`
    let hhea = |long: u16, length| words(&[(0, 1), (4, 900), (34, long)], length);
    let font = composites().table(b"hhea", hhea(5, 40));
    let program = check(&face(font.table(b"hmtx", hmtx.clone()).build()), &[4, 2]);
    assert_eq!(program.widths, [500.0, 600.0, 400.0, 400.0, 600.0]);
    // One advance for all glyphs from 2, without the side bearings of 3 and 4
    let font = composites().table(b"hhea", hhea(3, 36));
    let program = check(&face(font.table(b"hmtx", hmtx[..12].into()).build()), &[4]);
    assert_eq!(program.widths, [500.0, 400.0, 400.0, 400.0, 600.0]);

    for (font, message) in [
        (
            composites().table(b"hhea", hhea(5, 36)),
            "the table \"hmtx\" is cut off",
        ),
        (
            composites().table(b"hhea", hhea(0, 36)),
            "the table \"hmtx\" is cut off",
        ),
        (
            composites().table(b"hhea", hhea(5, 36)[..34].into()),
            "the table \"hhea\" is cut off",
        ),
    ] {
        let font = font.table(b"hmtx", hmtx[..19].into());
        assert_eq!(
            error_of(font.build()),
            format!("the font is damaged: {message}")
        );
    }
}

#[test]
fn head_and_maxp() {
    let head = [(0, 1), (12, 0x5F0F), (14, 0x3CF5), (18, 1000), (50, 2)];
    for (font, message) in [
        (
            composites().table(b"head", words(&head, 54)),
            "the format of the table \"loca\" is unknown",
        ),
        (
            composites().table(b"maxp", words(&[(2, 0x5000), (4, 5)], 6)),
            "the table \"maxp\" is cut off",
        ),
        (
            composites().table(b"maxp", words(&[(0, 1)], 32)),
            "it has no glyphs",
        ),
    ] {
        assert_eq!(
            error_of(font.build()),
            format!("the font is damaged: {message}")
        );
    }
}

/// A program without a matrix has 1000 units per em. The advances of a font with
/// 2000 would be halved in a PDF file, but not the outlines.
#[test]
fn units_of_a_cff_program() {
    let head = [(0, 1), (12, 0x5F0F), (14, 0x3CF5), (18, 2000), (50, 1)];
    let font = |cff: &Cff| {
        let font = with_cff(FontBuilder::new("Units").chars("ab", 600), cff);
        otto(font.table(b"head", words(&head, 54)).build())
    };
    let message = "the font cannot be embedded, because it has a CFF program for another number \
                   of units per em";
    assert_eq!(error_of(font(&cff())), message);
    assert_eq!(error_of(font(&cid_keyed())), message);

    // .0005 0 0 .0005 0 0
    let half = [&[30, 0xA0, 0x00, 0x5F][..], &[139, 139]].concat();
    let matrix = [&half[..], &half[..4], &[139, 139, 12, 7]].concat();
    let mut cff = cff();
    cff.top = matrix.clone();
    let program = check(&face(font(&cff)), &[1]);
    assert_eq!(program.widths, [250.0, 300.0]);
    assert_eq!(Program::new(&program).0.units_per_em(), 2000);
    let mut cff = cid_keyed();
    cff.top = matrix;
    assert_eq!(
        check(&face(font(&cff)), &[1, 2]).widths,
        [250.0, 300.0, 300.0]
    );
}

/// Entries of lists that contain one another, or that are searched again and again
#[test]
fn lists_of_cff_that_multiply() {
    // The offsets of the two strings are 1, 15 and 14.
    let mut program = cff().build();
    let strings = b"AdobeIdentity";
    let at = program
        .windows(strings.len())
        .position(|bytes| bytes == strings)
        .expect("test: the strings");
    program[at - 4] = 15;
    let font = FontBuilder::new("Strings").chars("abc", 600);
    let font = font.without(b"glyf").without(b"loca");
    let font = font.table(b"CFF ", program);
    assert_eq!(
        error_of(otto(font.build())),
        "the font is damaged: the CFF program is cut off or has wrong offsets"
    );

    // 65,000 glyphs, each with a range of its own
    let count = 65_000u16;
    let mut cff = Cff::new(vec![vec![14]; count.into()]);
    cff.private = vec![Private::default(); 2];
    cff.cids = Some((0..count).map(|glyph| ((glyph % 2) as u8, glyph)).collect());
    let mut program = cff.build();
    program.truncate(program.len() - usize::from(count) - 1);
    program.push(3);
    program.extend(count.to_be_bytes());
    for glyph in 0..count {
        program.extend(glyph.to_be_bytes());
        program.push((glyph % 2) as u8);
    }
    program.extend(count.to_be_bytes());
    let font = FontBuilder::new("Ranges")
        .char('a', 600)
        .without(b"glyf")
        .without(b"loca")
        .table(b"CFF ", program)
        .table(b"maxp", words(&[(2, 0x5000), (4, count)], 6))
        .table(b"hhea", words(&[(0, 1), (34, 1)], 36))
        .table(b"hmtx", vec![0; 4]);
    let face = face(otto(font.build()));
    let mut subset = FontSubset::new(Arc::clone(&face)).expect("test: may be embedded");
    for glyph in 0..count {
        subset.use_glyph(GlyphId(glyph), "x");
    }
    let start = Instant::now();
    assert_eq!(
        subset.finish().map_err(|error| error.to_string()),
        Err("the font is damaged: its list of font dictionaries is too long".into())
    );
    assert!(start.elapsed() < Duration::from_secs(10));
    check(&face, &[count - 1, 1]);
}

fn samples() -> [Vec<u8>; 2] {
    [
        collection(&[composites(), variable().fs_type(0x0100)]),
        otto(collection(&[
            cff_font(),
            cid_font(),
            cid_font().fs_type(0x0100),
        ])),
    ]
}

/// Embeds the first glyphs. If that works in spite of the damage, the program has
/// to show the same outlines and advances as `outline` and `advance`. It may show a
/// damaged glyph that `outline` refuses. Returns the number of the faces, and of the
/// programs that were compared.
fn exercise(file: Vec<u8>) -> (usize, usize) {
    let faces = faces(file);
    let mut compared = 0;
    for face in &faces {
        let _ = (embedding(face), postscript_name(face));
        let paths = [0, 1, 2, 3, 4, 5, 6, 7].map(|glyph| path(face, glyph));
        let Ok(mut subset) = FontSubset::new(Arc::clone(face)) else {
            continue;
        };
        let cids = [0, 1, 2, 3, 4, 5, 6, 7].map(|n| subset.use_glyph(GlyphId(n), "x").cid);
        let Ok(program) = subset.finish() else {
            continue;
        };
        if program.tag.is_none() {
            // The bytes of the font itself
            continue;
        }
        compared += 1;
        let embedded = Program::new(&program);
        for ((glyph, cid), path) in (0..).zip(cids).zip(paths) {
            if cid == 0 && glyph != 0 {
                continue;
            }
            if path.is_some() {
                assert_eq!(embedded.any_path(cid), path, "glyph {glyph}");
            }
            let advance = f64::from(face.advance(GlyphId(glyph)));
            let width = advance * 1000.0 / f64::from(face.units_per_em());
            assert_eq!(program.widths[usize::from(cid)], width, "glyph {glyph}");
            if program.kind == ProgramKind::TrueType {
                assert_eq!(embedded.advance(cid), advance, "glyph {glyph}");
            }
        }
    }
    (faces.len(), compared)
}

#[test]
fn every_truncation() {
    for (file, count) in samples().into_iter().zip([2, 3]) {
        assert_eq!(exercise(file.clone()), (count, count - 1));
        for length in 0..file.len() {
            exercise(file[..length].to_vec());
        }
    }
}

#[test]
fn random_damage() {
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut random = |below: usize| {
        // xorshift64
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    for file in samples() {
        let mut compared = 0;
        for _ in 0..3000 {
            let mut damaged = file.clone();
            for _ in 0..=random(4) {
                let at = random(damaged.len());
                damaged[at] = [0, 0xFF, 0x7F, 0x80, random(256) as u8][random(5)];
            }
            compared += exercise(damaged).1;
        }
        // Much of the damage is in tables that a subset does not need.
        assert!(compared > 1000, "{compared}");
    }
}

/// Whatever is wrong with some glyphs, the others can be embedded: a subset fails only
/// if the font cannot even be embedded with a glyph that is empty.
#[test]
fn random_damage_costs_glyphs_and_not_the_font() {
    let mut state = 0x2545_F491_4F6C_DD1D_u64;
    let mut random = |below: usize| {
        // xorshift64
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state % below as u64) as usize
    };
    for file in samples() {
        let (mut partly, mut failed) = (0, 0);
        for _ in 0..3000 {
            let mut damaged = file.clone();
            for _ in 0..=random(4) {
                let at = random(damaged.len());
                damaged[at] = [0, 0xFF, 0x7F, 0x80, random(256) as u8][random(5)];
            }
            for font in faces(damaged) {
                let Ok(mut subset) = FontSubset::new(font) else {
                    continue;
                };
                let empty = subset.clone();
                let all: Vec<GlyphId> = (1..8).map(GlyphId).collect();
                let bad = subset.damaged_glyphs(&all);
                let is_good = |glyph: &&GlyphId| bad.iter().all(|(damaged, _)| damaged != *glyph);
                for glyph in all.iter().filter(is_good) {
                    subset.use_glyph(*glyph, "");
                }
                match subset.finish() {
                    Ok(_) => partly += usize::from(!bad.is_empty()),
                    Err(error) => {
                        failed += 1;
                        assert!(empty.finish().is_err(), "{error}, without {bad:?}");
                    }
                }
            }
        }
        println!("{partly} without a glyph, {failed} not at all");
        assert!(partly > 50, "{partly}");
    }
}

fn table_of(file: &[u8], tag: &[u8; 4]) -> Vec<u8> {
    let tables = usize::from(u16::from_be_bytes([file[4], file[5]]));
    let mut records = file[12..].chunks(16).take(tables);
    let record = records.find(|record| record.starts_with(tag));
    let record = record.expect("test: table");
    let number = |at: usize| {
        let bytes = record[at..at + 4].try_into().expect("test: four bytes");
        u32::from_be_bytes(bytes) as usize
    };
    file[number(8)..][..number(12)].to_vec()
}
