//! A PDF as the reader sees it: words with positions, links and bookmarks.
//!
//! Positions here are measured from the top left corner of the media box, in
//! points, because that is how expectations are derived from XSL-FO.

use super::content::{interpret_page, Glyph, Painted, TextRun};
use super::object::{Dict, Document, Object, PageObject, Result};

/// Horizontal gap, in units of the font size, that separates two words. The
/// narrowest space of the standard text fonts is 0.25 em.
const WORD_GAP: f64 = 0.15;

/// `[left, top, right, bottom]`, y growing downwards.
pub type Area = [f64; 4];

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub text: String,
    /// Left and right end of the advance widths.
    pub x0: f64,
    pub x1: f64,
    /// Distance of the baseline from the top of the page.
    pub baseline: f64,
    pub size: f64,
    pub font: String,
    pub fill: [f64; 3],
    pub visible: bool,
    /// Approximate ink box, used to detect overprinting.
    pub ink: Area,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Uri(String),
    /// Page index and distance of the destination from the top of that page.
    Page(usize, Option<f64>),
    /// A destination that leads nowhere, such as an undefined name.
    Dead(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub area: Area,
    pub target: Target,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bookmark {
    pub level: usize,
    pub title: String,
    pub target: Option<Target>,
}

/// A horizontal or vertical rule, however it was painted.
#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub horizontal: bool,
    /// Centre line: y of a horizontal rule, x of a vertical one.
    pub at: f64,
    pub from: f64,
    pub to: f64,
    pub width: f64,
    pub colour: [f64; 3],
}

#[derive(Debug, Clone)]
pub struct Page {
    pub width: f64,
    pub height: f64,
    /// Words in painting order.
    pub words: Vec<Word>,
    pub links: Vec<Link>,
    /// Filled rectangles with their colour.
    pub fills: Vec<([f64; 3], Area)>,
    pub rules: Vec<Rule>,
    pub images: Vec<Area>,
}

#[derive(Debug, Clone)]
pub struct Probe {
    pub pages: Vec<Page>,
    pub outline: Vec<Bookmark>,
}

impl Probe {
    pub fn load(pdf: &[u8]) -> Result<Self> {
        let document = Document::load(pdf)?;
        let page_objects = document.pages()?;
        let mut pages = Vec::new();
        for (index, page) in page_objects.iter().enumerate() {
            pages.push(
                probe_page(&document, &page_objects, index, page)
                    .map_err(|e| format!("page {}: {e}", index + 1))?,
            );
        }
        let outline = read_outline(&document, &page_objects)?;
        Ok(Self { pages, outline })
    }
}

fn probe_page(
    document: &Document,
    pages: &[PageObject],
    index: usize,
    page: &PageObject,
) -> Result<Page> {
    let [left, bottom, right, top] = page.media_box;
    let area = |[x, y, w, h]: [f64; 4]| [x - left, top - y - h, x + w - left, top - y];
    let mut result = Page {
        width: right - left,
        height: top - bottom,
        words: Vec::new(),
        links: read_links(document, pages, page)?,
        fills: Vec::new(),
        rules: Vec::new(),
        images: Vec::new(),
    };
    let mut runs: Vec<TextRun> = Vec::new();
    for item in interpret_page(document, index, page)? {
        match item {
            Painted::Text(run) => runs.push(run),
            Painted::Rect { fill, rect, opaque } => {
                if opaque {
                    cover(&mut runs, rect);
                }
                let area = area(rect);
                result.fills.push((fill, area));
                result.rules.extend(thin_rule(fill, area));
            }
            Painted::Shape { fill, rect, side } => {
                let side = side.and_then(|_| thin_rule(fill, area(rect)));
                result.rules.extend(side);
            }
            Painted::Line {
                stroke,
                from,
                to,
                width,
            } => result.rules.extend(stroked_rule(
                stroke,
                (from.0 - left, top - from.1),
                (to.0 - left, top - to.1),
                width,
            )),
            Painted::Image { rect, .. } => result.images.push(area(rect)),
        }
    }
    result.words = words(&runs, left, top);
    Ok(result)
}

