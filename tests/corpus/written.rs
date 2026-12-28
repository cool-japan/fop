//! Reads the places of texts back from the SVG and PostScript files of FOP. It knows only
//! what these files contain.

use crate::support::std14;
use fop_types::font_metrics::win_ansi_code;
use std::collections::HashMap;

/// A character or a group of characters with one place. `y` counts from the bottom of
/// the page.
#[derive(Debug, Clone)]
pub struct Letter {
    pub text: String,
    pub x: f64,
    pub y: f64,
}

/// The value of an attribute of an element
fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let start = tag.find(&format!(" {name}=\""))? + name.len() + 3;
    tag[start..].split('"').next()
}

fn number(text: &str) -> f64 {
    text.parse()
        .unwrap_or_else(|_| panic!("not a number: {text:?}"))
}

fn numbers(text: &str) -> Vec<f64> {
    text.split_whitespace().map(number).collect()
}

/// The texts of a page in the order of the file
pub fn svg_letters(svg: &str) -> Vec<Letter> {
    let view = attribute(svg, "viewBox").expect("test: viewBox");
    let height = numbers(view)[3];
    let mut out = Vec::new();
    for element in svg.split("<text ").skip(1) {
        let (element, _) = element.split_once("</text>").expect("test: </text>");
        let (tag, content) = element.split_once('>').expect("test: tag");
        let tag = format!(" {tag}");
        let y = height - number(attribute(&tag, "y").expect("test: y"));
        if attribute(&tag, "x").is_some() {
            add(&mut out, &tag, content, y);
        }
        for span in content.split("<tspan").skip(1) {
            let (tag, rest) = span.split_once('>').expect("test: tag");
            let (content, _) = rest.split_once("</tspan>").expect("test: </tspan>");
            add(&mut out, tag, content, y);
        }
    }
    out
}

fn add(out: &mut Vec<Letter>, tag: &str, content: &str, y: f64) {
    let text = ["lt <", "gt >", "quot \"", "apos '", "amp &"].iter().fold(
        content.to_string(),
        |text, pair| {
            let (name, c) = pair.split_once(' ').expect("test: pair");
            text.replace(&format!("&{name};"), c)
        },
    );
    let places = numbers(attribute(tag, "x").expect("test: x"));
    if let [x] = places[..] {
        out.push(Letter { text, x, y });
        return;
    }
    assert_eq!(text.chars().count(), places.len(), "{text:?} {places:?}");
    for (c, x) in text.chars().zip(places) {
        let text = c.to_string();
        out.push(Letter { text, x, y });
    }
}

/// A page of a PostScript file
#[derive(Debug, Default)]
pub struct PsPage {
    pub letters: Vec<Letter>,
    /// Frames in place of characters
    pub marks: usize,
    /// Letters of the standard fonts that layout had no width for
    pub fitted: usize,
}

/// A font of the file: text and advance in thousandths for each code
type PsFont = HashMap<u8, (String, f64)>;

fn standard_font(name: &str) -> PsFont {
    let (base, encoding) = name
        .rsplit_once("-Fop")
        .map_or((name, ""), |(base, encoding)| (base, encoding));
    let widths = std14::widths(base).unwrap_or_else(|| panic!("test: unknown font {name}"));
    let characters: HashMap<u8, char> = ('\0'..='\u{FFFF}')
        .filter_map(|c| Some((win_ansi_code(c)?, c)))
        .filter(|(_, c)| !matches!(c, '\u{A0}' | '\u{AD}'))
        .collect();
    let is_win_ansi = encoding == "WinAnsi";
    let text = |code| characters.get(&code).filter(|_| is_win_ansi);
    (0..=u8::MAX)
        .map(|code| {
            let text = text(code).map_or_else(String::new, char::to_string);
            (code, (text, widths[usize::from(code)]))
        })
        .collect()
}

/// The fonts of type 3 in the file by their names
fn embedded_fonts(ps: &str) -> HashMap<String, PsFont> {
    let mut fonts = HashMap::new();
    for resource in ps.split("%%BeginResource: font ").skip(1) {
        let (program, _) = resource.split_once("%%EndResource").expect("test: end");
        let mut lines = program.lines();
        let name = lines.next().expect("test: name").to_string();
        let units = lines.next().expect("test: first line").split(' ').nth(1);
        let units = number(units.expect("test: units"));
        let names: Vec<&str> = lines
            .map_while(|line| line.strip_prefix('/'))
            .take_while(|line| !line.contains(' '))
            .collect();
        let font = (0..=u8::MAX).zip(names).map(|(code, name)| {
            let start = format!("\n/{name} {{ ");
            let start = program.find(&start).expect("test: procedure") + start.len();
            let advance = program[start..].split(' ').next().expect("test: advance");
            (code, (text_of(name), number(advance) / units * 1000.0))
        });
        fonts.insert(name, font.collect());
    }
    fonts
}

