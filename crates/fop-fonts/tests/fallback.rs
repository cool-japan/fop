//! Which font shows a character that the fonts of the text lack

#[allow(dead_code)]
mod support;

use fop_context::Context;
use fop_fonts::{
    ChosenFonts, FontKey, FontPolicy, FontRequest, FontSetBuilder, FontSetView, HanForms,
    LanguageTag, Slant, StandardFonts,
};
use fop_types::font_metrics::StandardFont;
use support::build_font::{collection, FontBuilder};
use support::{context, events, pdf};

const HELVETICA: FontKey = FontKey::Standard(StandardFont::Helvetica);

fn view(ctx: &Context, fonts: &[FontBuilder]) -> FontSetView {
    let set = FontSetBuilder::new().add_bytes(collection(fonts).into());
    pdf(set.build(ctx).expect("test: not stopped"))
}

/// A short name: the position of a face, the name of a standard font, or "?"
fn name(font: FontKey, missing: bool) -> String {
    match font {
        _ if missing => "?".into(),
        FontKey::Standard(font) => font.name().into(),
        FontKey::Face(id) => id.position().to_string(),
    }
}

/// The parts of the text with their fonts
fn runs(
    view: &FontSetView,
    ctx: &Context,
    request: &FontRequest,
    text: &str,
) -> Vec<(String, String)> {
    let fonts = view.choose(ctx, request).expect("test: a font");
    runs_of(view, ctx, &fonts, text, None)
}

fn runs_of(
    view: &FontSetView,
    ctx: &Context,
    fonts: &ChosenFonts,
    text: &str,
    previous: Option<FontKey>,
) -> Vec<(String, String)> {
    let forms = HanForms::of(fonts.request().language.as_ref(), text);
    let runs = view.font_runs(ctx, fonts, text, forms, previous);
    let runs = runs.expect("test: not stopped");
    let mut end = 0;
    for run in &runs {
        assert_eq!(run.range.start, end, "the runs have no gaps");
        end = run.range.end;
    }
    assert_eq!(end, text.len());
    runs.into_iter()
        .map(|run| (text[run.range].to_owned(), name(run.font, run.missing)))
        .collect()
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    let own = |&(text, font): &(&str, &str)| (text.to_owned(), font.to_owned());
    expected.iter().map(own).collect()
}

fn with_language(families: &str, language: &str) -> FontRequest {
    FontRequest {
        language: LanguageTag::parse(language),
        ..FontRequest::new(families)
    }
}

/// All faces of the collection have the characters, as those of Noto Sans CJK do.
/// The order in the file is none that the result could come from by accident.
#[test]
fn the_language_decides_between_faces_with_equal_coverage() {
    let fonts: Vec<FontBuilder> = ["KR", "SC", "HK", "JP", "TC"]
        .iter()
        .map(|region| FontBuilder::new(&format!("Noto Sans CJK {region}")).chars("骨、あ한", 1000))
        .collect();
    let (ctx, _) = context();
    let view = view(&ctx, &fonts);
    for (language, text, face) in [
        ("ja", "骨", "3"),
        ("zh", "骨", "1"),
        ("zh-CN", "骨、", "1"),
        ("zh-Hans-HK", "骨", "1"),
        ("zh-Hant", "骨", "4"),
        ("zh-TW", "骨", "4"),
        ("zh-HK", "骨", "2"),
        ("ko", "骨", "0"),
        // Without a language, or with one that says nothing about Han
        ("", "骨", "3"),
        ("en", "骨、", "3"),
        ("", "骨한", "0"),
        ("", "骨あ한骨", "3"),
        // The language wins over the characters.
        ("zh", "骨あ", "1"),
    ] {
        let found = runs(&view, &ctx, &with_language("Helvetica", language), text);
        let expected = match text {
            // Hangul is always taken from a Korean font.
            "骨あ한骨" => pairs(&[("骨あ", "3"), ("한", "0"), ("骨", "3")]),
            _ => pairs(&[(text, face)]),
        };
        assert_eq!(found, expected, "{language} {text}");
    }
}

