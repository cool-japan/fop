//! Plain text rendering backend
//!
//! The text of a page is put into reading order by its position: regions from
//! the header to the footer, columns one after the other, and in each of them
//! lines from top to bottom. Texts that are next to each other in a line, such
//! as the cells of a table row, are moved apart with spaces, so that columns
//! stay columns when the output is shown in a font with a fixed width.
//!
//! Only what the area tree contains is written (XSL-FO 1.1, 4.9): there are no
//! added titles or separators except for the end of a page.

use crate::engine::Conversion;
use fop_core::FoTree;
use fop_layout::area::{Area, AreaTree, AreaType};
use fop_layout::AreaId;
use fop_types::{FopError, Result};
use std::io::Write;

mod page;

pub use page::TextPageSink;

/// Text renderer - converts area trees to plain text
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

    /// Render an area tree to plain text, keeping the arrangement of the page
    pub fn render_to_text(&self, area_tree: &AreaTree) -> Result<String> {
        let mut separated = Separated::new(self.use_form_feed);
        let mut output = String::new();
        for flows in pages(area_tree) {
            output.push_str(&separated.page(&flows));
        }
        Ok(output)
    }

    /// Writes the pages of the layout engine as they are finished, arranged as by
    /// [`Self::render_to_text`].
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

    /// Extract the text in reading order without any arrangement: every line
    /// of the document is a line of the result, words have one space between
    /// them.
    pub fn extract_text(&self, area_tree: &AreaTree) -> Result<String> {
        let mut output = String::new();
        for flows in pages(area_tree) {
            output.push_str(&unarranged(&flows));
        }
        Ok(output)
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
    fn new(area: &Area, text: String, x: f64, y: f64) -> Self {
        let height = area.height().to_pt();
        let font_size = area.traits.font_size.map_or(12.0, |size| size.to_pt());
        Self {
            text,
            x,
            width: area.width().to_pt(),
            height: height.max(font_size),
            middle: y + height / 2.0,
            font_size: font_size.max(1.0),
        }
    }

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
}

/// The flows of every page. A flow is read from top to bottom.
fn pages(area_tree: &AreaTree) -> impl Iterator<Item = Vec<Vec<Run>>> + '_ {
    crate::paint::pages(area_tree).map(|(page, _)| {
        let mut regions: Vec<(u8, AreaId, &Area)> = area_tree
            .children(page)
            .into_iter()
            .filter_map(|id| {
                let area = &area_tree.get(id)?.area;
                let rank = match area.area_type {
                    AreaType::Header => 0,
                    AreaType::SidebarStart => 1,
                    AreaType::SidebarEnd => 3,
                    AreaType::Footer => 4,
                    _ => 2,
                };
                Some((rank, id, area))
            })
            .collect();
        regions.sort_by_key(|(rank, ..)| *rank);

        let mut flows = Vec::new();
        for (_, id, area) in regions {
            flows.push(Vec::new());
            collect(area_tree, id, area, (0.0, 0.0), &mut flows);
        }
        flows.retain(|flow| !flow.is_empty());
        flows
    })
}

/// Append the texts of an area to the last flow.
fn collect(
    area_tree: &AreaTree,
    id: AreaId,
    area: &Area,
    origin: (f64, f64),
    flows: &mut Vec<Vec<Run>>,
) {
    let x = origin.0 + area.geometry.x.to_pt();
    let y = origin.1 + area.geometry.y.to_pt();
    let text = match area.area_type {
        AreaType::Text => area.text_content().map(str::to_string),
        AreaType::Viewport if area.has_image_data() => Some("[IMAGE]".to_string()),
        AreaType::FootnoteSeparator => {
            let count = (area.width().to_pt() / 6.0).clamp(3.0, 80.0);
            Some("-".repeat(count as usize))
        }
        _ => None,
    };
    if let (Some(text), Some(flow)) = (text, flows.last_mut()) {
        if !text.trim().is_empty() {
            flow.push(Run::new(area, text, x, y));
        }
    }
    let is_column = area.area_type == AreaType::Column;
    if is_column {
        flows.push(Vec::new());
    }
    for child in area_tree.children(id) {
        if let Some(node) = area_tree.get(child) {
            collect(area_tree, child, &node.area, (x, y), flows);
        }
    }
    if is_column {
        flows.push(Vec::new());
    }
}

