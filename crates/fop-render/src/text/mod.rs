//! Plain text rendering backend
//!
//! The text of a page is put into reading order by its position: regions from
//! the header to the footer, columns one after the other, and in each of them
//! lines from top to bottom. Texts that are next to each other in a line, such
//! as the cells of a table row, are moved apart with spaces, so that columns
//! stay columns when the output is shown in a font with a fixed width.
//!
//! Only what is on the pages is written (XSL-FO 1.1, 4.9): there are no
//! added titles or separators except for the end of a page.

use crate::engine::Conversion;
use fop_core::FoTree;
use fop_layout::area::Origin;
use fop_types::{FopError, Result};
use std::io::Write;
use std::sync::Arc;

mod page;

pub use page::TextPageSink;

/// Writes the text of documents, arranged as on their pages
pub struct TextRenderer {
    /// Use form feed for page separators (default: true)
    use_form_feed: bool,
}

impl TextRenderer {
    /// Create a new text renderer; pages are separated by a form feed
    pub fn new() -> Self {
        Self {
            use_form_feed: true,
        }
    }

    /// Create a text renderer that marks new pages with a form feed or, for
    /// output that is only looked at, with a line `--- Page 2 ---`.
    pub fn with_page_separator(use_form_feed: bool) -> Self {
        Self { use_form_feed }
    }

    /// Lays out a document with the standard fonts and writes its text, keeping the
    /// arrangement of the page.
    ///
    /// # Errors
    ///
    /// Those of [`Conversion::lay_out`]
    pub fn convert(&self, fo_tree: &FoTree) -> Result<String> {
        self.text_of(fo_tree, Separated::new(self.use_form_feed))
    }

    /// The text of a document in reading order without any arrangement: every line of the
    /// document is a line of the result, words have one space between them.
    ///
    /// # Errors
    ///
    /// Those of [`Conversion::lay_out`]
    pub fn extract(&self, fo_tree: &FoTree) -> Result<String> {
        let separated = Separated {
            is_arranged: false,
            ..Separated::new(false)
        };
        self.text_of(fo_tree, separated)
    }

    fn text_of(&self, fo_tree: &FoTree, separated: Separated) -> Result<String> {
        let conversion = Conversion::standard();
        let mut sink = TextPageSink::new(fo_tree, &conversion, separated, Vec::new());
        conversion.lay_out(fo_tree, &mut sink)?;
        let text = String::from_utf8(sink.finish()?);
        text.map_err(|error| FopError::Generic(error.to_string()))
    }

    /// Writes the pages of the layout engine as they are finished, arranged as by
    /// [`Self::convert`].
    ///
    /// `fo_tree` and `conversion` have to be those of the layout. A page with content that
    /// depends on later pages, such as their number, waits for it, and so do those after it.
    /// At the end, [`TextPageSink::finish`] has to be called.
    pub fn stream<'a, W: Write>(
        &self,
        fo_tree: &'a FoTree,
        conversion: &Conversion,
        output: W,
    ) -> TextPageSink<'a, W> {
        let separated = Separated::new(self.use_form_feed);
        TextPageSink::new(fo_tree, conversion, separated, output)
    }
}

impl Default for TextRenderer {
    fn default() -> Self {
        Self::new()
    }
}

/// The texts of pages with separators between them. Without any text, there are none.
#[derive(Debug)]
struct Separated {
    /// Otherwise there are only lines of words, and no separators.
    is_arranged: bool,
    use_form_feed: bool,
    pages: usize,
    /// The separators before the first page with a text
    waiting: String,
    has_text: bool,
}

impl Separated {
    fn new(use_form_feed: bool) -> Self {
        Self {
            is_arranged: true,
            use_form_feed,
            pages: 0,
            waiting: String::new(),
            has_text: false,
        }
    }

    /// What has to be written for the next page
    fn page(&mut self, flows: &[Vec<Run>]) -> String {
        if !self.is_arranged {
            return unarranged(flows);
        }
        self.pages += 1;
        if self.pages > 1 && self.use_form_feed {
            self.waiting.push('\x0C');
        } else if self.pages > 1 {
            let separator = format!("\n--- Page {} ---\n\n", self.pages);
            self.waiting.push_str(&separator);
        }
        let flows: Vec<String> = flows.iter().map(|flow| arrange(flow)).collect();
        let text = flows.join("\n");
        self.has_text |= !text.is_empty();
        if self.has_text {
            std::mem::take(&mut self.waiting) + &text
        } else {
            String::new()
        }
    }
}

/// The lines of a page with one space between words
fn unarranged(flows: &[Vec<Run>]) -> String {
    let mut output = String::new();
    for line in flows.iter().flat_map(|flow| lines(flow)) {
        let mut text = String::new();
        for (index, run) in line.iter().enumerate() {
            if index > 0 && line[index - 1].distance_to(run) != Distance::None {
                text.push(' ');
            }
            text.push_str(&run.text);
        }
        output.extend(text.split_whitespace().map(|word| format!("{word} ")));
        output.pop();
        output.push('\n');
    }
    output
}

/// A piece of text with its position on the page in points.
#[derive(Debug, Clone)]
struct Run {
    text: String,
    x: f64,
    width: f64,
    /// Height of the line
    height: f64,
    /// Middle of the line, which is the same for all font sizes
    middle: f64,
    font_size: f64,
    /// The part of a paragraph that it shows
    origin: Option<Origin>,
}

/// The space between two texts of a line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Distance {
    /// Parts of the same word
    None,
    Word,
    /// Different columns
    Column,
}

impl Run {
    fn distance_to(&self, next: &Self) -> Distance {
        let em = self.font_size.min(next.font_size);
        let gap = next.x - (self.x + self.width);
        if gap > em {
            Distance::Column
        } else if gap > 0.15 * em || gap < -0.3 * em {
            // Areas on top of each other do not belong together either.
            Distance::Word
        } else {
            Distance::None
        }
    }