#[test]
fn a_font_with_serifs_gets_a_fallback_with_serifs() {
    let fonts = [
        FontBuilder::new("Noto Sans CJK JP").chars("骨", 1000),
        FontBuilder::new("Noto Serif CJK JP").chars("骨", 1000),
        FontBuilder::new("Noto Serif CJK JP")
            .chars("骨", 1000)
            .weight(700),
    ];
    let (ctx, _) = context();
    let view = view(&ctx, &fonts);
    let font = |request| runs(&view, &ctx, &request, "骨")[0].1.clone();
    assert_eq!(font(FontRequest::new("Helvetica")), "0");
    assert_eq!(font(FontRequest::new("Times")), "1");
    assert_eq!(font(FontRequest::new("Courier")), "0");
    let bold = FontRequest {
        weight: 700,
        ..FontRequest::new("Times")
    };
    assert_eq!(font(bold), "2");
}

#[test]
fn punctuation_stays_in_the_font_of_its_sentence() {
    let fonts = [
        FontBuilder::new("Noto Sans CJK JP").chars("東京、\u{3000}「」", 1000),
        FontBuilder::new("Aaa").chars("、「」", 1000),
        FontBuilder::new("Mine").chars("東京、", 1000),
    ];
    let (ctx, _) = context();
    let view = view(&ctx, &fonts);
    let mine = FontRequest::new("Helvetica, Mine");
    assert_eq!(
        runs(&view, &ctx, &mine, "\u{3000}「東京」、Tokyo 東京"),
        pairs(&[
            // Not in Mine: from the list for Japanese, also before any letter
            ("\u{3000}「", "0"),
            ("東京", "2"),
            ("」", "0"),
            // In the font of the request
            ("、", "2"),
            ("Tokyo ", "Helvetica"),
            ("東京", "2"),
        ])
    );
    // The text before has another font, which has the comma.
    let helvetica = FontRequest::new("Helvetica");
    let fonts = view.choose(&ctx, &helvetica).expect("test: a font");
    let before = view.set().faces().nth(1).map(|(id, _)| FontKey::Face(id));
    assert_eq!(
        runs_of(&view, &ctx, &fonts, "、", before),
        pairs(&[("、", "1")])
    );
    assert_eq!(
        runs_of(&view, &ctx, &fonts, "、", Some(HELVETICA)),
        pairs(&[("、", "0")])
    );
}

#[test]
fn a_letter_and_its_accents_have_one_font() {
    // Neither font can show "q" with a tilde but the last one.
    let fonts = [
        FontBuilder::new("First").chars("qe", 500),
        FontBuilder::new("Second").chars("\u{303}é", 500),
        FontBuilder::new("Third").chars("q\u{303}", 500),
    ];
    let (ctx, _) = context();
    let view = view(&ctx, &fonts);
    let request = FontRequest::new("First, Second");
    assert_eq!(
        runs(&view, &ctx, &request, "qq\u{303}q"),
        pairs(&[("q", "0"), ("q\u{303}", "2"), ("q", "0")])
    );
    // Shaping combines the two characters into é.
    assert_eq!(
        runs(&view, &ctx, &request, "e\u{301}"),
        pairs(&[("e\u{301}", "1")])
    );
}

#[test]
fn standard_fonts_come_before_other_ones() {
    let fonts = [FontBuilder::new("Aaa").chars("→α✓é\u{2010}Ω", 500)];
    let (ctx, sink) = context();
    let view = view(&ctx, &fonts);
    let request = FontRequest::new("Times");
    assert_eq!(
        runs(&view, &ctx, &request, "é→α\u{2010}✓"),
        pairs(&[
            ("é", "Times-Roman"),
            ("→α", "Symbol"),
            // Shown as the hyphen of the same font
            ("\u{2010}", "Times-Roman"),
            ("✓", "ZapfDingbats"),
        ])
    );
    // A joiner does not divide a word.
    assert_eq!(
        runs(&view, &ctx, &request, "α\u{200B}→"),
        pairs(&[("α\u{200B}→", "Symbol")])
    );
    // The font of the request comes first of all.
    let own = FontRequest::new("Aaa, Times");
    assert_eq!(
        runs(&view, &ctx, &own, "é→x"),
        pairs(&[("é→", "0"), ("x", "Times-Roman")])
    );
    assert_eq!(events(&sink, "code"), []);
}

