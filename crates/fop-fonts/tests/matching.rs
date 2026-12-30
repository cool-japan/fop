//! Which face is chosen for the font properties of a text

#[allow(dead_code)]
mod support;

use fop_fonts::{
    ChosenFonts, FontError, FontKey, FontPolicy, FontRequest, FontSetBuilder, FontSetView,
    FontSource, FontTriplet, GenericFamily, HanForms, LoadedFace, Slant, StandardFonts, Stretch,
};
use fop_types::font_metrics::StandardFont;
use support::build_font::{collection, FontBuilder};
use support::{context, events, pdf};

/// A session that several threads share holds these.
const _: () = {
    const fn shared<T: Send + Sync>() {}
    shared::<FontSetView>();
    shared::<ChosenFonts>();
    shared::<LoadedFace>();
};

fn request(families: &str, weight: u16, slant: Slant, stretch: u16) -> FontRequest {
    FontRequest {
        weight,
        slant,
        stretch: Stretch::from_width_class(stretch),
        ..FontRequest::new(families)
    }
}

/// Position of the chosen face, or `None` for a standard font
fn face(view: &FontSetView, request: &FontRequest) -> Option<usize> {
    let (ctx, _) = context();
    match view.choose(&ctx, request).expect("test: a font").primary() {
        FontKey::Face(id) => Some(id.position()),
        FontKey::Standard(_) => None,
    }
}

fn standard(view: &FontSetView, request: &FontRequest) -> StandardFont {
    let (ctx, _) = context();
    match view.choose(&ctx, request).expect("test: a font").primary() {
        FontKey::Standard(font) => font,
        FontKey::Face(id) => panic!("a standard font was expected, not {id:?}"),
    }
}

/// CSS Fonts Module Level 3, 5.2, step 4. The faces are listed as weight, slant
/// and width class; the expected one is their position.
#[test]
fn a_table_of_css_matching() {
    use Slant::{Backslant, Italic, Normal, Oblique};
    type Face = (u16, Slant, u16);
    let weights: &[Face] = &[
        (300, Normal, 5),
        (400, Normal, 5),
        (700, Normal, 5),
        (900, Normal, 5),
    ];
    let without_normal: &[Face] = &[(200, Normal, 5), (300, Normal, 5), (600, Normal, 5)];
    let only_500: &[Face] = &[(300, Normal, 5), (500, Normal, 5), (600, Normal, 5)];
    let widths: &[Face] = &[
        (400, Normal, 1),
        (400, Normal, 3),
        (400, Normal, 7),
        (400, Normal, 9),
    ];
    let mixed: &[Face] = &[
        (700, Normal, 5),
        (400, Italic, 5),
        (400, Oblique, 5),
        (900, Italic, 3),
    ];
    let cases: &[(&[Face], Face, usize)] = &[
        // "If the desired weight is less than 400, weights less than or equal to
        // the desired weight are checked in descending order"
        (weights, (100, Normal, 5), 0),
        (weights, (350, Normal, 5), 0),
        (without_normal, (250, Normal, 5), 0),
        // "If the desired weight is 400, 500 is checked first"
        (weights, (400, Normal, 5), 1),
        (only_500, (400, Normal, 5), 1),
        (without_normal, (400, Normal, 5), 1),
        // "If the desired weight is 500, 400 is checked first"
        (weights, (500, Normal, 5), 1),
        (without_normal, (500, Normal, 5), 1),
        // "If the desired weight is greater than 500, weights greater than ... in
        // ascending order followed by weights below"
        (weights, (600, Normal, 5), 2),
        (weights, (800, Normal, 5), 3),
        (weights, (1000, Normal, 5), 3),
        (without_normal, (700, Normal, 5), 2),
        // "narrower width values are checked first, then wider values" for normal
        // and condensed ones, the reverse for expanded ones
        (widths, (400, Normal, 5), 1),
        (widths, (400, Normal, 4), 1),
        (widths, (400, Normal, 2), 0),
        (widths, (400, Normal, 6), 2),
        (widths, (400, Normal, 8), 3),
        (&[(400, Normal, 7), (400, Normal, 9)], (400, Normal, 3), 0),
        (&[(400, Normal, 1), (400, Normal, 3)], (400, Normal, 9), 1),
        // "italic faces are checked first, then oblique, then normal faces"
        (mixed, (400, Italic, 5), 1),
        (mixed, (400, Oblique, 5), 2),
        (&mixed[..1], (400, Italic, 5), 0),
        (&[mixed[0], mixed[2]], (400, Italic, 5), 1),
        (&mixed[1..3], (400, Normal, 5), 1),
        // The width is more important than the slant, the slant than the weight.
        (mixed, (400, Normal, 3), 3),
        (mixed, (700, Italic, 5), 1),
        // Not in CSS: to the left is less wrong upright than to the right.
        (mixed, (400, Backslant, 5), 0),
    ];
    for (number, &(faces, (weight, slant, stretch), expected)) in cases.iter().enumerate() {
        let fonts: Vec<FontBuilder> = faces
            .iter()
            .map(|&(weight, slant, width)| {
                let font = FontBuilder::new("F").weight(weight).width_class(width);
                match slant {
                    Italic => font.italic(),
                    Oblique => font.oblique(),
                    Normal | Backslant => font,
                }
            })
            .collect();
        let (ctx, sink) = context();
        let set = FontSetBuilder::new().add_bytes(collection(&fonts).into());
        let view = pdf(set.build(&ctx).expect("test: not stopped"));
        assert_eq!(events(&sink, "face"), []);
        let found = face(&view, &request("F", weight, slant, stretch));
        assert_eq!(found, Some(expected), "case {number}");
    }
}