/// Adobe Glyph List Specification, section 2, as far as FOP uses it
fn text_of(name: &str) -> String {
    let name = name.split('.').next().unwrap_or_default();
    let Some(digits) = name.strip_prefix("uni") else {
        return String::new();
    };
    let characters = digits.as_bytes().chunks(4).map(|digits| {
        let digits = std::str::from_utf8(digits).expect("test: ASCII");
        let code = u32::from_str_radix(digits, 16).expect("test: digits");
        char::from_u32(code).expect("test: character")
    });
    characters.collect()
}

/// The bytes of a string at the start of `text`, and what comes after it
fn literal(text: &str) -> (Vec<u8>, &str) {
    let bytes = text.as_bytes();
    assert_eq!(bytes[0], b'(');
    let (mut out, mut at) = (Vec::new(), 1);
    loop {
        match bytes[at] {
            b')' => return (out, &text[at + 1..]),
            b'\\' if bytes[at + 1] == b'\n' => at += 2,
            b'\\' if bytes[at + 1].is_ascii_digit() => {
                let code = u8::from_str_radix(&text[at + 1..at + 4], 8);
                out.push(code.expect("test: octal"));
                at += 4;
            }
            b'\\' => {
                out.push(bytes[at + 1]);
                at += 2;
            }
            byte => {
                out.push(byte);
                at += 1;
            }
        }
    }
}

/// The texts of all pages in the order of painting
pub fn ps_pages(ps: &str) -> Vec<PsPage> {
    let mut fonts = embedded_fonts(ps);
    ps.split("%%EndPageSetup\n")
        .skip(1)
        .map(|page| {
            ps_page(
                page.split("%%PageTrailer").next().unwrap_or(page),
                &mut fonts,
            )
        })
        .collect()
}

/// Whether a path is the frame in place of a character: 0.7 em high and with lines of
/// 0.04 em
fn is_mark(corners: &[(f64, f64)]) -> bool {
    let [(left, top), .., (_, bottom)] = corners else {
        return false;
    };
    if corners.len() != 8 {
        return false;
    }
    // The last corner is one of the inner rectangle: half a line above the lower edge as
    // the first one is above the upper edge.
    let line = corners[4].0 - left;
    ((top - bottom) / line - 17.5).abs() < 0.1
}

fn ps_page(mut rest: &str, fonts: &mut HashMap<String, PsFont>) -> PsPage {
    let mut page = PsPage::default();
    let (mut font, mut size) = (String::new(), 0.0);
    let mut pen = (0.0, 0.0);
    let mut corners = Vec::new();
    while !rest.is_empty() {
        if !rest.starts_with('(') {
            let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
            rest = after;
            let words: Vec<&str> = line.split(' ').collect();
            match words[..] {
                [x, y, "M"] if rest.starts_with(['(', '/']) => pen = (number(x), number(y)),
                [name, points, "FN"] => {
                    font = name[1..].to_string();
                    size = number(points);
                    let known = fonts.contains_key(&font);
                    if !known {
                        fonts.insert(font.clone(), standard_font(&font));
                    }
                }
                [.., "eofill"] => page.marks += usize::from(is_mark(&corners)),
                ["NP", x, y, "M"] => corners = vec![(number(x), number(y))],
                [x, y, "M" | "L"] => corners.push((number(x), number(y))),
                _ => {}
            }
            continue;
        }
        let (codes, after) = literal(rest);
        let glyphs: Vec<_> = codes
            .iter()
            .map(|code| fonts[&font][code].clone())
            .collect();
        let after = after.trim_start();
        let (advances, after) = if let Some(after) = after.strip_prefix("SH\n") {
            let widths = glyphs.iter().map(|(_, width)| width / 1000.0 * size);
            (widths.collect::<Vec<f64>>(), after)
        } else if let Some(after) = after.strip_prefix('[') {
            let (list, after) = after.split_once("] xshow\n").expect("test: xshow");
            (numbers(list), after)
        } else {
            let (width, after) = after.split_once(" SQ\n").expect("test: an operator");
            page.fitted += 1;
            (vec![number(width)], after)
        };
        rest = after;
        assert_eq!(glyphs.len(), advances.len());
        let (mut x, y) = pen;
        for ((text, _), advance) in glyphs.into_iter().zip(advances) {
            page.letters.push(Letter { text, x, y });
            x += advance;
        }
    }
    page
}