#[test]
fn any_other_font_is_chosen_by_likeness() {
    let cyrillic = |name: &str| FontBuilder::new(name).chars("Ж", 600);
    let fonts = [
        cyrillic("Adobe Blank"),
        cyrillic("Aaa Forbidden").fs_type(2),
        cyrillic("Zzz").serifs(true),
        cyrillic("Mmm").serifs(false),
        cyrillic("Bbb").serifs(false),
        cyrillic("Ccc").serifs(false).weight(700),
        cyrillic("Ddd").serifs(false).italic(),
    ];
    let (ctx, _) = context();
    let view = view(&ctx, &fonts);
    let font = |families: &str, weight, slant| {
        let request = FontRequest {
            weight,
            slant,
            ..FontRequest::new(families)
        };
        runs(&view, &ctx, &request, "Ж")[0].1.clone()
    };
    assert_eq!(font("Helvetica", 400, Slant::Normal), "4");
    assert_eq!(font("Helvetica", 700, Slant::Normal), "5");
    assert_eq!(font("Helvetica", 400, Slant::Italic), "6");
    assert_eq!(font("Times", 700, Slant::Normal), "2");
}

/// CSS2, 15.3: what stands in for a font is of its kind. What does not say of which kind it is
/// comes after those that do.
#[test]
fn a_fallback_is_of_the_same_kind() {
    let hebrew = |name: &str| FontBuilder::new(name).chars("ש", 600);
    let fonts = [
        // Nothing is known about it.
        hebrew("Aaa"),
        hebrew("Bbb Mono").serifs(true),
        hebrew("Ccc").serifs(true),
        hebrew("Ddd").serifs(false),
        hebrew("Eee Mono").serifs(false),
    ];
    let (ctx, _) = context();
    let view = view(&ctx, &fonts);
    let font = |families: &str| {
        runs(&view, &ctx, &FontRequest::new(families), "ש")[0]
            .1
            .clone()
    };
    assert_eq!(font("Helvetica"), "3");
    assert_eq!(font("Times"), "2");
    assert_eq!(font("Courier"), "4");
}

/// The font that takes the place of a standard one in PDF/A comes first, and a word has one
/// font if that has all of it.
#[test]
fn words_have_one_font() {
    let latin = |name: &str| FontBuilder::new(name).chars("Łódźx", 600);
    let fonts = [
        latin("Aaa").serifs(false),
        latin("Liberation Sans").chars("Ελάδα", 600).serifs(false),
        latin("Liberation Mono"),
        FontBuilder::new("Liberation Serif").chars("Ł", 600),
    ];
    let (ctx, _) = context();
    let view = view(&ctx, &fonts);
    let runs = |families: &str, text: &str| runs(&view, &ctx, &FontRequest::new(families), text);
    assert_eq!(
        runs("Arial", "xx Łódź 5 ód"),
        pairs(&[("xx ", "Helvetica"), ("Łódź", "1"), (" 5 ód", "Helvetica")])
    );
    assert_eq!(runs("Courier", "Łódź"), pairs(&[("Łódź", "2")]));
    // Symbol has Greek letters, but none with an accent.
    assert_eq!(
        runs("Helvetica", "αβ Ελλάδα"),
        pairs(&[("αβ", "Symbol"), (" ", "Helvetica"), ("Ελλάδα", "1")])
    );
    // No font has all of this one: every letter comes from the best.
    assert_eq!(
        runs("Times", "Łóq"),
        pairs(&[("Ł", "3"), ("óq", "Times-Roman")])
    );
    // A font that the caller has chosen keeps its letters.
    assert_eq!(
        runs("Liberation Serif, Helvetica", "Łó"),
        pairs(&[("Ł", "3"), ("ó", "Helvetica")])
    );
}

/// Letters that Symbol does not have keep the weight and the slant of the text (7.9.7, 7.9.8).
#[test]
fn letters_beside_symbols_have_the_style_of_the_text() {
    let (ctx, _) = context();
    let view = view(&ctx, &[FontBuilder::new("Aaa")]);
    for (weight, slant, font) in [
        (400, Slant::Normal, "Helvetica"),
        (700, Slant::Normal, "Helvetica-Bold"),
        (400, Slant::Italic, "Helvetica-Oblique"),
        (700, Slant::Oblique, "Helvetica-BoldOblique"),
    ] {
        for family in ["Symbol", "ZapfDingbats"] {
            let request = FontRequest {
                weight,
                slant,
                ..FontRequest::new(family)
            };
            assert_eq!(runs(&view, &ctx, &request, "ab"), pairs(&[("ab", font)]));
        }
    }
}

