//! Reads the places of texts and filled shapes back from the SVG and PostScript files of FOP. It knows only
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

/// First the matrix, then the one around it
pub fn then(m: [f64; 6], around: [f64; 6]) -> [f64; 6] {
    let [a, b, c, d, e, f] = m;
    let [oa, ob, oc, od, ..] = around;
    let (x, y) = applied(around, (e, f));
    [
        a * oa + b * oc,
        a * ob + b * od,
        c * oa + d * oc,
        c * ob + d * od,
        x,
        y,
    ]
}

pub fn applied([a, b, c, d, e, f]: [f64; 6], (x, y): (f64, f64)) -> (f64, f64) {
    (a * x + c * y + e, b * x + d * y + f)
}

fn matrix(text: &str) -> [f64; 6] {
    let numbers = numbers(text);
    numbers.try_into().expect("test: six numbers")
}

pub const NONE: [f64; 6] = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];

/// A filled rectangle or path: its colour and the rectangle around it,
/// `[left, bottom, right, top]` with y upwards from the bottom of the page
#[derive(Debug, Clone)]
pub struct Filled {
    pub color: [f64; 3],
    pub bounds: [f64; 4],
}

impl Filled {
    pub fn new(color: [f64; 3], corners: impl IntoIterator<Item = (f64, f64)>) -> Self {
        let mut bounds = [f64::INFINITY, f64::INFINITY, -f64::INFINITY, -f64::INFINITY];
        for (x, y) in corners {
            let [left, bottom, right, top] = bounds;
            bounds = [left.min(x), bottom.min(y), right.max(x), top.max(y)];
        }
        Self { color, bounds }
    }
}

pub fn corners(x: f64, y: f64, width: f64, height: f64) -> [(f64, f64); 4] {
    let (right, other) = (x + width, y + height);
    [(x, y), (right, y), (right, other), (x, other)]
}

fn svg_height(svg: &str) -> f64 {
    let view = attribute(svg, "viewBox").expect("test: viewBox");
    numbers(view)[3]
}

/// Calls `each` with every element and the matrix from its coordinates to those of the
/// page. An element is what begins behind its `<`.
fn svg_elements<'s>(svg: &'s str, mut each: impl FnMut(&'s str, [f64; 6])) {
    // Those of the open groups
    let mut matrices = vec![NONE];
    for part in svg.split('<') {
        let around = *matrices.last().expect("test: groups");
        if part.starts_with("/g>") {
            matrices.pop();
        } else if part.starts_with("g ") || part.starts_with("g>") {
            let own = attribute(part, "transform").map_or(NONE, |transform| {
                let numbers = transform.strip_prefix("matrix(").expect("test: a matrix");
                matrix(numbers.trim_end_matches(')'))
            });
            matrices.push(then(own, around));
        } else {
            let start = part.as_ptr() as usize - svg.as_ptr() as usize;
            each(&svg[start..], around);
        }
    }
    assert_eq!(matrices, [NONE], "test: closed groups");
}

/// The texts of a page in the order of the file
pub fn svg_letters(svg: &str) -> Vec<Letter> {
    let height = svg_height(svg);
    let mut out = Vec::new();
    svg_elements(svg, |element, around| {
        if element.starts_with("text ") {
            let (element, _) = element.split_once("</text>").expect("test: </text>");
            let mut letters = text_letters(element);
            for letter in &mut letters {
                let (x, y) = applied(around, (letter.x, letter.y));
                (letter.x, letter.y) = (x, height - y);
            }
            out.extend(letters);
        }
    });
    out
}

fn hex_color(text: &str) -> Option<[f64; 3]> {
    let digits = text.strip_prefix('#')?;
    let part = |at: usize| {
        Some(f64::from(
            u8::from_str_radix(digits.get(at..at + 2)?, 16).ok()?,
        ))
    };
    Some([part(0)? / 255.0, part(2)? / 255.0, part(4)? / 255.0])
}

