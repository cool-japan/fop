//! Documents whose pages are written by tests, to see what a file says about any content

use fop_types::{Length, Result};
use std::ops::{Deref, DerefMut};

use super::{DocumentStream, LinkAnnotation, LinkDestination, PdfDocument};
use crate::pdf::font::FontManager;

/// A document with its pages
///
/// The images and opacities that a test adds have the names `/Im0`, `/GS0` and so on.
#[derive(Default)]
pub(in crate::pdf) struct ByHand {
    document: PdfDocument,
    pub pages: Vec<PdfPage>,
}

impl Deref for ByHand {
    type Target = PdfDocument;

    fn deref(&self) -> &PdfDocument {
        &self.document
    }
}

impl DerefMut for ByHand {
    fn deref_mut(&mut self) -> &mut PdfDocument {
        &mut self.document
    }
}

impl ByHand {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_page(&mut self, page: PdfPage) {
        self.pages.push(page);
    }

    /// The file, which can be made again after changes
    pub fn to_bytes(&self) -> Result<Vec<u8>> {
        let mut document = self.document.clone();
        let images = std::mem::take(&mut document.images);
        let opacities = std::mem::take(&mut document.opacities);
        let contents = || self.pages.iter().flat_map(|page| page.content.clone());
        let mut stream = DocumentStream::new(document, Vec::new(), || contents().collect())?;
        for image in images {
            stream.image(image)?;
        }
        for opacity in opacities {
            stream.opacity(opacity)?;
        }
        for page in &self.pages {
            let mut parts = stream.begin_page((page.width, page.height));
            parts.read(&page.content, 0);
            parts.contents.push(stream.content(&page.content)?);
            parts.links.clone_from(&page.link_annotations);
            stream.end_page(parts)?;
        }
        stream.finish()
    }
}

/// A page with its content and links
pub(in crate::pdf) struct PdfPage {
    width: Length,
    height: Length,
    pub content: Vec<u8>,
    link_annotations: Vec<LinkAnnotation>,
}

impl PdfPage {
    pub fn new(width: Length, height: Length) -> Self {
        Self {
            width,
            height,
            content: Vec::new(),
            link_annotations: Vec::new(),
        }
    }

    /// Adds a link whose lower left corner is at `x` and `y`.
    pub fn add_link_annotation(
        &mut self,
        x: Length,
        y: Length,
        width: Length,
        height: Length,
        destination: LinkDestination,
    ) {
        let rect = [x, y, x + width, y + height].map(Length::to_pt);
        self.link_annotations.push(LinkAnnotation {
            rect,
            destination,
            description: None,
            mark: None,
        });
    }

    /// Adds text in Helvetica, which must not need an escape in a string.
    pub fn add_text(&mut self, text: &str, x: Length, y: Length, font_size: Length) {
        assert!(text.is_ascii() && !text.contains(['(', ')', '\\']));
        self.show("F1", &format!("({text})"), (x, y), font_size);
    }

    /// Adds text in a font of the document.
    pub fn add_text_with_font(
        &mut self,
        text: &str,
        at: (Length, Length),
        font_size: Length,
        font: usize,
        fonts: &mut FontManager,
    ) {
        let codes = fonts.encode_text(font, text);
        self.show(&format!("F{}", font + 2), &codes, at, font_size);
    }

    fn show(&mut self, font: &str, string: &str, (x, y): (Length, Length), size: Length) {
        let [x, y, size] = [x, y, size].map(Length::to_pt);
        let ops = format!("BT\n/{font} {size} Tf\n{x} {y} Td\n{string} Tj\nET\n");
        self.content.extend_from_slice(ops.as_bytes());
    }
}