/// Text below a later opaque rectangle cannot be seen, for example when a
/// background is painted after the text it belongs to.
fn cover(runs: &mut [TextRun], [x, y, w, h]: [f64; 4]) {
    for run in runs {
        let (dx, dy) = run.direction;
        for glyph in &mut run.glyphs {
            let middle = (
                (glyph.start.0 + glyph.end.0) / 2.0,
                (glyph.start.1 + glyph.end.1) / 2.0,
            );
            // Both the foot and the middle of the letter, so that an underline
            // or a line through the text does not count.
            glyph.hidden |= [0.05, 0.5].iter().all(|rise| {
                let rise = rise * run.size;
                (x..=x + w).contains(&(middle.0 - dy * rise))
                    && (y..=y + h).contains(&(middle.1 + dx * rise))
            });
        }
    }
}

/// A filled rectangle no thicker than 6pt can be a border or a leader rule.
fn thin_rule(colour: [f64; 3], [x0, y0, x1, y1]: Area) -> Option<Rule> {
    let (w, h) = (x1 - x0, y1 - y0);
    if w.min(h) > 6.0 {
        return None;
    }
    let horizontal = w >= h;
    Some(if horizontal {
        Rule {
            horizontal,
            at: (y0 + y1) / 2.0,
            from: x0,
            to: x1,
            width: h,
            colour,
        }
    } else {
        Rule {
            horizontal,
            at: (x0 + x1) / 2.0,
            from: y0,
            to: y1,
            width: w,
            colour,
        }
    })
}

fn stroked_rule(colour: [f64; 3], a: (f64, f64), b: (f64, f64), width: f64) -> Option<Rule> {
    let near = |p: f64, q: f64| (p - q).abs() < 0.01;
    let horizontal = near(a.1, b.1);
    if !horizontal && !near(a.0, b.0) {
        return None;
    }
    let (at, p, q) = if horizontal {
        (a.1, a.0, b.0)
    } else {
        (a.0, a.1, b.1)
    };
    Some(Rule {
        horizontal,
        at,
        from: p.min(q),
        to: p.max(q),
        width,
        colour,
    })
}

/// Group glyphs into words. A word ends at white space, at a gap wider than
/// [`WORD_GAP`], when the baseline changes, or when the pen jumps backwards.
/// Three or more dots in a row are a word of their own, because a dot leader
/// touches the text around it.
fn words(runs: &[TextRun], left: f64, top: f64) -> Vec<Word> {
    let mut words: Vec<Vec<(&TextRun, &Glyph)>> = Vec::new();
    let mut previous: Option<(&TextRun, &Glyph)> = None;
    for run in runs {
        for glyph in &run.glyphs {
            if glyph.text.chars().all(char::is_whitespace) {
                previous = None;
                continue;
            }
            let joins = previous.is_some_and(|p| continues(p, (run, glyph)));
            match words.last_mut() {
                Some(word) if joins => word.push((run, glyph)),
                _ => words.push(vec![(run, glyph)]),
            }
            previous = Some((run, glyph));
        }
    }
    words
        .iter()
        .flat_map(|word| split_leaders(word))
        .map(|glyphs| build_word(glyphs, left, top))
        .collect()
}

fn continues((run_a, a): (&TextRun, &Glyph), (run_b, b): (&TextRun, &Glyph)) -> bool {
    let (dx, dy) = run_b.direction;
    let (gx, gy) = (b.start.0 - a.end.0, b.start.1 - a.end.1);
    let along = gx * dx + gy * dy - a.spacing;
    let across = gy * dx - gx * dy;
    let em = run_a.size.min(run_b.size);
    let turn = (run_a.direction.0 - dx).abs() + (run_a.direction.1 - dy).abs();
    turn < 1e-3 && across.abs() < 0.01 * em && along.abs() < WORD_GAP * em
}

fn split_leaders<'a, 'b>(
    word: &'b [(&'a TextRun, &'a Glyph)],
) -> Vec<&'b [(&'a TextRun, &'a Glyph)]> {
    // Alternating stretches of dots and other glyphs; short dot stretches stay
    // with their neighbours.
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < word.len() {
        let dots = word[i..].iter().take_while(|(_, g)| g.text == ".").count();
        if dots >= 3 {
            if start < i {
                parts.push(&word[start..i]);
            }
            parts.push(&word[i..i + dots]);
            start = i + dots;
        }
        i += dots.max(1);
    }
    if start < word.len() {
        parts.push(&word[start..]);
    }
    parts
}