/// Sort the texts of a flow into lines from top to bottom and from left to
/// right.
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
    for line in &mut lines {
        line.sort_by(|a, b| a.x.total_cmp(&b.x));
    }
    lines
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
mod tests {
    use super::*;
    use fop_layout::area::{Area, AreaTree, AreaType};
    use fop_types::{Length, Point, Rect, Size};

    fn make_rect(w: f64, h: f64) -> Rect {
        Rect::from_point_size(
            Point::ZERO,
            Size::new(Length::from_pt(w), Length::from_pt(h)),
        )
    }

    // -----------------------------------------------------------------------
    // Unit tests for TextRenderer internals (direct area tree construction)
    // -----------------------------------------------------------------------

    #[test]
    fn test_text_renderer_creation() {
        let renderer = TextRenderer::new();
        assert!(renderer.use_form_feed);
    }

    #[test]
    fn test_text_renderer_no_form_feed() {
        let renderer = TextRenderer::with_page_separator(false);
        assert!(!renderer.use_form_feed);
    }

    #[test]
    fn test_text_renderer_default() {
        let renderer = TextRenderer::default();
        assert!(renderer.use_form_feed);
    }

    #[test]
    fn test_simple_text_extraction() {
        let mut tree = AreaTree::new();
        let page = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
        let text = tree.add_area(Area::text(make_rect(50.0, 12.0), "Hello World".to_string()));

        tree.append_child(page, block)
            .expect("test: should succeed");
        tree.append_child(block, text)
            .expect("test: should succeed");

        let renderer = TextRenderer::new();
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");

        assert!(result.contains("Hello World"), "got: {:?}", result);
    }