#[test]
fn a_japanese_name_finds_its_font() {
    let (ctx, sink) = context();
    let set = FontSetBuilder::new()
        .add_bytes(FontBuilder::new("Other").build().into())
        .add_bytes(
            FontBuilder::new("Test Mincho")
                .japanese_family("テスト明朝")
                .name(6, "TestMincho-Regular")
                .build()
                .into(),
        );
    let set = set.build(&ctx).expect("test: not stopped");
    let families: Vec<&str> = set.families().collect();
    assert_eq!(families, ["Other", "Test Mincho", "テスト明朝"]);
    let view = pdf(set);
    for name in [
        "テスト明朝",
        "'テスト明朝', serif",
        // The same in half-width katakana
        "ﾃｽﾄ明朝",
        "test  mincho",
        "TestMincho-Regular",
    ] {
        assert_eq!(face(&view, &FontRequest::new(name)), Some(1), "{name}");
    }
    assert_eq!(events(&sink, "families"), []);
}

#[test]
fn a_full_name_selects_one_face_whatever_the_style() {
    let (ctx, sink) = context();
    let regular = FontBuilder::new("Test");
    let bold = FontBuilder::new("Test").name(4, "Test Bold").weight(700);
    let set = FontSetBuilder::new().add_bytes(collection(&[regular, bold]).into());
    let view = pdf(set.build(&ctx).expect("test: not stopped"));
    let chosen = view.choose(&ctx, &FontRequest::new("Test Bold"));
    let FontKey::Face(id) = chosen.expect("test: a font").primary() else {
        panic!("a face was expected");
    };
    assert_eq!(id.position(), 1);
    // The name says that it is bold, so nothing is wrong.
    assert_eq!(events(&sink, "font"), []);
}

/// Added fonts come first, then the standard ones.
#[test]
fn standard_fonts_and_added_ones() {
    let (ctx, _) = context();
    let set = FontSetBuilder::new().add_bytes(FontBuilder::new("arial").build().into());
    let view = pdf(set.build(&ctx).expect("test: not stopped"));
    assert_eq!(face(&view, &FontRequest::new("Arial")), Some(0));
    for (families, weight, slant, expected) in [
        (
            "Helvetica",
            700,
            Slant::Italic,
            StandardFont::HelveticaBoldOblique,
        ),
        (
            "Times New Roman",
            400,
            Slant::Normal,
            StandardFont::TimesRoman,
        ),
        ("serif", 600, Slant::Normal, StandardFont::TimesBold),
        (
            "sans-serif",
            500,
            Slant::Oblique,
            StandardFont::HelveticaOblique,
        ),
        ("monospace", 400, Slant::Normal, StandardFont::Courier),
        (
            "Nowhere, Courier",
            400,
            Slant::Normal,
            StandardFont::Courier,
        ),
        ("", 400, Slant::Normal, StandardFont::Helvetica),
    ] {
        let request = request(families, weight, slant, 5);
        assert_eq!(standard(&view, &request), expected, "{families}");
    }
}

#[test]
fn unknown_families_and_styles_are_reported() {
    let (ctx, sink) = context();
    let set = FontSetBuilder::new().add_bytes(FontBuilder::new("Test").build().into());
    let view = pdf(set.build(&ctx).expect("test: not stopped"));
    let choose = |request| view.choose(&ctx, &request).expect("test: a font").primary();

    let found = choose(FontRequest::new("Nowhere Mono, Nothing"));
    assert_eq!(found, FontKey::Standard(StandardFont::Courier));
    let expected = ("fonts.family-not-found", "Nowhere Mono, Nothing".to_owned());
    assert_eq!(events(&sink, "families"), [expected]);

    choose(request("Test", 699, Slant::Normal, 5));
    choose(FontRequest::new("Nowhere, Test"));
    assert_eq!(events(&sink, "font"), []);
    choose(request("Test", 700, Slant::Normal, 5));
    choose(request("Test", 400, Slant::Italic, 5));
    choose(request("Helvetica", 100, Slant::Normal, 5));
    let substituted = |font: &str| ("fonts.style-substituted", font.to_owned());
    assert_eq!(
        events(&sink, "font"),
        [
            substituted("Test, weight 700, Normal"),
            substituted("Test, weight 400, Italic"),
            substituted("Helvetica, weight 100, Normal"),
        ]
    );
}

