//! Properties that change nothing yet, so that nobody waits for their effect in vain

use fop_context::{Event, Severity};
use fop_core::style::{
    AutoLength, ContentSize, MediaUsage, RelativePosition, RenderingIntent, ScalingMethod,
    ShowDestination,
};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree};
use fop_types::{DiagnosticCode, Length, Result};

use crate::Services;

type Asks = fn(&FoNode) -> bool;

/// A property, and whether an object would look different with it
const PROPERTIES: [(&str, Asks); 20] = [
    ("hyphenate", |node| {
        is_text(node) && node.style.language.hyphenate
    }),
    ("font-size-adjust", |node| {
        is_text(node) && node.style.font.size_adjust.is_some()
    }),
    ("score-spaces", |node| {
        is_text(node) && !node.style.text.score_spaces
    }),
    ("text-shadow", |node| {
        !node.style.inline.text_shadow.is_empty()
    }),
    ("relative-position", |node| is_moved(&node.style)),
    ("text-decoration=\"blink\"", |node| {
        is_text(node) && node.style.text.decoration.blink
    }),
    ("glyph-orientation-horizontal", |node| {
        is_text(node) && node.style.language.glyph_orientation_horizontal != 0.0
    }),
    ("scaling-method", |node| {
        node.style.graphic.scaling_method != ScalingMethod::Auto
    }),
    ("allowed-width-scale", |node| {
        let style = &node.style;
        is_fitted(node, style.graphic.content_width)
            && !style.miscellaneous.allowed_width_scale.is_empty()
    }),
    ("allowed-height-scale", |node| {
        let style = &node.style;
        is_fitted(node, style.graphic.content_height)
            && !style.miscellaneous.allowed_height_scale.is_empty()
    }),
    ("show-destination", |node| {
        node.style.semantics.show_destination == ShowDestination::New
    }),
    ("indicate-destination", |node| {
        node.style.semantics.indicate_destination
    }),
    ("destination-placement-offset", |node| {
        node.style.semantics.destination_placement_offset != Length::ZERO
    }),
    ("target-processing-context", |node| {
        node.style.semantics.target_processing_context.is_some()
    }),
    ("target-presentation-context", |node| {
        node.style.semantics.target_presentation_context.is_some()
    }),
    ("target-stylesheet", |node| {
        node.style.semantics.target_stylesheet.is_some()
    }),
    ("rendering-intent", |node| {
        node.style.semantics.rendering_intent != RenderingIntent::Auto
    }),
    ("media-usage", |node| {
        let usage = node.style.page.media_usage;
        !matches!(usage, MediaUsage::Auto | MediaUsage::Paginate)
    }),
    ("role", |node| node.style.semantics.role.is_some()),
    ("source-document", |node| {
        node.style.semantics.source_document.is_some()
    }),
];

fn is_text(node: &FoNode) -> bool {
    matches!(node.data, FoNodeData::Text(_))
}

/// Whether a graphic is scaled to the room that it has
fn is_fitted(node: &FoNode, size: ContentSize) -> bool {
    let is_graphic = matches!(
        node.data,
        FoNodeData::ExternalGraphic { .. } | FoNodeData::InstreamForeignObject { .. }
    );
    let is_open = matches!(size, ContentSize::Auto | ContentSize::Length(_));
    is_graphic && !is_open
}

fn is_moved(style: &ComputedStyle) -> bool {
    let place = &style.position;
    let sides = [&place.top, &place.right, &place.bottom, &place.left];
    let is_zero = |side: &&AutoLength| match side {
        AutoLength::Auto => true,
        AutoLength::Length(length) => length.resolve(Length::from_pt(1000.0)) == Length::ZERO,
    };
    place.relative == RelativePosition::Relative && !sides.iter().all(is_zero)
}

/// A property that would give a bookmark another look than those around it
fn look(tree: &FoTree, bookmark: &FoNode) -> Option<&'static str> {
    let around = &tree.get(bookmark.parent()?)?.style;
    let own = &bookmark.style;
    match bookmark.data {
        FoNodeData::BookmarkTitle if own.text.color != around.text.color => Some("color"),
        FoNodeData::BookmarkTitle if own.font.weight != around.font.weight => Some("font-weight"),
        FoNodeData::BookmarkTitle if own.font.style != around.font.style => Some("font-style"),
        _ => None,
    }
}

/// Whether the parser has already said that an object has no effect
pub fn is_reported(object: &FoNodeData) -> bool {
    matches!(
        object,
        FoNodeData::ChangeBarBegin { .. }
            | FoNodeData::ChangeBarEnd { .. }
            | FoNodeData::RetrieveTableMarker { .. }
            | FoNodeData::ScalingValueCitation { .. }
            | FoNodeData::UnsupportedElement { .. }
    )
}

/// Reports each of these properties at the first object that has it.
pub fn report(tree: &FoTree, services: Services<'_>) -> Result<()> {
    let mut open: Vec<_> = PROPERTIES.iter().collect();
    let mut is_title_new = true;
    for (_, node) in tree.iter() {
        let mut found = Vec::new();
        open.retain(|(name, asks)| {
            let is_new = asks(node);
            if is_new {
                found.push(*name);
            }
            !is_new
        });
        if let Some(name) = look(tree, node).filter(|_| is_title_new) {
            is_title_new = false;
            found.push(name);
        }
        for name in found {
            // Texts have the place of the object around them.
            let around = node.parent().and_then(|parent| tree.get(parent));
            let object = if is_text(node) { around } else { Some(node) };
            let message = match node.data {
                FoNodeData::BookmarkTitle => {
                    format!("{name} of fo:bookmark-title has no effect yet")
                }
                _ => format!("{name} has no effect yet"),
            };
            let property = name.split('=').next().unwrap_or(name);
            let id = DiagnosticCode::UnsupportedPropertyValue.event_id();
            let event = Event::new(id, Severity::Warning, message).with_param("property", property);
            let place = object.map(|object| object.location);
            services.ctx.report(match place {
                Some(place) => event.at(place),
                None => event,
            })?;
        }
    }
    Ok(())
}
