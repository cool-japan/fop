//! Random cases against judges that share no code with this crate: the wording of
//! CSS for matching, and `harfrust` for the characters that a font can show

#[allow(dead_code)]
mod support;

use fop_fonts::{FontKey, FontRequest, FontSetBuilder, HanForms, Slant, Stretch};
use harfrust::font::Font;
use harfrust::{shape, Buffer, ShapeOptions, ShaperFont};
use support::build_font::{collection, FontBuilder};
use support::{context, pdf};

/// xorshift64
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % limit as u64) as usize
    }

    fn style(&mut self) -> Face {
        let slant = [Slant::Normal, Slant::Oblique, Slant::Italic][self.below(3)];
        let (weight, width) = (1 + self.below(9), 1 + self.below(9));
        (100 * weight as u16, slant, width as u16)
    }
}

/// Weight, slant and width class
type Face = (u16, Slant, u16);

/// CSS Fonts Level 3, 5.2, step 4, word for word: every property names the values
/// to try in their order, and the first one that a face has narrows the choice.
fn by_the_words_of_css(faces: &[Face], (weight, slant, width): Face) -> usize {
    use Slant::{Italic, Normal, Oblique};
    fn narrow<T: PartialEq>(left: &mut Vec<Face>, order: Vec<T>, value: fn(&Face) -> T) {
        let first = order
            .iter()
            .find(|&wanted| left.iter().any(|face| value(face) == *wanted));
        let first = first.expect("test: every value is in the order");
        left.retain(|face| value(face) == *first);
    }
    let mut left = faces.to_vec();
    let widths: Vec<u16> = if width <= 5 {
        (1..=width).rev().chain(width + 1..=9).collect()
    } else {
        (width..=9).chain((1..width).rev()).collect()
    };
    narrow(&mut left, widths, |face| face.2);
    let slants = match slant {
        Italic => vec![Italic, Oblique, Normal],
        Oblique => vec![Oblique, Italic, Normal],
        _ => vec![Normal, Oblique, Italic],
    };
    narrow(&mut left, slants, |face| face.1);
    let weights: Vec<u16> = match weight {
        400 => vec![400, 500, 300, 200, 100, 600, 700, 800, 900],
        500 => vec![500, 400, 300, 200, 100, 600, 700, 800, 900],
        ..400 => (1..=weight).rev().chain(weight..=1000).collect(),
        _ => (weight..=1000).chain((1..weight).rev()).collect(),
    };
    narrow(&mut left, weights, |face| face.0);
    let position = faces.iter().position(|face| *face == left[0]);
    position.expect("test: one of the faces")
}

#[test]
fn matching_follows_the_words_of_css() {
    let mut random = Random(0x0987_6543_1234_5678);
    for _ in 0..200 {
        let count = 1 + random.below(9);
        let faces: Vec<Face> = (0..count).map(|_| random.style()).collect();
        let fonts: Vec<FontBuilder> = faces
            .iter()
            .map(|&(weight, slant, width)| {
                let font = FontBuilder::new("F").weight(weight).width_class(width);
                match slant {
                    Slant::Italic => font.italic(),
                    Slant::Oblique => font.oblique(),
                    _ => font,
                }
            })
            .collect();
        let (ctx, _) = context();
        let set = FontSetBuilder::new().add_bytes(collection(&fonts).into());
        let view = pdf(set.build(&ctx).expect("test: not stopped"));
        for _ in 0..50 {
            let wanted = random.style();
            let request = FontRequest {
                weight: wanted.0,
                slant: wanted.1,
                stretch: Stretch::from_width_class(wanted.2),
                ..FontRequest::new("F")
            };
            let fonts = view.choose(&ctx, &request).expect("test: a font");
            let FontKey::Face(id) = fonts.primary() else {
                panic!("a face was expected");
            };
            let expected = by_the_words_of_css(&faces, wanted);
            assert_eq!(id.position(), expected, "{wanted:?} of {faces:?}");
        }
    }
}