#[test]
fn aliases_and_generic_families_can_be_set() {
    let (ctx, _) = context();
    let set = FontSetBuilder::new()
        .add_bytes(FontBuilder::new("Brush").build().into())
        .add_bytes(FontBuilder::new("Text").build().into())
        .alias("Helvetica", "Corporate")
        .alias("Corporate", "TEXT")
        .alias("Times", "Nowhere")
        .alias("Round", "And Round")
        .alias("And Round", "Round")
        .generic(
            GenericFamily::Cursive,
            vec!["Nowhere".into(), "Brush".into()],
        );
    let view = pdf(set.build(&ctx).expect("test: not stopped"));
    assert_eq!(face(&view, &FontRequest::new("Helvetica")), Some(1));
    assert_eq!(face(&view, &FontRequest::new("cursive")), Some(0));
    let times = standard(&view, &FontRequest::new("Times"));
    assert_eq!(times, StandardFont::TimesRoman);
    // A circle ends.
    let round = standard(&view, &FontRequest::new("Round"));
    assert_eq!(round, StandardFont::Helvetica);
}

#[test]
fn a_mapped_face_has_the_name_and_style_of_the_caller() {
    let (ctx, sink) = context();
    let fonts = [FontBuilder::new("One"), FontBuilder::new("Two")];
    let source = FontSource::Memory(collection(&fonts).into());
    let triplet = |family: &str| FontTriplet {
        family: family.into(),
        weight: 700,
        slant: Slant::Italic,
    };
    let set = FontSetBuilder::new()
        .map_face(triplet("Mine"), source.clone(), 1)
        .map_face(triplet("Wrong"), source, 2);
    let set = set.build(&ctx).expect("test: not stopped");
    let faces: Vec<_> = set
        .faces()
        .map(|(_, f)| (f.index, f.weight, f.slant))
        .collect();
    assert_eq!(faces, [(1, 700, Slant::Italic)]);
    assert_eq!(set.families().collect::<Vec<_>>(), ["Mine"]);
    assert_eq!(
        events(&sink, "reason"),
        [(
            "fonts.unreadable",
            "the collection has no such face".to_owned()
        )]
    );
}

#[test]
fn a_font_that_may_not_be_embedded_is_not_measured_either() {
    let (ctx, sink) = context();
    let fonts = [
        FontBuilder::new("Secret").weight(700).fs_type(0x0002),
        FontBuilder::new("Secret"),
        FontBuilder::new("Closed").fs_type(0x0002),
    ];
    let set = FontSetBuilder::new().add_bytes(collection(&fonts).into());
    let set = set.build(&ctx).expect("test: not stopped");
    let view = pdf(set.clone());
    let bold = request("Secret", 700, Slant::Normal, 5);
    let choose = |view: &FontSetView, request| {
        let chosen = view.choose(&ctx, request).expect("test: a font");
        match chosen.primary() {
            FontKey::Face(id) => Some(id.position()),
            FontKey::Standard(_) => None,
        }
    };
    assert_eq!(choose(&view, &bold), Some(1));
    let closed = FontRequest::new("Closed, Times");
    assert_eq!(choose(&view, &closed), None);
    let forbidden: Vec<_> = events(&sink, "family")
        .into_iter()
        .filter(|(id, _)| *id == "fonts.embedding-forbidden")
        .map(|(_, family)| family)
        .collect();
    assert_eq!(forbidden, ["Secret", "Closed"]);

    // An image does not contain the font.
    let policy = FontPolicy {
        need_embedding: false,
        standard_fonts: StandardFonts::ByName,
    };
    let view = FontSetView::new(set, policy);
    assert_eq!(choose(&view, &bold), Some(0));
    assert_eq!(choose(&view, &closed), Some(2));
}

