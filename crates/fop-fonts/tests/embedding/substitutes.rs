//! Fonts that take the place of the standard 14 in the output of pixels

use super::support::build_font::FontBuilder;
use super::support::context;
use fop_fonts::{standard_substitute, FontSetBuilder};
use fop_types::font_metrics::StandardFont;

/// The name of the font that draws `font`
fn substitute(fonts: &[FontBuilder], font: StandardFont) -> Option<String> {
    let (ctx, _) = context();
    let mut set = FontSetBuilder::new();
    for font in fonts {
        set = set.add_bytes(font.build().into());
    }
    let set = set.build(&ctx).expect("test: not stopped");
    let id = standard_substitute(&set, font)?;
    Some(set.record(id)?.full_names[0].to_string())
}

fn letters(name: &str, serifs: bool) -> FontBuilder {
    unmarked(name).serifs(serifs)
}

/// Does not say whether its letters have serifs.
fn unmarked(name: &str) -> FontBuilder {
    let letters: String = ('A'..='Z').chain('a'..='z').chain('0'..='9').collect();
    FontBuilder::new(name).chars(&letters, 500)
}

/// `isFixedPitch` in the table `post`
fn monospaced(font: FontBuilder) -> FontBuilder {
    let mut post = vec![0; 32];
    (post[1], post[15]) = (3, 1);
    font.table(b"post", post)
}

#[test]
fn a_font_with_the_same_widths_is_best() {
    // Permission to embed is not needed for pixels.
    let fonts = [
        letters("Other", false),
        FontBuilder::new("Liberation Sans")
            .char('a', 500)
            .fs_type(2),
    ];
    let found = substitute(&fonts, StandardFont::Helvetica);
    assert_eq!(found.as_deref(), Some("Liberation Sans"));
    // Windows and macOS
    let fonts = [
        letters("Other", false),
        letters("Arial", false).fs_type(2),
        letters("Times New Roman", true),
        letters("Times New Roman", true).weight(700),
        letters("Courier New", true),
    ];
    for (font, expected) in [
        (StandardFont::Helvetica, "Arial"),
        (StandardFont::TimesRoman, "Times New Roman"),
        (StandardFont::Courier, "Courier New"),
    ] {
        assert_eq!(substitute(&fonts, font).as_deref(), Some(expected));
    }
}

/// One that is not known to have the right letters is better than one that has the wrong ones.
#[test]
fn a_font_that_does_not_mention_serifs() {
    let (sans, serif) = (letters("Sans", false), letters("Serif", true));
    for (fonts, font, expected) in [
        ([unmarked("Other"), sans], StandardFont::Helvetica, "Sans"),
        (
            [serif.clone(), unmarked("Other")],
            StandardFont::Helvetica,
            "Other",
        ),
        (
            [unmarked("Other"), serif],
            StandardFont::TimesRoman,
            "Serif",
        ),
    ] {
        let found = substitute(&fonts, font);
        assert_eq!(found.as_deref(), Some(expected), "{font:?}");
    }
}

#[test]
fn otherwise_a_similar_font() {
    let fonts = [
        FontBuilder::new("Capitals").chars("ABC", 500),
        letters("Blank", false),
        letters("Serif", true),
        letters("Sans", false),
        letters("Sans Bold", false).weight(700),
        letters("Serif Italic", true).italic(),
        monospaced(letters("Mono", false)),
        FontBuilder::new("Signs").chars("✁✓✿❶➔", 500),
    ];
    for (font, expected) in [
        (StandardFont::Helvetica, Some("Sans")),
        (StandardFont::HelveticaBold, Some("Sans Bold")),
        (StandardFont::TimesRoman, Some("Serif")),
        (StandardFont::TimesItalic, Some("Serif Italic")),
        (StandardFont::Courier, Some("Mono")),
        (StandardFont::ZapfDingbats, Some("Signs")),
        (StandardFont::Symbol, None),
    ] {
        assert_eq!(substitute(&fonts, font).as_deref(), expected, "{font:?}");
    }
    // macOS has the fonts for symbols themselves.
    let symbols = |name: &str| FontBuilder::new(name).chars("αβΩ∑∞≤✁✓✿❶➔", 500);
    let named = ["Arial Unicode MS", "Zapf Dingbats", "Symbol"].map(symbols);
    for (font, expected) in [
        (StandardFont::ZapfDingbats, "Zapf Dingbats"),
        (StandardFont::Symbol, "Symbol"),
    ] {
        assert_eq!(substitute(&named, font).as_deref(), Some(expected));
    }
    // There is no font with a fixed pitch.
    let found = substitute(&fonts[..4], StandardFont::Courier);
    assert_eq!(found.as_deref(), Some("Serif"));
    assert_eq!(substitute(&fonts[..1], StandardFont::Helvetica), None);
}