    /// Whether both are parts of one paragraph, and this one comes later in it
    fn is_after(&self, next: &Self) -> Option<bool> {
        let (own, other) = (self.origin.as_ref()?, next.origin.as_ref()?);
        let is_same = Arc::ptr_eq(&own.paragraph, &other.paragraph);
        is_same.then_some(own.range.start > other.range.start)
    }

    /// What the paragraph has between this part and one after it
    fn text_before(&self, next: &Self) -> Option<&str> {
        let (own, next) = (self.origin.as_ref()?, next.origin.as_ref()?);
        let between = own.range.end as usize..next.range.start as usize;
        own.paragraph.text.get(between)
    }

    /// The space between two texts, whichever is on the left
    fn distance_beside(&self, other: &Self) -> Distance {
        if other.x < self.x {
            other.distance_to(self)
        } else {
            self.distance_to(other)
        }
    }

    /// Puts the parts of a paragraph on a line into one text, in the order of reading.
    fn joined(parts: &[Self]) -> Self {
        let mut order: Vec<&Self> = parts.iter().collect();
        order.sort_by_key(|part| part.origin.as_ref().map(|origin| origin.range.start));
        let mut all = order[0].clone();
        for pair in order.windows(2) {
            let (before, next) = (pair[0], pair[1]);
            let has_space = all.text.ends_with(' ') || next.text.starts_with(' ');
            all.text.push_str(match before.text_before(next) {
                Some("") => "",
                Some(between) if between.trim().is_empty() && has_space => "",
                Some(between) if between.trim().is_empty() => " ",
                // A leader or an image, or a page number instead of another one
                _ => match before.distance_beside(next) {
                    Distance::Column => "  ",
                    Distance::Word if !has_space => " ",
                    _ => "",
                },
            });
            all.text.push_str(&next.text);
        }
        let right = parts.iter().map(|part| part.x + part.width);
        all.x = parts.iter().map(|part| part.x).fold(all.x, f64::min);
        all.width = right.fold(all.x, f64::max) - all.x;
        all
    }
}

/// Joins the parts of paragraphs that are not in the order of reading from the left, because
/// some of the text is written from right to left. `line` is sorted by the places.
fn in_reading_order(line: Vec<Run>) -> Vec<Run> {
    let parts = line.chunk_by(|a, b| a.is_after(b).is_some());
    let ordered = parts.flat_map(|parts| {
        if parts
            .windows(2)
            .any(|pair| pair[0].is_after(&pair[1]) == Some(true))
        {
            vec![Run::joined(parts)]
        } else {
            parts.to_vec()
        }
    });
    ordered.collect()
}

/// Sort the texts of a flow into lines from top to bottom and from left to
/// right. The text of one paragraph is in the order of reading.
fn lines(flow: &[Run]) -> Vec<Vec<Run>> {
    let mut runs = flow.to_vec();
    runs.sort_by(|a, b| a.middle.total_cmp(&b.middle));
    let mut lines: Vec<Vec<Run>> = Vec::new();
    for run in runs {
        match lines.last_mut() {
            // Superscripts are less than half an em higher.
            Some(line)
                if run.middle - line[0].middle <= 0.5 * line[0].font_size.min(run.font_size) =>
            {
                line.push(run);
            }
            _ => lines.push(vec![run]),
        }
    }
    let sorted = lines.into_iter().map(|mut line| {
        line.sort_by(|a, b| a.x.total_cmp(&b.x));
        in_reading_order(line)
    });
    sorted.collect()
}

/// Write a flow as lines of text that resemble the page.
fn arrange(flow: &[Run]) -> String {
    let lines = lines(flow);
    let left = flow.iter().map(|run| run.x).fold(f64::INFINITY, f64::min);
    let cell = cell_width(flow, &lines);
    let mut output = String::new();
    let mut previous: Option<&Run> = None;
    for line in &lines {
        if let Some(previous) = previous {
            let height = previous.height.max(line[0].height);
            if line[0].middle - previous.middle > 1.5 * height {
                output.push('\n');
            }
        }
        previous = line.first();

        let mut text = String::new();
        let mut length = 0;
        for (index, run) in line.iter().enumerate() {
            let column = ((run.x - left) / cell).round() as usize;
            let spaces = match index.checked_sub(1).map(|i| line[i].distance_to(run)) {
                Some(Distance::None) => 0,
                Some(Distance::Word) => usize::from(!text.ends_with(' ')),
                Some(Distance::Column) => column.saturating_sub(length).max(2),
                None => column,
            };
            text.push_str(&" ".repeat(spaces));
            text.push_str(&run.text);
            length += spaces + run.text.chars().count();
        }
        output.push_str(text.trim_end());
        output.push('\n');
    }
    output
}

/// The width in points that one character of the output stands for: that of an
/// average letter, or less if texts would otherwise run into the next column.
fn cell_width(flow: &[Run], lines: &[Vec<Run>]) -> f64 {
    let mut sizes: Vec<f64> = flow.iter().map(|run| run.font_size).collect();
    sizes.sort_by(f64::total_cmp);
    let size = sizes.get(sizes.len() / 2).copied().unwrap_or(12.0);
    let mut cell = 0.5 * size;
    for pair in lines.iter().flat_map(|line| line.windows(2)) {
        if pair[0].distance_to(&pair[1]) == Distance::Column {
            let length = pair[0].text.chars().count() + 3;
            cell = cell.min((pair[1].x - pair[0].x) / length as f64);
        }
    }
    cell.max(0.25 * size)
}

#[cfg(test)]
mod tests;