#[test]
fn an_output_with_all_fonts_needs_substitutes() {
    let (ctx, sink) = context();
    let policy = FontPolicy {
        need_embedding: true,
        standard_fonts: StandardFonts::MustEmbed,
    };
    let fonts = [
        FontBuilder::new("Liberation Sans"),
        FontBuilder::new("Liberation Sans").weight(700),
    ];
    let set = FontSetBuilder::new().add_bytes(collection(&fonts).into());
    let set = set.build(&ctx).expect("test: not stopped");
    let view = FontSetView::new(set, policy);
    let bold = request("Arial", 700, Slant::Normal, 5);
    assert_eq!(face(&view, &bold), Some(1));
    assert_eq!(face(&view, &FontRequest::new("Nowhere")), Some(0));

    // There is no slanted face, whether the family is known or not.
    for family in ["Arial", "Nowhere"] {
        let slanted = request(family, 700, Slant::Italic, 5);
        view.choose(&ctx, &slanted).expect("test: a font");
    }
    let mut substituted = events(&sink, "font");
    substituted.retain(|(id, _)| *id == "fonts.style-substituted");
    let expected = ["Arial", "Nowhere"].map(|family| {
        let font = format!("{family}, weight 700, Italic");
        ("fonts.style-substituted", font)
    });
    assert_eq!(substituted, expected);

    let error = view.choose(&ctx, &FontRequest::new("Times"));
    let Err(FontError::MustEmbed(message)) = error else {
        panic!("an error was expected: {error:?}");
    };
    assert_eq!(
        message,
        "the output must contain its fonts, but there is no font for \"Times\"; install one of \
         these: Liberation Serif, Nimbus Roman, Nimbus Roman No9 L, TeX Gyre Termes, Tinos"
    );
}

/// Windows and macOS have none of the free fonts with the widths of the standard ones, but
/// these.
#[test]
fn the_fonts_of_windows_and_macos_are_substitutes_too() {
    let (ctx, _) = context();
    let view = |fonts: &[FontBuilder]| {
        let set = fonts.iter().fold(FontSetBuilder::new(), |set, font| {
            set.add_bytes(font.build().into())
        });
        let policy = FontPolicy {
            need_embedding: true,
            standard_fonts: StandardFonts::MustEmbed,
        };
        FontSetView::new(set.build(&ctx).expect("test: not stopped"), policy)
    };
    let usual = view(&["Arial", "Times New Roman", "Courier New"].map(FontBuilder::new));
    for (family, expected) in [
        ("Helvetica", 0),
        ("sans-serif", 0),
        ("Nowhere", 0),
        ("Times", 1),
        ("serif", 1),
        ("Courier", 2),
        ("monospace", 2),
    ] {
        let found = face(&usual, &FontRequest::new(family));
        assert_eq!(found, Some(expected), "{family}");
    }
    // They have no letters for these.
    assert_eq!(usual.compatible(StandardFont::Symbol), None);
    assert_eq!(usual.compatible(StandardFont::ZapfDingbats), None);

    // A free font is better, in any order, so that nothing changes where there is one.
    let times = FontBuilder::new("Times New Roman");
    let free = FontBuilder::new("Tinos");
    let serif = FontRequest::new("serif");
    let first = view(&[free.clone(), times.clone()]);
    assert_eq!(face(&first, &serif), Some(0));
    let second = view(&[times.clone(), free]);
    assert_eq!(face(&second, &serif), Some(1));

    // The licence counts here as well.
    let error = view(&[times.fs_type(2)]).choose(&ctx, &serif);
    let Err(FontError::MustEmbed(message)) = error else {
        panic!("an error was expected: {error:?}");
    };
    assert!(message.contains("Liberation Serif"), "{message}");
}

#[test]
fn of_a_variable_font_only_the_default_is_used() {
    let (ctx, sink) = context();
    let font = FontBuilder::new("Variable").table(b"fvar", vec![0; 16]);
    let set = FontSetBuilder::new().add_bytes(font.build().into());
    let view = pdf(set.build(&ctx).expect("test: not stopped"));
    view.choose(&ctx, &FontRequest::new("Variable"))
        .expect("test: a font");
    let expected = ("fonts.variable-default-only", "Variable".to_owned());
    assert_eq!(events(&sink, "family"), [expected]);
}

/// The context remembers what it has reported, for each style of the text again.
#[test]
fn a_very_long_list_of_families_is_cut_in_messages() {
    let (ctx, sink) = context();
    let view = pdf(fop_fonts::FontSet::standard_only());
    let long = "Nowhere, ".repeat(10_000);
    // The last name still counts.
    let fonts = view.choose(&ctx, &FontRequest::new(&format!("{long}Mono")));
    let fonts = fonts.expect("test: a font");
    assert_eq!(fonts.primary(), FontKey::Standard(StandardFont::Courier));
    view.font_runs(&ctx, &fonts, "Ж", HanForms::Japanese, None)
        .expect("test: not stopped");
    let reported = events(&sink, "families");
    let shown = format!("{}...", &long[..200]);
    assert_eq!(
        reported,
        ["fonts.family-not-found", "fonts.glyph-missing"].map(|id| (id, shown.clone()))
    );
}