#[test]
fn the_caller_can_set_fallbacks() {
    let fonts = [
        "Noto Sans CJK JP",
        "House Kanji",
        "House Hanzi",
        "House Greek",
    ]
    .map(|name| FontBuilder::new(name).chars("骨ἀ", 1000));
    let (ctx, _) = context();
    let set = FontSetBuilder::new()
        .add_bytes(collection(&fonts).into())
        .fallback(None, vec!["Nowhere".into(), "House Greek".into()])
        .fallback(Some("ja"), vec!["House Kanji".into()])
        .fallback(Some("zh-Hant"), vec!["House Hanzi".into()]);
    let view = pdf(set.build(&ctx).expect("test: not stopped"));
    let font = |language, text| {
        let request = with_language("Helvetica", language);
        runs(&view, &ctx, &request, text)[0].1.clone()
    };
    assert_eq!(font("ja", "骨"), "1");
    assert_eq!(font("", "骨"), "1");
    assert_eq!(font("zh-TW", "骨"), "2");
    assert_eq!(font("zh-CN", "骨"), "3");
    assert_eq!(font("el", "ἀ"), "3");
}

#[test]
fn a_symbol_font_is_only_used_when_asked_for() {
    let fonts = [FontBuilder::new("Pictures")
        .chars("\u{F041}\u{F0E9}", 800)
        .symbolic()];
    let (ctx, sink) = context();
    let view = view(&ctx, &fonts);
    // As in HarfBuzz, "A" is the picture at U+F041.
    let pictures = FontRequest::new("Pictures");
    assert_eq!(runs(&view, &ctx, &pictures, "A"), pairs(&[("A", "0")]));
    let missing = FontRequest::new("Helvetica");
    assert_eq!(runs(&view, &ctx, &missing, "Ж"), pairs(&[("Ж", "?")]));
    assert_eq!(
        events(&sink, "code"),
        [("fonts.glyph-missing", "U+0416".to_owned())]
    );
}

/// Fonts for emoji show them as pictures or in layers of colours, and what they have for an
/// outline is empty. A PDF file with such a font would show nothing, without any event.
#[test]
fn colours_are_no_outlines() {
    // A glyph of this width has no outline here.
    let emoji = FontBuilder::new("Emoji").char('A', 600).char('😀', 100);
    let show = |fonts: &[FontBuilder], need_embedding| {
        let (ctx, sink) = context();
        let set = FontSetBuilder::new().add_bytes(collection(fonts).into());
        let policy = FontPolicy {
            need_embedding,
            standard_fonts: StandardFonts::ByName,
        };
        let view = FontSetView::new(set.build(&ctx).expect("test: not stopped"), policy);
        let runs = runs(&view, &ctx, &FontRequest::new("Emoji"), "A😀");
        let missing = [("fonts.glyph-missing", "😀".to_owned())];
        let expected = if runs.len() > 1 && runs[1].1 == "?" {
            &missing[..]
        } else {
            &[]
        };
        assert_eq!(events(&sink, "character"), expected);
        runs
    };
    let (all, letter) = ([("A😀", "0")], [("A", "0"), ("😀", "?")]);
    for (table, in_pixels) in [
        (b"sbix", &all[..]),
        (b"CBDT", &all),
        (b"COLR", &all),
        // Nothing draws these pictures.
        (b"SVG ", &letter),
    ] {
        let emoji = emoji.clone().table(table, vec![0; 4]);
        let alone = std::slice::from_ref(&emoji);
        assert_eq!(show(alone, false), pairs(in_pixels), "{table:?}");
        assert_eq!(show(alone, true), pairs(&letter), "{table:?}");
        // Another font has an outline.
        let outlines = FontBuilder::new("Outlines").char('😀', 900);
        let expected = pairs(&[("A", "0"), ("😀", "1")]);
        assert_eq!(show(&[emoji, outlines], true), expected, "{table:?}");
    }
    // Without colours it is the font that wants the character to be blank.
    assert_eq!(show(&[emoji], true), pairs(&all));
}