/// `glyphs` is not empty; font, size and colour are those of the first glyph.
fn build_word(glyphs: &[(&TextRun, &Glyph)], left: f64, top: f64) -> Word {
    let (first_run, first) = glyphs[0];
    let mut ink: Option<Area> = None;
    let mut ends: Option<(f64, f64)> = None;
    for (run, glyph) in glyphs {
        let (dx, dy) = run.direction;
        for (x, y) in [glyph.start, glyph.end] {
            let x = x - left;
            ends = Some(ends.map_or((x, x), |(a, b)| (a.min(x), b.max(x))));
            // Ink box: 0.65 em above and 0.1 em below the baseline.
            for rise in [0.65 * run.size, -0.1 * run.size] {
                let (x, y) = (x - dy * rise, top - y - dx * rise);
                let point = [x, y, x, y];
                ink = Some(ink.map_or(point, |area| union(area, point)));
            }
        }
    }
    let (x0, x1) = ends.unwrap_or_default();
    Word {
        text: glyphs.iter().map(|(_, g)| g.text.as_str()).collect(),
        x0,
        x1,
        baseline: top - first.start.1,
        size: first_run.size,
        font: first_run.font.clone(),
        fill: first_run.fill,
        visible: glyphs
            .iter()
            .all(|(run, glyph)| run.visible && !glyph.hidden),
        ink: ink.unwrap_or_default(),
    }
}

/// Differences between two PDF files as a reader sees them, empty if there are
/// none. This is the oracle for comparing two pipelines: it covers every page,
/// every position and every style, unlike `AreaTree::diff` (finding stream-v04).
pub fn differences(a: &Probe, b: &Probe, tolerance: f64) -> Vec<String> {
    let mut found = Vec::new();
    if a.pages.len() != b.pages.len() {
        found.push(format!("{} pages, {} pages", a.pages.len(), b.pages.len()));
    }
    let near = |p: f64, q: f64| (p - q).abs() <= tolerance;
    let near_area = |p: &Area, q: &Area| p.iter().zip(q).all(|(p, q)| near(*p, *q));
    let near_colour =
        |p: &[f64; 3], q: &[f64; 3]| p.iter().zip(q).all(|(p, q)| (p - q).abs() < 0.003);
    for (index, (p, q)) in a.pages.iter().zip(&b.pages).enumerate() {
        let page = index + 1;
        if !near(p.width, q.width) || !near(p.height, q.height) {
            found.push(format!(
                "page {page}: {}x{}, {}x{}",
                p.width, p.height, q.width, q.height
            ));
        }
        compare_lists(
            &mut found,
            &format!("page {page}, word"),
            &reading_order(&p.words),
            &reading_order(&q.words),
            |v, w| {
                v.text == w.text
                    && near(v.x0, w.x0)
                    && near(v.x1, w.x1)
                    && near(v.baseline, w.baseline)
                    && (v.size - w.size).abs() < 0.01
                    && v.font == w.font
                    && near_colour(&v.fill, &w.fill)
                    && v.visible == w.visible
            },
        );
        compare_lists(
            &mut found,
            &format!("page {page}, fill"),
            &p.fills,
            &q.fills,
            |v, w| near_colour(&v.0, &w.0) && near_area(&v.1, &w.1),
        );
        compare_lists(
            &mut found,
            &format!("page {page}, rule"),
            &p.rules,
            &q.rules,
            |v, w| {
                v.horizontal == w.horizontal
                    && near(v.at, w.at)
                    && near(v.from, w.from)
                    && near(v.to, w.to)
                    && near(v.width, w.width)
                    && near_colour(&v.colour, &w.colour)
            },
        );
        compare_lists(
            &mut found,
            &format!("page {page}, image"),
            &p.images,
            &q.images,
            near_area,
        );
        compare_lists(
            &mut found,
            &format!("page {page}, link"),
            &p.links,
            &q.links,
            |v, w| near_area(&v.area, &w.area) && v.target == w.target,
        );
    }
    compare_lists(
        &mut found,
        "bookmark",
        &a.outline,
        &b.outline,
        PartialEq::eq,
    );
    found
}

