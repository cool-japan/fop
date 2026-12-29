//! Page numbers and citations inside of lines
//!
//! A line is broken with reserved text in the place of a number. When the page is known,
//! the number takes that place, and the rest of the line moves up or takes the room.

use super::items::{InlineKind, Object, Paragraph, Slot};
use crate::flow::reference::References;
use crate::flow::style::normal_style;
use crate::Services;
use fop_core::{ComputedStyle, Result};
use fop_fonts::ShapedLine;
use std::iter::successors;
use std::ops::Range;
use std::sync::Arc;

/// What is known of page numbers when a line is broken or placed
#[derive(Clone, Copy, Debug, Default)]
pub struct Numbers<'n> {
    /// The number of the page that the line is on, with prefix and suffix. It is not known
    /// when the lines of a flow are broken.
    pub page: Option<&'n Arc<str>>,
    /// Where the objects are that can be cited
    pub references: Option<&'n References<'n>>,
    /// The pages of the present page sequence count as unknown. How many of them are
    /// finished when a line is broken depends on how far the search for breaks has got.
    pub closed_only: bool,
}

impl Numbers<'_> {
    /// The text for a slot of this style; `None` if it is not known, so that the room stays
    /// empty
    #[must_use]
    pub fn text(&self, slot: Slot, style: &ComputedStyle) -> Option<Arc<str>> {
        match slot {
            Slot::PageNumber => self.page.cloned(),
            Slot::Citation(_) | Slot::CitationLast(_) => {
                self.references?.number(slot, style, self.closed_only)
            }
        }
    }

    /// The glyphs for the text of a slot
    pub(super) fn shape(
        services: Services<'_>,
        text: &str,
        style: &Arc<ComputedStyle>,
    ) -> Result<ShapedLine> {
        let style = normal_style(services.fonts, style);
        let line = services.fonts.shape_line(services.ctx, text, &style)?;
        Ok(ShapedLine::clone(&line))
    }

    /// The citations in some pieces of a paragraph if no page number of them is known and
    /// nothing else in them concerns the page: no id, marker or container
    pub(super) fn all_missing(
        &self,
        paragraph: &Paragraph,
        pieces: Range<usize>,
    ) -> Option<Vec<(Slot, Arc<ComputedStyle>)>> {
        self.references?;
        let mut missing = Vec::new();
        for piece in paragraph.text.pieces.get(pieces).unwrap_or_default() {
            match piece.kind {
                InlineKind::Text => {}
                InlineKind::Slot(slot)
                    if slot != Slot::PageNumber
                        && self.text(slot, &piece.frame.style).is_none() =>
                {
                    missing.push((slot, Arc::clone(&piece.frame.style)));
                }
                _ => return None,
            }
            let mut frames = successors(Some(&piece.frame), |frame| frame.around());
            if frames.any(|frame| !frame.anchors.is_empty()) {
                return None;
            }
        }
        (!missing.is_empty()).then_some(missing)
    }

    /// The citations in some pieces of a paragraph whose page is not known, also those that
    /// a leader repeats
    pub(super) fn missing(
        &self,
        paragraph: &Paragraph,
        pieces: Range<usize>,
    ) -> Vec<(Slot, Arc<ComputedStyle>)> {
        let mut missing = Vec::new();
        // A leader in a leader is left out, so this is not deep.
        let mut open = vec![(paragraph, pieces)];
        while let Some((paragraph, pieces)) = open.pop() {
            for piece in paragraph.text.pieces.get(pieces).unwrap_or_default() {
                match (piece.kind, piece.object.as_deref()) {
                    (InlineKind::Slot(slot @ (Slot::Citation(_) | Slot::CitationLast(_))), _) => {
                        let style = &piece.frame.style;
                        if self.references.is_some() && self.text(slot, style).is_none() {
                            missing.push((slot, Arc::clone(style)));
                        }
                    }
                    (_, Some(Object::Content(content, _))) => {
                        open.push((content, 0..content.text.pieces.len()));
                    }
                    _ => {}
                }
            }
        }
        missing
    }
}