    #[test]
    fn test_multiple_lines() {
        let mut tree = AreaTree::new();
        let page = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 40.0)));
        let line1 = tree.add_area(Area::new(AreaType::Line, make_rect(100.0, 12.0)));
        let text1 = tree.add_area(Area::text(make_rect(50.0, 12.0), "First line".to_string()));
        let line2 = tree.add_area(Area::new(AreaType::Line, make_rect(100.0, 12.0)));
        let text2 = tree.add_area(Area::text(make_rect(50.0, 12.0), "Second line".to_string()));

        tree.append_child(page, block)
            .expect("test: should succeed");
        tree.append_child(block, line1)
            .expect("test: should succeed");
        tree.append_child(line1, text1)
            .expect("test: should succeed");
        tree.append_child(block, line2)
            .expect("test: should succeed");
        tree.append_child(line2, text2)
            .expect("test: should succeed");

        let renderer = TextRenderer::new();
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");

        assert!(result.contains("First line"), "got: {:?}", result);
        assert!(result.contains("Second line"), "got: {:?}", result);
    }

    #[test]
    fn test_multipage_form_feed() {
        let mut tree = AreaTree::new();
        let page1 = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block1 = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
        let text1 = tree.add_area(Area::text(make_rect(50.0, 12.0), "Page one".to_string()));
        let page2 = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block2 = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
        let text2 = tree.add_area(Area::text(make_rect(50.0, 12.0), "Page two".to_string()));

        tree.append_child(page1, block1)
            .expect("test: should succeed");
        tree.append_child(block1, text1)
            .expect("test: should succeed");
        tree.append_child(page2, block2)
            .expect("test: should succeed");
        tree.append_child(block2, text2)
            .expect("test: should succeed");

        let renderer = TextRenderer::new();
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");

        assert!(result.contains("Page one"), "got: {:?}", result);
        assert!(result.contains("Page two"), "got: {:?}", result);
        // Form feed character between pages
        assert!(
            result.contains('\x0C'),
            "expected form feed, got: {:?}",
            result
        );
    }

    #[test]
    fn test_multipage_no_form_feed_uses_separator() {
        let mut tree = AreaTree::new();
        let page1 = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block1 = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
        let text1 = tree.add_area(Area::text(make_rect(50.0, 12.0), "Alpha".to_string()));
        let page2 = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block2 = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
        let text2 = tree.add_area(Area::text(make_rect(50.0, 12.0), "Beta".to_string()));

        tree.append_child(page1, block1)
            .expect("test: should succeed");
        tree.append_child(block1, text1)
            .expect("test: should succeed");
        tree.append_child(page2, block2)
            .expect("test: should succeed");
        tree.append_child(block2, text2)
            .expect("test: should succeed");

        let renderer = TextRenderer::with_page_separator(false);
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");

        assert!(result.contains("Alpha"), "got: {:?}", result);
        assert!(result.contains("Beta"), "got: {:?}", result);
        assert!(
            result.contains("--- Page 2 ---"),
            "expected page separator, got: {:?}",
            result
        );
    }

    #[test]
    fn test_empty_tree_produces_empty_output() {
        let tree = AreaTree::new();
        let renderer = TextRenderer::new();
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");
        assert!(
            result.is_empty(),
            "empty tree should produce empty output, got: {:?}",
            result
        );
    }

    #[test]
    fn test_space_area() {
        let mut tree = AreaTree::new();
        let page = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
        let line = tree.add_area(Area::new(AreaType::Line, make_rect(100.0, 12.0)));
        let text1 = tree.add_area(Area::text(make_rect(30.0, 12.0), "foo".to_string()));
        let space = tree.add_area(Area::new(AreaType::Space, make_rect(5.0, 12.0)));
        let text2 = tree.add_area(Area::text(make_rect(30.0, 12.0), "bar".to_string()));

        tree.append_child(page, block)
            .expect("test: should succeed");
        tree.append_child(block, line)
            .expect("test: should succeed");
        tree.append_child(line, text1)
            .expect("test: should succeed");
        tree.append_child(line, space)
            .expect("test: should succeed");
        tree.append_child(line, text2)
            .expect("test: should succeed");

        let renderer = TextRenderer::new();
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");

        assert!(
            result.contains("foo bar"),
            "expected 'foo bar', got: {:?}",
            result
        );
    }

    #[test]
    fn test_footnote_area() {
        let mut tree = AreaTree::new();
        let page = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
        let body_text = tree.add_area(Area::text(make_rect(50.0, 12.0), "Body text".to_string()));
        let sep = tree.add_area(Area::new(
            AreaType::FootnoteSeparator,
            make_rect(100.0, 2.0),
        ));
        let footnote = tree.add_area(Area::new(AreaType::Footnote, make_rect(100.0, 20.0)));
        let fn_text = tree.add_area(Area::text(
            make_rect(50.0, 12.0),
            "Footnote content".to_string(),
        ));

        tree.append_child(page, block)
            .expect("test: should succeed");
        tree.append_child(block, body_text)
            .expect("test: should succeed");
        tree.append_child(page, sep).expect("test: should succeed");
        tree.append_child(page, footnote)
            .expect("test: should succeed");
        tree.append_child(footnote, fn_text)
            .expect("test: should succeed");

        let renderer = TextRenderer::new();
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");

        // The separator is an area of its own. Rendering shows the areas and
        // adds nothing (XSL-FO 1.1, 4.9), so there is no "[Footnote]".
        assert_eq!(
            result,
            "Body text\n\n----------------\n\nFootnote content\n"
        );
    }

    #[test]
    fn test_viewport_image_placeholder() {
        let mut tree = AreaTree::new();
        let page = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let viewport = tree.add_area(Area::viewport_with_image(
            make_rect(50.0, 50.0),
            vec![0u8; 10],
        ));

        tree.append_child(page, viewport)
            .expect("test: should succeed");

        let renderer = TextRenderer::new();
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");

        assert!(
            result.contains("[IMAGE]"),
            "expected [IMAGE] placeholder, got: {:?}",
            result
        );
    }

    #[test]
    fn test_extract_text() {
        let mut tree = AreaTree::new();
        let page = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
        let text = tree.add_area(Area::text(make_rect(50.0, 12.0), "ExtractMe".to_string()));

        tree.append_child(page, block)
            .expect("test: should succeed");
        tree.append_child(block, text)
            .expect("test: should succeed");

        let renderer = TextRenderer::new();
        let result = renderer.extract_text(&tree).expect("test: should succeed");

        assert!(result.contains("ExtractMe"), "got: {:?}", result);
    }

    #[test]
    fn test_output_ends_with_newline() {
        let mut tree = AreaTree::new();
        let page = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        let block = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
        let text = tree.add_area(Area::text(make_rect(50.0, 12.0), "Content".to_string()));

        tree.append_child(page, block)
            .expect("test: should succeed");
        tree.append_child(block, text)
            .expect("test: should succeed");

        let renderer = TextRenderer::new();
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");

        assert!(
            result.ends_with('\n'),
            "output should end with newline, got: {:?}",
            result
        );
    }

    /// XSL-FO 1.1, 4.9: rendering shows the areas that there are. Lines of
    /// dashes next to the header and the footer, which an earlier version of
    /// these tests wanted, are not among them.
    #[test]
    fn header_and_footer_enclose_the_body() {
        let mut tree = AreaTree::new();
        let page = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
        // The order that the layout engine uses
        for (area_type, content) in [
            (AreaType::Footer, "My Footer"),
            (AreaType::Region, "Body"),
            (AreaType::Header, "My Header"),
        ] {
            let region = tree.add_area(Area::new(area_type, make_rect(210.0, 15.0)));
            let text = tree.add_area(Area::text(make_rect(100.0, 12.0), content.to_string()));
            tree.append_child(page, region)
                .expect("test: should succeed");
            tree.append_child(region, text)
                .expect("test: should succeed");
        }
        let result = TextRenderer::new()
            .render_to_text(&tree)
            .expect("test: should succeed");
        assert_eq!(result, "My Header\n\nBody\n\nMy Footer\n");
    }

    #[test]
    fn test_three_pages_separators() {
        let mut tree = AreaTree::new();
        for i in 1..=3 {
            let page = tree.add_area(Area::new(AreaType::Page, make_rect(210.0, 297.0)));
            let block = tree.add_area(Area::new(AreaType::Block, make_rect(100.0, 20.0)));
            let text = tree.add_area(Area::text(make_rect(50.0, 12.0), format!("Content {}", i)));
            tree.append_child(page, block)
                .expect("test: should succeed");
            tree.append_child(block, text)
                .expect("test: should succeed");
        }

        let renderer = TextRenderer::with_page_separator(false);
        let result = renderer
            .render_to_text(&tree)
            .expect("test: should succeed");

        assert!(result.contains("Content 1"), "got: {:?}", result);
        assert!(result.contains("Content 2"), "got: {:?}", result);
        assert!(result.contains("Content 3"), "got: {:?}", result);
        assert!(
            result.contains("--- Page 2 ---"),
            "expected page 2 separator, got: {:?}",
            result
        );
        assert!(
            result.contains("--- Page 3 ---"),
            "expected page 3 separator, got: {:?}",
            result
        );
    }
}