/// Report a different length and the first pair that differs.
fn compare_lists<T: std::fmt::Debug>(
    found: &mut Vec<String>,
    what: &str,
    a: &[T],
    b: &[T],
    same: impl Fn(&T, &T) -> bool,
) {
    if a.len() != b.len() {
        found.push(format!("{what}: {} and {} of them", a.len(), b.len()));
    }
    if let Some(at) = a.iter().zip(b).position(|(v, w)| !same(v, w)) {
        found.push(format!("{what} {}: {:?} and {:?}", at + 1, a[at], b[at]));
    }
}

/// The smallest area that contains both.
pub fn union(a: Area, b: Area) -> Area {
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

/// Words sorted into visual lines: top to bottom, then left to right. Words
/// whose baselines differ by less than half a point share a line.
pub fn reading_order(words: &[Word]) -> Vec<&Word> {
    let mut sorted: Vec<&Word> = words.iter().collect();
    sorted.sort_by(|a, b| a.baseline.total_cmp(&b.baseline));
    let mut lines: Vec<Vec<&Word>> = Vec::new();
    for word in sorted {
        match lines.last_mut() {
            Some(line) if word.baseline - line[0].baseline < 0.5 => line.push(word),
            _ => lines.push(vec![word]),
        }
    }
    for line in &mut lines {
        line.sort_by(|a, b| a.x0.total_cmp(&b.x0));
    }
    lines.concat()
}

/// Pairs of visible words whose ink boxes share more than a tenth of the
/// smaller box.
pub fn overprinted(words: &[Word]) -> Vec<(&Word, &Word)> {
    let size = |a: Area| (a[2] - a[0]).max(0.0) * (a[3] - a[1]).max(0.0);
    let mut pairs = Vec::new();
    let mut sorted: Vec<&Word> = words.iter().filter(|w| w.visible).collect();
    sorted.sort_by(|a, b| a.ink[1].total_cmp(&b.ink[1]));
    for (i, a) in sorted.iter().enumerate() {
        for b in &sorted[i + 1..] {
            if b.ink[1] >= a.ink[3] {
                break;
            }
            let common = [
                a.ink[0].max(b.ink[0]),
                a.ink[1].max(b.ink[1]),
                a.ink[2].min(b.ink[2]),
                a.ink[3].min(b.ink[3]),
            ];
            if size(common) > 0.1 * size(a.ink).min(size(b.ink)) {
                pairs.push((*a, *b));
            }
        }
    }
    pairs
}

// ---------------------------------------------------------------------------
// Navigation
// ---------------------------------------------------------------------------

fn read_links(document: &Document, pages: &[PageObject], page: &PageObject) -> Result<Vec<Link>> {
    let [left, _, _, top] = page.media_box;
    let annotations = document
        .get(&page.dict, "Annots")
        .and_then(Object::as_array)
        .unwrap_or_default();
    let mut links = Vec::new();
    for annotation in annotations {
        let dict = document
            .resolve(annotation)
            .as_dict()
            .ok_or("annotation is not a dictionary")?;
        if document.get(dict, "Subtype").and_then(Object::as_name) != Some("Link") {
            continue;
        }
        let rect = dict
            .get("Rect")
            .and_then(|r| document.numbers(r))
            .ok_or("link without /Rect")?;
        let [x0, y0, x1, y1] = rect[..] else {
            return Err(format!("malformed link /Rect {rect:?}"));
        };
        links.push(Link {
            area: [
                x0.min(x1) - left,
                top - y0.max(y1),
                x0.max(x1) - left,
                top - y0.min(y1),
            ],
            target: read_target(document, pages, dict)?
                .unwrap_or_else(|| Target::Dead("no action".into())),
        });
    }
    Ok(links)
}

/// The `/Dest` or `/A` entry of an annotation or outline item.
fn read_target(document: &Document, pages: &[PageObject], dict: &Dict) -> Result<Option<Target>> {
    if let Some(destination) = document.get(dict, "Dest") {
        return Ok(Some(resolve_destination(document, pages, destination)));
    }
    let Some(action) = document.get_dict(dict, "A") else {
        return Ok(None);
    };
    match document.get(action, "S").and_then(Object::as_name) {
        Some("URI") => {
            let uri = document
                .get(action, "URI")
                .and_then(Object::as_string)
                .ok_or("URI action without /URI")?;
            Ok(Some(Target::Uri(String::from_utf8_lossy(uri).into_owned())))
        }
        Some("GoTo") => {
            let destination = document.get(action, "D").ok_or("GoTo action without /D")?;
            Ok(Some(resolve_destination(document, pages, destination)))
        }
        other => Ok(Some(Target::Dead(format!("action {other:?}")))),
    }
}

fn resolve_destination(document: &Document, pages: &[PageObject], object: &Object) -> Target {
    let named = match object {
        Object::Name(name) => document
            .catalog()
            .ok()
            .and_then(|c| document.get_dict(c, "Dests"))
            .and_then(|d| document.get(d, name)),
        Object::String(name) => document
            .catalog()
            .ok()
            .and_then(|c| document.get_dict(c, "Names"))
            .and_then(|n| document.get(n, "Dests"))
            .and_then(|tree| find_in_name_tree(document, tree, name, 0)),
        _ => Some(object),
    };
    let named = match named {
        // A named destination may be wrapped in a dictionary with /D.
        Some(Object::Dict(d)) => document.get(d, "D"),
        other => other,
    };
    let Some([Object::Ref(number), rest @ ..]) = named.and_then(Object::as_array) else {
        return Target::Dead(match object {
            Object::String(name) => String::from_utf8_lossy(name).into_owned(),
            other => format!("{other:?}"),
        });
    };
    let Some(index) = pages.iter().position(|p| p.number == *number) else {
        return Target::Dead(format!("object {number} is not a page"));
    };
    let value = |i: usize| {
        rest.get(i)
            .and_then(|o| document.resolve(o).as_number())
            .map(|y| pages[index].media_box[3] - y)
    };
    let top = match rest.first().and_then(Object::as_name) {
        Some("XYZ") => value(2),
        Some("FitH" | "FitBH") => value(1),
        Some("FitR") => value(4),
        _ => None,
    };
    Target::Page(index, top)
}

fn find_in_name_tree<'a>(
    document: &'a Document,
    node: &'a Object,
    name: &[u8],
    depth: usize,
) -> Option<&'a Object> {
    if depth > 32 {
        return None;
    }
    let dict = node.as_dict()?;
    if let Some(names) = document.get(dict, "Names").and_then(Object::as_array) {
        for pair in names.chunks_exact(2) {
            if document.resolve(&pair[0]).as_string() == Some(name) {
                return Some(document.resolve(&pair[1]));
            }
        }
    }
    document
        .get(dict, "Kids")
        .and_then(Object::as_array)?
        .iter()
        .find_map(|kid| find_in_name_tree(document, document.resolve(kid), name, depth + 1))
}

