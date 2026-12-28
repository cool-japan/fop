//! Page numbers and citations inside of lines
//!
//! A line is broken with reserved text in the place of a number. When the page is known,
//! the number takes that place, and the rest of the line moves up or takes the room.

use super::items::Slot;
use crate::flow::style::TextStyles;
use crate::Services;
use fop_core::{ComputedStyle, Result};
use fop_fonts::ShapedLine;
use std::sync::Arc;

/// What is known of page numbers when a line is placed
#[derive(Clone, Copy, Debug, Default)]
pub struct Numbers<'n> {
    /// The number of the page that the line is on, with prefix and suffix
    pub page: &'n str,
}

impl<'n> Numbers<'n> {
    /// The text for a slot; `None` if it is not known, so that the room stays empty
    #[must_use]
    pub fn text(&self, slot: Slot) -> Option<&'n str> {
        match slot {
            Slot::PageNumber => Some(self.page),
            Slot::Citation(_) | Slot::CitationLast(_) => None,
        }
    }

    /// The glyphs for a slot
    pub(super) fn shape(
        &self,
        services: Services<'_>,
        slot: Slot,
        style: &Arc<ComputedStyle>,
    ) -> Result<Option<ShapedLine>> {
        let Some(text) = self.text(slot) else {
            return Ok(None);
        };
        let style = TextStyles::default().get(services.fonts, style).normal;
        let line = services.fonts.shape_line(services.ctx, text, &style)?;
        Ok(Some(ShapedLine::clone(&line)))
    }
}