/// The filled rectangles and paths of a page in the order of the file, without glyphs
pub fn svg_filled(svg: &str) -> Vec<Filled> {
    let height = svg_height(svg);
    let mut out = Vec::new();
    svg_elements(svg, |element, around| {
        let (tag, _) = element.split_once('>').expect("test: tag");
        let points: Vec<(f64, f64)> = if tag.starts_with("rect ") {
            let [x, y, width, height] = ["x", "y", "width", "height"]
                .map(|name| number(attribute(tag, name).expect("test: a side")));
            corners(x, y, width, height).to_vec()
        } else if tag.starts_with("path ") {
            let data = attribute(tag, "d").expect("test: d");
            let points = data.split(|c: char| c.is_ascii_alphabetic());
            let points = points.map(|part| numbers(&part.replace(',', " ")));
            let points: Vec<f64> = points.flatten().collect();
            points.chunks(2).map(|point| (point[0], point[1])).collect()
        } else {
            return;
        };
        if let Some(color) = attribute(tag, "fill").and_then(hex_color) {
            let points = points.into_iter().map(|point| applied(around, point));
            out.push(Filled::new(color, points.map(|(x, y)| (x, height - y))));
        }
    });
    out
}

/// The letters of one element, with `y` downwards
fn text_letters(element: &str) -> Vec<Letter> {
    let mut out = Vec::new();
    let (tag, content) = element.split_once('>').expect("test: tag");
    let tag = format!(" {tag}");
    let y = number(attribute(&tag, "y").expect("test: y"));
    if attribute(&tag, "x").is_some() {
        add(&mut out, &tag, content, y);
    }
    for span in content.split("<tspan").skip(1) {
        let (tag, rest) = span.split_once('>').expect("test: tag");
        let (content, _) = rest.split_once("</tspan>").expect("test: </tspan>");
        add(&mut out, tag, content, y);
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
    pub filled: Vec<Filled>,
}

/// A font of the file: text and advance in thousandths for each code
type PsFont = HashMap<u8, (String, f64)>;

fn standard_font(name: &str) -> PsFont {
    let (base, encoding) = name
        .rsplit_once("-Fop")
        .map_or((name, ""), |(base, encoding)| (base, encoding));
    let widths = match base {
        // The minus sign, the only symbol of the corpus, is 549 wide in the AFM file. Every
        // other one is so wide that what follows is not in its place.
        "Symbol" => std::array::from_fn(|code| if code == 0x2D { 549.0 } else { 1e6 }),
        _ => std14::widths(base).unwrap_or_else(|| panic!("test: unknown font {name}")),
    };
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
    let mut color = [0.0; 3];
    let mut path = Vec::new();
    let mut matrices = vec![NONE];
    while !rest.is_empty() {
        if !rest.starts_with('(') {
            let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
            rest = after;
            let words: Vec<&str> = line.split(' ').collect();
            match words[..] {
                ["gsave", .., "concat"] => {
                    let numbers = line.split(['[', ']']).nth(1).expect("test: a matrix");
                    let around = *matrices.last().expect("test: a state");
                    matrices.push(then(matrix(numbers), around));
                }
                ["gsave", ..] => matrices.push(*matrices.last().expect("test: a state")),
                ["grestore"] => {
                    matrices.pop();
                }
                [x, y, "M"] if rest.starts_with(['(', '/']) => pen = (number(x), number(y)),
                [name, points, "FN"] => {
                    font = name[1..].to_string();
                    size = number(points);
                    let known = fonts.contains_key(&font);
                    if !known {
                        fonts.insert(font.clone(), standard_font(&font));
                    }
                }
                [r, g, b, "RGB"] => color = [r, g, b].map(number),
                [x, y, width, height, "frect"] => {
                    let around = *matrices.last().expect("test: a state");
                    let [x, y, width, height] = [x, y, width, height].map(number);
                    let corners = corners(x, y, width, height);
                    let corners = corners.map(|corner| applied(around, corner));
                    page.filled.push(Filled::new(color, corners));
                }
                // Shapes of an image are filled by the other rule.
                [.., rule @ ("eofill" | "fill")] => {
                    page.marks += usize::from(rule == "eofill" && is_mark(&path));
                    let around = *matrices.last().expect("test: a state");
                    let points = path.iter().map(|&point| applied(around, point));
                    page.filled.push(Filled::new(color, points));
                }
                ["NP", x, y, "M"] => path = vec![(number(x), number(y))],
                [x, y, "M" | "L"] | [x, y, "L", "CP"] => path.push((number(x), number(y))),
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
            let around = *matrices.last().expect("test: a state");
            let place = applied(around, (x, y));
            page.letters.push(Letter {
                text,
                x: place.0,
                y: place.1,
            });
            x += advance;
        }
    }
    page
}