#[test]
fn missing_characters_are_reported_once_and_then_summed_up() {
    let (ctx, sink) = context();
    let view = view(&ctx, &[FontBuilder::new("Test")]);
    let request = FontRequest::new("Helvetica, Test");
    let fonts = view.choose(&ctx, &request).expect("test: a font");
    let text = "aЖЖbЖ";
    assert_eq!(
        runs_of(&view, &ctx, &fonts, text, None),
        pairs(&[
            ("a", "Helvetica"),
            ("ЖЖ", "?"),
            ("b", "Helvetica"),
            ("Ж", "?")
        ])
    );
    let reported = sink.take();
    assert_eq!(reported.len(), 1);
    assert_eq!(
        reported[0].message,
        "no font has a glyph for \"Ж\" (U+0416) of text in \"Helvetica, Test\""
    );
    assert_eq!(reported[0].param("character"), Some("Ж"));
    assert_eq!(reported[0].param("families"), Some("Helvetica, Test"));

    // 32 Cyrillic letters, one of them reported already
    let alphabet: String = ('А'..='Я').collect();
    runs_of(&view, &ctx, &fonts, &alphabet, None);
    let reported = events(&sink, "subject");
    assert_eq!(reported.len(), 20);
    assert_eq!(reported[0].1, "U+0410 in Helvetica, Test");
    assert_eq!(reported[19].1, "other characters in Helvetica, Test");
    // Another request has events of its own.
    runs(&view, &ctx, &FontRequest::new("Times"), "Ж");
    let expected = ("fonts.glyph-missing", "U+0416 in Times".to_owned());
    assert_eq!(events(&sink, "subject"), [expected]);
}

#[test]
fn forms_of_han_characters() {
    let of = |text| HanForms::of(None, text);
    assert_eq!(of("骨"), HanForms::Japanese);
    assert_eq!(of("カルシウム 骨"), HanForms::Japanese);
    assert_eq!(of("漢字 한글"), HanForms::Korean);
    assert_eq!(of("骨 ㄍㄨˇ"), HanForms::TraditionalChinese);
    let tag = |tag| HanForms::of_language(&LanguageTag::parse(tag).expect("test: a tag"));
    assert_eq!(tag("jpn"), Some(HanForms::Japanese));
    assert_eq!(tag("zh-Hant-MO"), Some(HanForms::HongKongChinese));
    assert_eq!(tag("zh-SG"), Some(HanForms::SimplifiedChinese));
    assert_eq!(tag("de"), None);
}

/// Asking every font for each of the marks took half a minute, and the event had
/// megabytes.
#[test]
fn a_letter_with_very_many_marks() {
    let fonts = [
        FontBuilder::new("Aaa").chars("Ж\u{301}", 500),
        FontBuilder::new("Bbb").chars("Ж\u{301}\u{1DFA}", 500),
    ];
    let (ctx, sink) = context();
    let view = view(&ctx, &fonts);
    let request = FontRequest::new("Helvetica");
    let many = "\u{301}".repeat(100_000);
    // The last mark counts although it is far away.
    let text = format!("Ж{many}\u{1DFA}");
    assert_eq!(runs(&view, &ctx, &request, &text), pairs(&[(&text, "1")]));
    assert_eq!(events(&sink, "code"), []);

    let marks: String = ('\u{300}'..='\u{33F}').collect();
    let text = format!("Ж{marks}{many}");
    assert_eq!(runs(&view, &ctx, &request, &text), pairs(&[(&text, "?")]));
    let code = "U+0416 U+0300 U+0301 U+0302 U+0303 U+0304 U+0305 U+0306 ...";
    assert_eq!(
        events(&sink, "code"),
        [("fonts.glyph-missing", code.to_owned())]
    );
}

/// The font of a cluster is remembered, but not for text with other forms.
#[test]
fn clusters_are_remembered_by_language() {
    let fonts = ["JP", "SC"].map(|region| {
        FontBuilder::new(&format!("Noto Sans CJK {region}")).chars("骨\u{301}", 1000)
    });
    let (ctx, _) = context();
    let view = view(&ctx, &fonts);
    let request = FontRequest::new("Helvetica");
    let fonts = view.choose(&ctx, &request).expect("test: a font");
    for text in ["骨", "骨\u{301}"] {
        for _ in 0..2 {
            for (forms, face) in [(HanForms::Japanese, 0), (HanForms::SimplifiedChinese, 1)] {
                let runs = view.font_runs(&ctx, &fonts, text, forms, None);
                let runs = runs.expect("test: not stopped");
                assert_eq!(name(runs[0].font, runs[0].missing), face.to_string());
            }
        }
    }
}