fn read_outline(document: &Document, pages: &[PageObject]) -> Result<Vec<Bookmark>> {
    let mut bookmarks = Vec::new();
    if let Some(root) = document.get_dict(document.catalog()?, "Outlines") {
        read_outline_level(document, pages, root, 1, &mut bookmarks)?;
    }
    Ok(bookmarks)
}

fn read_outline_level(
    document: &Document,
    pages: &[PageObject],
    parent: &Dict,
    level: usize,
    bookmarks: &mut Vec<Bookmark>,
) -> Result<()> {
    let mut next = document.get_dict(parent, "First");
    while let Some(item) = next {
        if level > 32 || bookmarks.len() > 100_000 {
            return Err("cyclic outline".into());
        }
        let title = document
            .get(item, "Title")
            .and_then(Object::as_string)
            .ok_or("bookmark without /Title")?;
        bookmarks.push(Bookmark {
            level,
            title: text_string(title),
            target: read_target(document, pages, item)?,
        });
        read_outline_level(document, pages, item, level + 1, bookmarks)?;
        next = document.get_dict(item, "Next");
    }
    Ok(())
}

/// A PDF text string (ISO 32000-1, 7.9.2.2): UTF-16BE with a byte order mark,
/// otherwise PDFDocEncoding, read here as Latin-1.
fn text_string(bytes: &[u8]) -> String {
    match bytes {
        [0xFE, 0xFF, units @ ..] => char::decode_utf16(
            units
                .chunks_exact(2)
                .map(|u| u16::from(u[0]) << 8 | u16::from(u[1])),
        )
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect(),
        _ => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}
