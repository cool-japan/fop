//! Properties that change nothing yet, so that nobody waits for their effect in vain

use fop_context::{Event, Severity};
use fop_core::style::{AutoLength, RelativePosition};
use fop_core::{ComputedStyle, FoNode, FoNodeData, FoTree};
use fop_types::{DiagnosticCode, Length, Result};

use crate::Services;

type Asks = fn(&FoNode) -> bool;

/// A property, and whether an object would look different with it
const PROPERTIES: [(&str, Asks); 5] = [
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
];

fn is_text(node: &FoNode) -> bool {
    matches!(node.data, FoNodeData::Text(_))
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
    for (_, node) in tree.iter() {
        let mut found = Vec::new();
        open.retain(|(name, asks)| {
            let is_new = asks(node);
            if is_new {
                found.push(*name);
            }
            !is_new
        });
        for name in found {
            // Texts have the place of the object around them.
            let around = node.parent().and_then(|parent| tree.get(parent));
            let object = if is_text(node) { around } else { Some(node) };
            let message = format!("{name} has no effect yet");
            let id = DiagnosticCode::UnsupportedPropertyValue.event_id();
            let event = Event::new(id, Severity::Warning, message).with_param("property", name);
            let place = object.map(|object| object.location);
            services.ctx.report(match place {
                Some(place) => event.at(place),
                None => event,
            })?;
        }
    }
    Ok(())
}