/// Whether the shaper finds a glyph for everything in the text
fn shaper_shows(font: &ShaperFont, text: &str) -> bool {
    let mut buffer = Buffer::new();
    buffer.push_str(text);
    buffer.guess_segment_properties();
    shape(font, &mut buffer, ShapeOptions::default()).expect("test: shaping");
    buffer.glyph_infos().iter().all(|info| info.glyph_id != 0)
}

/// Whether a font with these characters is chosen for each of the texts, and
/// whether the shaper can show it
fn compare(chars: &str, texts: &[String]) -> Vec<(bool, bool)> {
    let bytes = FontBuilder::new("F").chars(chars, 500).build();
    let font = Font::new(bytes.clone(), 0).expect("test: a font");
    let shaper = ShaperFont::new(&font);
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_bytes(bytes.into());
    let view = pdf(set.build(&ctx).expect("test: not stopped"));
    let fonts = view.choose(&ctx, &FontRequest::new("F"));
    let fonts = fonts.expect("test: a font");
    let one = |text: &String| {
        let runs = view.font_runs(&ctx, &fonts, text, HanForms::Japanese, None);
        let runs = runs.expect("test: not stopped");
        let mut chosen = runs.iter().map(|run| (run.font, run.missing));
        let own = (fonts.primary(), false);
        (chosen.all(|run| run == own), shaper_shows(&shaper, text))
    };
    texts.iter().map(one).collect()
}

/// Each character alone. Controls are the exception: they are never painted, but
/// the shaper has no rule for them and must not get them.
#[test]
fn the_shaper_agrees_about_every_character() {
    let ignorable = |c| {
        // Default_Ignorable_Code_Point that `is_invisible` does not have: vowels
        // of old Khmer, unassigned specials, marks of musical notation
        matches!(c, '\u{17B4}'..='\u{17B5}' | '\u{FFF0}'..='\u{FFF8}' | '\u{1D173}'..='\u{1D17A}')
    };
    let blocks = [
        '\u{20}'..='\u{33FF}',
        '\u{F900}'..='\u{FFFF}',
        '\u{1D100}'..='\u{1D1FF}',
    ];
    let texts: Vec<String> = blocks
        .into_iter()
        .flatten()
        .filter(|&c| !c.is_control() && !ignorable(c))
        .map(String::from)
        .collect();
    for chars in [" A-", "\u{A0}\u{2010}", "e\u{301}", "é", "\u{1100}\u{1161}"] {
        for (text, (chosen, shown)) in texts.iter().zip(compare(chars, &texts)) {
            let code = text.escape_unicode();
            assert_eq!(chosen, shown, "{code} in a font with {chars:?}");
        }
    }
}

/// Whatever the composition of letters and marks: a chosen font can show them. A
/// text has one script here, because the shaper gets the scripts one by one.
#[test]
fn a_chosen_font_has_every_letter_and_mark() {
    let pools: Vec<Vec<char>> = [
        "aeqAOéèạậếÅ\u{300}\u{301}\u{303}\u{323}\u{308}\u{344}\u{30A}",
        "가각\u{1100}\u{1161}\u{11A8}",
        "かがき\u{3099}\u{301}",
        "\u{2126}Ωά\u{1F71}\u{301}\u{308}",
        "骨\u{F900}\u{8C48}",
        "\u{FB1D}\u{5D9}\u{5B4}",
        "\u{915}\u{93C}\u{958}\u{94D}",
    ]
    .iter()
    .map(|pool| pool.chars().collect())
    .collect();
    let mut random = Random(0x1234_5678_9ABC_DEF0);
    let mut both = 0;
    for round in 0..700 {
        let pool = &pools[round % pools.len()];
        let mut some = |count: usize| -> String {
            (0..count).map(|_| pool[random.below(pool.len())]).collect()
        };
        let chars = some(1 + round % 9);
        let texts: Vec<String> = (0..40).map(|i| some(1 + i % 4)).collect();
        for (text, (chosen, shown)) in texts.iter().zip(compare(&chars, &texts)) {
            let codes = (text.escape_unicode(), chars.escape_unicode());
            assert!(shown || !chosen, "{} in a font with {}", codes.0, codes.1);
            both += usize::from(chosen);
        }
    }
    assert!(both > 1000, "only {both} cases said anything");
}