#[cfg(test)]
mod arrangement_tests {
    use super::*;
    use fop_types::{Length, Rect};

    /// x, y, width, text; font size 10, line height 12
    type Piece<'a> = (f64, f64, f64, &'a str);

    fn area(area_type: AreaType, x: f64, y: f64, width: f64) -> Area {
        let rect = Rect::new(
            Length::from_pt(x),
            Length::from_pt(y),
            Length::from_pt(width),
            Length::from_pt(12.0),
        );
        Area::new(area_type, rect)
    }

    fn append(tree: &mut AreaTree, parent: AreaId, pieces: &[Piece<'_>]) {
        for (x, y, width, text) in pieces {
            let mut piece = area(AreaType::Text, *x, *y, *width);
            piece.traits.font_size = Some(Length::from_pt(10.0));
            piece.content = Some(fop_layout::area::AreaContent::Text((*text).to_string()));
            let id = tree.add_area(piece);
            tree.append_child(parent, id).expect("test: append");
        }
    }

    fn page(pieces: &[Piece<'_>]) -> AreaTree {
        let mut tree = AreaTree::new();
        let page = tree.add_area(area(AreaType::Page, 0.0, 0.0, 400.0));
        let region = tree.add_area(area(AreaType::Region, 50.0, 50.0, 300.0));
        tree.append_child(page, region).expect("test: append");
        append(&mut tree, region, pieces);
        tree
    }

    fn rendered(tree: &AreaTree) -> String {
        TextRenderer::new().render_to_text(tree).expect("test")
    }

    fn extracted(tree: &AreaTree) -> String {
        TextRenderer::new().extract_text(tree).expect("test")
    }

    #[test]
    fn lines_are_separated_and_sorted_by_position() {
        let tree = page(&[
            (0.0, 36.0, 50.0, "after a gap"),
            (0.0, 0.0, 200.0, "one two"),
            (0.0, 12.0, 80.0, "three"),
        ]);
        assert_eq!(rendered(&tree), "one two\nthree\n\nafter a gap\n");
        assert_eq!(extracted(&tree), "one two\nthree\nafter a gap\n");
    }

    #[test]
    fn parts_of_a_word_stay_together() {
        // "f" + "oo" is one word in two styles, then a space of 2.8pt; the
        // superscript is 4pt higher.
        let tree = page(&[
            (0.0, 0.0, 3.0, "f"),
            (3.0, 0.0, 11.0, "oo"),
            (16.8, 0.0, 15.0, "bar"),
            (31.8, -4.0, 5.0, "2"),
        ]);
        assert_eq!(rendered(&tree), "foo bar2\n");
        assert_eq!(extracted(&tree), "foo bar2\n");
    }

    #[test]
    fn cells_of_a_table_are_aligned() {
        let tree = page(&[
            (0.0, 0.0, 20.0, "Item"),
            (0.0, 12.0, 60.0, "Long name"),
            (0.0, 24.0, 20.0, "wraps"),
            (100.0, 0.0, 20.0, "Price"),
            (100.0, 12.0, 20.0, "9.99"),
        ]);
        // One character stands for half an em, 5pt; 100pt are 20 characters.
        assert_eq!(
            rendered(&tree),
            "Item                Price\nLong name           9.99\nwraps\n"
        );
        assert_eq!(extracted(&tree), "Item Price\nLong name 9.99\nwraps\n");
    }

    #[test]
    fn narrow_letters_do_not_run_into_the_next_column() {
        let tree = page(&[
            (0.0, 0.0, 66.0, "illlllllllilllllllllilllllllll"),
            (100.0, 0.0, 20.0, "x"),
            (100.0, 12.0, 20.0, "y"),
        ]);
        let output = rendered(&tree);
        let columns: Vec<Option<usize>> = output.lines().map(|l| l.find(['x', 'y'])).collect();
        assert!(columns[0] > Some(30), "{output}");
        // The region begins at the "i", so the "y" is below the "x".
        assert_eq!(columns[0], columns[1], "{output}");
    }

    #[test]
    fn columns_are_read_one_after_the_other() {
        let mut tree = AreaTree::new();
        let page = tree.add_area(area(AreaType::Page, 0.0, 0.0, 400.0));
        let region = tree.add_area(area(AreaType::Region, 0.0, 0.0, 400.0));
        tree.append_child(page, region).expect("test: append");
        for (x, first, second) in [(0.0, "a1", "a2"), (200.0, "b1", "b2")] {
            let column = tree.add_area(area(AreaType::Column, x, 0.0, 180.0));
            tree.append_child(region, column).expect("test: append");
            let pieces = [(0.0, 0.0, 10.0, first), (0.0, 12.0, 10.0, second)];
            append(&mut tree, column, &pieces);
        }
        assert_eq!(extracted(&tree), "a1\na2\nb1\nb2\n");
        assert_eq!(rendered(&tree), "a1\na2\n\nb1\nb2\n");
    }

    #[test]
    fn empty_pages_count() {
        let mut tree = page(&[(0.0, 0.0, 10.0, "x")]);
        tree.add_area(area(AreaType::Page, 0.0, 0.0, 400.0));
        assert_eq!(rendered(&tree), "x\n\x0C");
    }
}
