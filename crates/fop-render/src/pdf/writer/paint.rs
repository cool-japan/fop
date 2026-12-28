//! Painting of the areas of a page.

use super::fonts::TextFonts;
use super::links::link_destination;
use super::text::{paint_text, TextBox};
use crate::pdf::document::{LinkDestination, PdfPage};
use crate::pdf::image::ImageUse;
use crate::visible_background;
use fop_layout::area::{Area, TraitSet};
use fop_layout::{AreaId, AreaTree, AreaType};
use fop_types::{Length, Result};
use std::collections::HashMap;

/// Paints areas with the resources that were collected for them. The standard
/// and the streaming renderer share it, so that their pages look the same.
pub(in crate::pdf) struct PagePainter<'a> {
    pub(in crate::pdf) area_tree: &'a AreaTree,
    /// The images of areas
    pub(in crate::pdf) images: &'a HashMap<AreaId, ImageUse>,
    /// Index of the graphics state with the opacity of an area
    pub(in crate::pdf) opacities: &'a HashMap<AreaId, usize>,
    pub(in crate::pdf) fonts: &'a TextFonts,
}

/// An area with the distance of its upper left corner from that of the page and
/// of its lower left corner from that of the page.
struct Placed<'a> {
    area: &'a Area,
    x: Length,
    y: Length,
    bottom: Length,
}

impl PagePainter<'_> {
    /// Paint the page `page_id`.
    pub(in crate::pdf) fn page(&self, page_id: AreaId) -> Result<PdfPage> {
        let node = self
            .area_tree
            .get(page_id)
            .ok_or_else(|| fop_types::FopError::Generic("Page not found".to_string()))?;
        let mut page = PdfPage::new(node.area.width(), node.area.height());
        self.children(&mut page, page_id, Length::ZERO, Length::ZERO)?;
        Ok(page)
    }

    /// Paint the children of `parent`, whose upper left corner is at `x`, `y`.
    fn children(&self, page: &mut PdfPage, parent: AreaId, x: Length, y: Length) -> Result<()> {
        for id in self.area_tree.children(parent) {
            let Some(node) = self.area_tree.get(id) else {
                continue;
            };
            let area = &node.area;
            let (x, y) = (x + area.geometry.x, y + area.geometry.y);
            let placed = Placed {
                area,
                x,
                y,
                bottom: page.height - y - area.height(),
            };
            self.area(page, id, &placed)?;
        }
        Ok(())
    }

    fn area(&self, page: &mut PdfPage, id: AreaId, placed: &Placed) -> Result<()> {
        let &Placed { area, x, y, bottom } = placed;
        let traits = &area.traits;
        let clips = traits.overflow.is_some_and(|o| o.clips_content());
        if clips {
            page.save_clip_state(x, bottom, area.width(), area.height())?;
        }
        // Opacity covers everything the area paints, its descendants included.
        let opacity = self.opacities.get(&id).copied();
        if let Some(state) = opacity {
            page.begin_opacity(state);
        }
        if let Some(colour) = visible_background(traits) {
            page.add_background_with_radius(
                x,
                bottom,
                area.width(),
                area.height(),
                colour,
                traits.border_radius,
            );
        }
        if let (Some(widths), Some(colours), Some(styles)) = (
            traits.border_width,
            traits.border_color,
            traits.border_style,
        ) {
            page.add_borders_with_radius(
                x,
                bottom,
                area.width(),
                area.height(),
                widths,
                colours,
                styles,
                traits.border_radius,
            );
        }

        match (area.area_type, traits.is_leader.as_deref()) {
            (AreaType::Text | AreaType::Inline, Some("rule")) => rule(page, placed),
            (AreaType::Text | AreaType::Inline, Some("space")) => {}
            // The layout has filled a leader of dots with text.
            (AreaType::Text, _) => self.text(page, placed),
            (AreaType::Inline, _) => {
                link(page, traits, x, bottom, area.width(), area.height());
                self.children(page, id, x, y)?;
            }
            (AreaType::Viewport, _) => {
                if let Some(&image) = self.images.get(&id) {
                    page.add_turned_image(image, x, bottom, area.width(), area.height());
                }
                self.children(page, id, x, y)?;
            }
            _ => self.children(page, id, x, y)?,
        }

        if opacity.is_some() {
            page.end_opacity();
        }
        if clips {
            page.restore_clip_state()?;
        }
        Ok(())
    }

    fn text(&self, page: &mut PdfPage, placed: &Placed) {
        let &Placed { area, x, y, bottom } = placed;
        let (Some(text), Some(font)) = (area.text_content(), self.fonts.get(&area.traits)) else {
            return;
        };
        let text_box = TextBox {
            left: x.to_pt(),
            top: (page.height - y).to_pt(),
            width: area.width().to_pt(),
            height: area.height().to_pt(),
        };
        let width = paint_text(page, text, text_box, &area.traits, font);
        // The area can be as wide as the block, the link is not.
        if width > 0.0 {
            let width = Length::from_pt(width);
            link(page, &area.traits, x, bottom, width, area.height());
        }
    }
}

/// Make a rectangle of the page a link if the traits have a destination.
fn link(
    page: &mut PdfPage,
    traits: &TraitSet,
    x: Length,
    bottom: Length,
    width: Length,
    height: Length,
) {
    let Some(destination) = traits.link_destination.as_deref().map(link_destination) else {
        return;
    };
    if matches!(&destination, LinkDestination::External(uri) | LinkDestination::Internal(uri) if uri.is_empty())
    {
        log::warn!("a link without a destination is left out");
        return;
    }
    page.add_link_annotation(x, bottom, width, height, destination);
}

/// Paint a leader that is a line in the middle of its area.
fn rule(page: &mut PdfPage, placed: &Placed) {
    let traits = &placed.area.traits;
    let thickness = traits.rule_thickness.unwrap_or(Length::from_pt(0.5));
    let above = (placed.area.height() - thickness) / 2;
    page.add_rule(
        placed.x,
        page.height - placed.y - above - thickness,
        placed.area.width(),
        thickness,
        traits.color.unwrap_or(fop_types::Color::BLACK),
        traits.rule_style.as_deref().unwrap_or("solid"),
    );
}
