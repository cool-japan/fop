//! Lets the layout engines, which read property lists, lay out a tree of
//! computed styles
//!
//! This is temporary: once the engines read [`ComputedStyle`] themselves, the
//! module goes away together with `fop_core::legacy`. Until then every node of
//! the [`FoTree`] becomes the node with the same [`NodeId`] in a [`FoArena`],
//! with the property values in the form that the engines look for.

use fop_core::legacy::{self, FoArena, FoNode, FoNodeData, PropertyId as P, PropertyList};
use fop_core::legacy::{NodeId, PropertyValue};
use fop_core::style::{
    AutoLength, BaselineShift, BorderStyle, Break, Clear, ColumnWidth, ComputedStyle, ContentSize,
    DisplayAlign, Float, FontStretch, FontStyle, FontVariant, Keep, KeepStrength, Keyword,
    LengthPercent, LineHeight, Overflow, PageSize, Spacing, Span, TableLayout, TextAlign,
    TextAlignLast, TextTransform, WritingMode,
};
use fop_core::FoTree;
use fop_types::{Length, Percentage};
use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;

/// The tree that the engines work on
#[doc(hidden)]
#[derive(Clone)]
pub enum Input<'t> {
    Borrowed(&'t FoArena<'t>),
    Converted(Arc<FoArena<'static>>),
}

impl Input<'_> {
    pub(super) fn arena(&self) -> &FoArena<'_> {
        match self {
            Self::Borrowed(arena) => arena,
            Self::Converted(arena) => arena,
        }
    }
}

/// What the engines can lay out: an [`FoTree`]
///
/// [`FoArena`] is there for the tests that build trees by hand.
#[doc(hidden)]
pub trait LayoutInput {
    fn input(&self) -> Input<'_>;
}

impl LayoutInput for FoArena<'_> {
    fn input(&self) -> Input<'_> {
        Input::Borrowed(self)
    }
}

impl LayoutInput for FoTree {
    fn input(&self) -> Input<'_> {
        Input::Converted(Arc::new(convert(self)))
    }
}

/// How the start or end indents of the children of a node relate to those that
/// the engine works with
#[derive(Clone, Copy, Default)]
struct Indent {
    /// What is added to a computed indent
    offset: LengthPercent,
    /// The indent that the area of the parent has already
    applied: LengthPercent,
}

/// What a node leaves to its children
#[derive(Clone, Copy, Default)]
struct Indents {
    start: Indent,
    end: Indent,
}

fn convert(tree: &FoTree) -> FoArena<'static> {
    let retrieved = styles_in_markers(tree);
    let mut arena = FoArena::with_capacity(tree.len());
    // Parents come before their children.
    let mut indents: Vec<Indents> = Vec::with_capacity(tree.len());
    for (id, node) in tree.iter() {
        let style = retrieved.get(&id).unwrap_or(&node.style);
        let inherited = node
            .parent()
            .and_then(|parent| indents.get(parent.index()))
            .copied()
            .unwrap_or_default();
        let mut properties = PropertyList::new();
        indents.push(convert_indents(
            &node.data,
            style,
            inherited,
            &mut properties,
        ));
        if let fop_core::FoNodeData::Flow { .. } = node.data {
            let body = node
                .parent()
                .and_then(|sequence| region_body(tree, sequence));
            set_columns(body.unwrap_or(ComputedStyle::initial()), &mut properties);
        }
        let mut converted =
            FoNode::new_with_id(convert_data(&node.data, style, properties), node.id.clone());
        converted.parent = node.parent();
        converted.first_child = node.first_child();
        converted.next_sibling = node.next_sibling();
        arena.add_node(converted);
    }
    *arena.id_registry_mut() = tree.id_registry().clone();
    arena
}

/// The style of the `fo:region-body` on the first page of a page sequence
fn region_body(tree: &FoTree, sequence: NodeId) -> Option<&Arc<ComputedStyle>> {
    use fop_core::FoNodeData as D;
    let D::PageSequence { master_reference } = &tree.get(sequence)?.data else {
        return None;
    };
    let master = |name: &str| {
        let mut nodes = tree.iter();
        nodes.find(|(_, node)| match &node.data {
            D::SimplePageMaster { master_name } | D::PageSequenceMaster { master_name } => {
                master_name == name
            }
            _ => false,
        })
    };
    let (mut id, node) = master(master_reference)?;
    if let D::PageSequenceMaster { .. } = node.data {
        let specifier = tree.children(id).next()?;
        let mut references = std::iter::once(specifier).chain(tree.children(specifier));
        id = references.find_map(|id| match &tree.get(id)?.data {
            D::SinglePageMasterReference { master_reference }
            | D::RepeatablePageMasterReference {
                master_reference, ..
            }
            | D::ConditionalPageMasterReference {
                master_reference, ..
            } => master(master_reference).map(|(id, _)| id),
            _ => None,
        })?;
    }
    let mut regions = tree.children(id).filter_map(|id| tree.get(id));
    regions
        .find(|region| matches!(region.data, D::RegionBody { .. }))
        .map(|region| &region.style)
}

/// The engine looks for the columns of a region on the flow.
fn set_columns(region: &ComputedStyle, properties: &mut PropertyList<'static>) {
    let count = i32::try_from(region.page.column_count).unwrap_or(i32::MAX);
    properties.set(P::ColumnCount, PropertyValue::Integer(count));
    if let Some(gap) = region.page.column_gap.as_length() {
        properties.set(P::ColumnGap, PropertyValue::Length(gap));
    }
}

/// The styles of the content of markers. A marker that is retrieved in several
/// places has the styles of the first one; the arena has room for only one.
fn styles_in_markers(tree: &FoTree) -> HashMap<NodeId, Arc<ComputedStyle>> {
    use fop_core::FoNodeData as D;
    let mut retrievers: HashMap<&str, NodeId> = HashMap::new();
    for (id, node) in tree.iter() {
        if let D::RetrieveMarker {
            retrieve_class_name,
            ..
        } = &node.data
        {
            retrievers.entry(retrieve_class_name).or_insert(id);
        }
    }
    let mut styles = HashMap::new();
    for (id, node) in tree.iter() {
        if let D::Marker { marker_class_name } = &node.data {
            if let Some(retriever) = retrievers.get(marker_class_name.as_str()) {
                styles.extend(tree.retrieved_styles(id, *retriever));
            }
        }
    }
    styles
}

// ── indents ─────────────────────────────────────────────────────────────────

fn plus(a: LengthPercent, b: LengthPercent) -> LengthPercent {
    let base = if a.percent == 0.0 { b.base } else { a.base };
    LengthPercent::new(a.length + b.length, a.percent + b.percent, base)
}

fn minus(value: LengthPercent) -> LengthPercent {
    LengthPercent::new(Length::ZERO - value.length, -value.percent, value.base)
}

/// Sets the indents of a node, and gives those that its children start from.
///
/// Computed indents are measured from the nearest reference area. The engine
/// moves an area by an indent that is set on its node, in relation to the one
/// of the nearest ancestor that has any, and places the parts of a list itself.
fn convert_indents(
    data: &fop_core::FoNodeData,
    style: &ComputedStyle,
    inherited: Indents,
    properties: &mut PropertyList<'static>,
) -> Indents {
    use fop_core::FoNodeData as D;
    let stacking = &style.stacking;
    let start = plus(stacking.start_indent, inherited.start.offset);
    let end = plus(stacking.end_indent, inherited.end.offset);
    let zero_at = |computed| Indent {
        offset: minus(computed),
        applied: LengthPercent::ZERO,
    };
    match data {
        D::Block | D::BlockContainer | D::ListBlock => {
            let mut apply = |id, value: LengthPercent, inherited: Indent| {
                let length = value.as_length().filter(|_| value != inherited.applied);
                let Some(length) = length else {
                    return inherited;
                };
                properties.set(id, PropertyValue::Length(length));
                Indent {
                    applied: value,
                    // Indents are measured from the container.
                    offset: if *data == D::BlockContainer {
                        value
                    } else {
                        inherited.offset
                    },
                }
            };
            Indents {
                start: apply(P::StartIndent, start, inherited.start),
                end: apply(P::EndIndent, end, inherited.end),
            }
        }
        // The engine puts the label at the start edge of the list.
        D::ListItemLabel => Indents {
            start: zero_at(stacking.start_indent),
            end: zero_at(stacking.end_indent),
        },
        D::ListItemBody => Indents {
            start: match start.as_length() {
                Some(length) => {
                    properties.set(P::StartIndent, PropertyValue::Length(length));
                    Indent {
                        applied: start,
                        ..inherited.start
                    }
                }
                None => zero_at(stacking.start_indent),
            },
            end: zero_at(stacking.end_indent),
        },
        // Reference areas; the engine places their content at the edges.
        D::TableCell | D::Flow { .. } | D::StaticContent { .. } => Indents::default(),
        _ => inherited,
    }
}

// ── nodes ───────────────────────────────────────────────────────────────────

fn convert_data(
    data: &fop_core::FoNodeData,
    style: &ComputedStyle,
    mut properties: PropertyList<'static>,
) -> FoNodeData<'static> {
    use fop_core::FoNodeData as D;
    let content_size = |size: ContentSize| match size {
        ContentSize::Auto => None,
        ContentSize::ScaleToFit => Some("scale-to-fit".to_string()),
        ContentSize::ScaleDownToFit => Some("scale-down-to-fit".to_string()),
        ContentSize::ScaleUpToFit => Some("scale-up-to-fit".to_string()),
        ContentSize::Length(size) => Some(match size.as_length() {
            Some(length) => format!("{}pt", length.to_pt()),
            None => format!("{}%", size.percent),
        }),
    };
    if !matches!(data, D::Text(_)) {
        convert_style(data, style, &mut properties);
    }
    match data {
        D::Root => FoNodeData::Root,
        D::LayoutMasterSet => FoNodeData::LayoutMasterSet,
        D::SimplePageMaster { master_name } => FoNodeData::SimplePageMaster {
            master_name: master_name.clone(),
            properties,
        },
        D::RepeatablePageMasterAlternatives { maximum_repeats } => {
            FoNodeData::RepeatablePageMasterAlternatives {
                maximum_repeats: *maximum_repeats,
            }
        }
        D::ConditionalPageMasterReference {
            master_reference,
            page_position,
            odd_or_even,
            blank_or_not_blank,
        } => FoNodeData::ConditionalPageMasterReference {
            master_reference: master_reference.clone(),
            page_position: *page_position,
            odd_or_even: *odd_or_even,
            blank_or_not_blank: *blank_or_not_blank,
        },
        D::SinglePageMasterReference { master_reference } => {
            FoNodeData::SinglePageMasterReference {
                master_reference: master_reference.clone(),
            }
        }
        D::RepeatablePageMasterReference {
            master_reference,
            maximum_repeats,
        } => FoNodeData::RepeatablePageMasterReference {
            master_reference: master_reference.clone(),
            maximum_repeats: *maximum_repeats,
        },
        D::RegionBody { .. } => FoNodeData::RegionBody { properties },
        D::RegionBefore { .. } => FoNodeData::RegionBefore { properties },
        D::RegionAfter { .. } => FoNodeData::RegionAfter { properties },
        D::RegionStart { .. } => FoNodeData::RegionStart { properties },
        D::RegionEnd { .. } => FoNodeData::RegionEnd { properties },
        D::PageSequence { master_reference } => FoNodeData::PageSequence {
            master_reference: master_reference.clone(),
            format: style.page.format.to_string(),
            grouping_separator: style.page.grouping_separator,
            grouping_size: style.page.grouping_size.map(|size| size as usize),
            properties,
        },
        D::Flow { flow_name } => FoNodeData::Flow {
            flow_name: flow_name.clone(),
            properties,
        },
        D::StaticContent { flow_name } => FoNodeData::StaticContent {
            flow_name: flow_name.clone(),
            properties,
        },
        D::Block => FoNodeData::Block { properties },
        D::Inline => FoNodeData::Inline { properties },
        D::ListBlock => FoNodeData::ListBlock { properties },
        D::ListItem => FoNodeData::ListItem { properties },
        D::ListItemLabel => FoNodeData::ListItemLabel { properties },
        D::ListItemBody => FoNodeData::ListItemBody { properties },
        D::Table => FoNodeData::Table { properties },
        D::TableColumn => FoNodeData::TableColumn { properties },
        D::TableHeader => FoNodeData::TableHeader { properties },
        D::TableFooter => FoNodeData::TableFooter { properties },
        D::TableBody => FoNodeData::TableBody { properties },
        D::TableRow => FoNodeData::TableRow { properties },
        D::TableCell => FoNodeData::TableCell { properties },
        D::ExternalGraphic { src } => FoNodeData::ExternalGraphic {
            src: src.clone(),
            content_width: content_size(style.graphic.content_width),
            content_height: content_size(style.graphic.content_height),
            scaling: Some(style.graphic.scaling.as_str().to_string()),
            properties,
        },
        D::InstreamForeignObject { foreign_xml } => FoNodeData::InstreamForeignObject {
            content_width: content_size(style.graphic.content_width),
            content_height: content_size(style.graphic.content_height),
            scaling: Some(style.graphic.scaling.as_str().to_string()),
            foreign_xml: foreign_xml.clone(),
            properties,
        },
        D::BasicLink {
            internal_destination,
            external_destination,
        } => FoNodeData::BasicLink {
            internal_destination: internal_destination.clone(),
            external_destination: external_destination.clone(),
            properties,
        },
        D::BookmarkTree => FoNodeData::BookmarkTree { properties },
        D::Bookmark {
            internal_destination,
            external_destination,
        } => FoNodeData::Bookmark {
            internal_destination: internal_destination.clone(),
            external_destination: external_destination.clone(),
            properties,
        },
        D::BookmarkTitle => FoNodeData::BookmarkTitle { properties },
        D::PageNumberCitation { ref_id } => FoNodeData::PageNumberCitation {
            ref_id: ref_id.clone(),
            properties,
        },
        D::PageNumberCitationLast { ref_id } => FoNodeData::PageNumberCitationLast {
            ref_id: ref_id.clone(),
            properties,
        },
        D::Leader => FoNodeData::Leader { properties },
        D::Marker { marker_class_name } => FoNodeData::Marker {
            marker_class_name: marker_class_name.clone(),
            properties,
        },
        D::RetrieveMarker {
            retrieve_class_name,
            retrieve_position,
            retrieve_boundary,
        } => {
            let boundary = match retrieve_boundary {
                legacy::RetrieveBoundary::Page => "page",
                legacy::RetrieveBoundary::PageSequence => "page-sequence",
                legacy::RetrieveBoundary::Document => "document",
            };
            properties.set(P::RetrieveBoundary, word(boundary));
            FoNodeData::RetrieveMarker {
                retrieve_class_name: retrieve_class_name.clone(),
                retrieve_position: *retrieve_position,
                properties,
            }
        }
        D::Footnote => FoNodeData::Footnote { properties },
        D::FootnoteBody => FoNodeData::FootnoteBody { properties },
        D::Float => FoNodeData::Float { properties },
        D::PageNumber => FoNodeData::PageNumber { properties },
        D::BlockContainer => FoNodeData::BlockContainer { properties },
        D::InlineContainer => FoNodeData::InlineContainer { properties },
        D::TableAndCaption => FoNodeData::TableAndCaption { properties },
        D::TableCaption => FoNodeData::TableCaption { properties },
        D::PageSequenceMaster { master_name } => FoNodeData::PageSequenceMaster {
            master_name: master_name.clone(),
        },
        D::Declarations => FoNodeData::Declarations,
        D::ColorProfile {
            src,
            color_profile_name,
        } => FoNodeData::ColorProfile {
            src: src.clone(),
            color_profile_name: color_profile_name.clone(),
        },
        D::Title => FoNodeData::Title { properties },
        D::PageSequenceWrapper => FoNodeData::PageSequenceWrapper { properties },
        D::RetrieveTableMarker {
            retrieve_class_name,
        } => FoNodeData::RetrieveTableMarker {
            retrieve_class_name: retrieve_class_name.clone(),
            properties,
        },
        D::FolioPrefix => FoNodeData::FolioPrefix { properties },
        D::FolioSuffix => FoNodeData::FolioSuffix { properties },
        D::ScalingValueCitation { ref_id } => FoNodeData::ScalingValueCitation {
            ref_id: ref_id.clone(),
            properties,
        },
        D::UnsupportedElement {
            element_name,
            attributes,
        } => FoNodeData::UnsupportedElement {
            element_name: element_name.clone(),
            attributes: attributes.clone(),
            properties,
        },
        D::MultiSwitch => FoNodeData::MultiSwitch { properties },
        D::MultiCase { starting_state } => FoNodeData::MultiCase {
            starting_state: starting_state.clone(),
            properties,
        },
        D::MultiToggle => FoNodeData::MultiToggle { properties },
        D::MultiProperties => FoNodeData::MultiProperties { properties },
        D::MultiPropertySet => FoNodeData::MultiPropertySet { properties },
        D::Wrapper => FoNodeData::Wrapper { properties },
        D::Character { character } => FoNodeData::Character {
            character: *character,
            properties,
        },
        D::BidiOverride => FoNodeData::BidiOverride {
            direction: style.language.direction.as_str().to_string(),
            properties,
        },
        D::InitialPropertySet => FoNodeData::InitialPropertySet { properties },
        D::ChangeBarBegin { change_bar_class } => FoNodeData::ChangeBarBegin {
            change_bar_class: change_bar_class.clone(),
            properties,
        },
        D::ChangeBarEnd { change_bar_class } => FoNodeData::ChangeBarEnd {
            change_bar_class: change_bar_class.clone(),
        },
        D::Text(text) => FoNodeData::Text(text.clone()),
    }
}

// ── values ──────────────────────────────────────────────────────────────────

fn word(word: &'static str) -> PropertyValue {
    PropertyValue::String(Cow::Borrowed(word))
}

/// A length without a percentage
fn fixed(length: AutoLength) -> Option<Length> {
    length.given().and_then(LengthPercent::as_length)
}

/// The engine has one strength for pages and columns.
fn keep(keep: Keep) -> Option<PropertyValue> {
    match keep.within_page.max(keep.within_column) {
        KeepStrength::Auto => None,
        KeepStrength::Integer(strength) => Some(PropertyValue::Integer(strength)),
        KeepStrength::Always => Some(word("always")),
    }
}

/// Sets what the engine reads of a style, except for the indents. A value equal
/// to what the engine assumes otherwise is left out.
fn convert_style(
    data: &fop_core::FoNodeData,
    style: &ComputedStyle,
    properties: &mut PropertyList<'static>,
) {
    use fop_core::FoNodeData as D;
    let mut set = |id, value: Option<PropertyValue>| {
        if let Some(value) = value {
            properties.set(id, value);
        }
    };
    let color = |color| Some(PropertyValue::Color(color));
    let length = |length: Length| (length != Length::ZERO).then_some(PropertyValue::Length(length));
    let writing_mode = style.language.writing_mode;

    // The engine takes these from the parent if they are not set.
    let font = &style.font;
    let families: Vec<&str> = font.family.iter().map(|family| family.as_str()).collect();
    set(
        P::FontFamily,
        Some(PropertyValue::String(Cow::Owned(families.join(", ")))),
    );
    set(P::FontSize, Some(PropertyValue::Length(font.size)));
    let weight = i32::from(font.weight);
    set(P::FontWeight, Some(PropertyValue::Integer(weight)));
    let slant = match font.style {
        FontStyle::Italic => 1,
        FontStyle::Oblique | FontStyle::Backslant => 2,
        FontStyle::Normal => 0,
    };
    set(P::FontStyle, Some(PropertyValue::Enum(slant)));
    let is_small_caps = font.variant == FontVariant::SmallCaps;
    set(P::FontVariant, is_small_caps.then(|| word("small-caps")));
    let is_stretched = font.stretch != FontStretch::Normal;
    set(
        P::FontStretch,
        is_stretched.then(|| word(font.stretch.as_str())),
    );

    let text = &style.text;
    set(P::Color, color(text.color));
    set(
        P::LineHeight,
        match text.line_height {
            LineHeight::Normal => None,
            LineHeight::Factor(factor) => Some(PropertyValue::Number(f64::from(factor))),
            LineHeight::Space(space) => space.optimum.as_length().map(PropertyValue::Length),
        },
    );
    let is_left_to_right = writing_mode != WritingMode::RlTb;
    let (start, end) = if is_left_to_right {
        ("left", "right")
    } else {
        ("right", "left")
    };
    let align = match text.align {
        TextAlign::Start => (!is_left_to_right).then_some(start),
        TextAlign::End => Some(end),
        other => Some(other.as_str()),
    };
    set(P::TextAlign, align.map(word));
    let align_last = match text.align_last {
        TextAlignLast::Relative => None,
        TextAlignLast::Start => Some(start),
        TextAlignLast::End => Some(end),
        other => Some(other.as_str()),
    };
    set(P::TextAlignLast, align_last.map(word));
    set(P::TextIndent, text.indent.as_length().and_then(length));
    let spacing = |spacing| match spacing {
        Spacing::Normal => None,
        Spacing::Space(space) => space.optimum.as_length().map(PropertyValue::Length),
    };
    set(P::LetterSpacing, spacing(text.letter_spacing));
    set(P::WordSpacing, spacing(text.word_spacing));
    let is_transformed = text.transform != TextTransform::None;
    set(
        P::TextTransform,
        is_transformed.then(|| word(text.transform.as_str())),
    );

    let language = &style.language;
    let tag = language.language.as_ref().map(|language_code| {
        let parts = [&language.script, &language.country];
        let parts = parts.into_iter().flatten();
        parts.fold(language_code.to_string(), |tag, part| {
            format!("{tag}-{part}")
        })
    });
    set(
        P::XmlLang,
        tag.map(|tag| PropertyValue::String(Cow::Owned(tag))),
    );
    set(
        P::Hyphenate,
        Some(PropertyValue::Boolean(language.hyphenate)),
    );
    let count = |count| {
        Some(PropertyValue::Integer(
            i32::try_from(count).unwrap_or(i32::MAX),
        ))
    };
    set(
        P::HyphenationPushCharacterCount,
        count(language.hyphenation_push_character_count),
    );
    set(
        P::HyphenationRemainCharacterCount,
        count(language.hyphenation_remain_character_count),
    );
    let is_default = writing_mode == WritingMode::LrTb;
    set(
        P::WritingMode,
        (!is_default).then(|| word(writing_mode.as_str())),
    );
    set(P::Direction, Some(word(language.direction.as_str())));

    let stacking = &style.stacking;
    set(P::Orphans, count(stacking.orphans));
    set(P::Widows, count(stacking.widows));
    set(P::KeepTogether, keep(stacking.keep_together));
    let is_aligned = stacking.display_align != DisplayAlign::Auto;
    set(
        P::DisplayAlign,
        is_aligned.then(|| word(stacking.display_align.as_str())),
    );

    let breaks = &style.breaks;
    set(P::KeepWithNext, keep(breaks.keep_with_next));
    set(P::KeepWithPrevious, keep(breaks.keep_with_previous));
    let page_break = |value: Break| (value != Break::Auto).then(|| word(value.as_str()));
    set(P::BreakBefore, page_break(breaks.before));
    set(P::BreakAfter, page_break(breaks.after));
    set(P::Span, (breaks.span == Span::All).then(|| word("all")));

    let margin = &style.margin;
    let space = |value: LengthPercent| value.as_length().and_then(length);
    set(P::SpaceBefore, space(margin.space_before.optimum));
    set(P::SpaceAfter, space(margin.space_after.optimum));

    // Whatever the writing mode is, the engine works with the sides of the page.
    let border = &style.border;
    let sides = border.sides.physical(writing_mode);
    let ids = [
        (P::BorderTopStyle, P::BorderTopWidth, P::BorderTopColor),
        (
            P::BorderRightStyle,
            P::BorderRightWidth,
            P::BorderRightColor,
        ),
        (
            P::BorderBottomStyle,
            P::BorderBottomWidth,
            P::BorderBottomColor,
        ),
        (P::BorderLeftStyle, P::BorderLeftWidth, P::BorderLeftColor),
    ];
    for (side, (style, width, side_color)) in sides.into_iter().zip(ids) {
        // Zero if there is no style; the engine would assume `medium`.
        let side_width = side.width.length.as_length().unwrap_or(Length::ZERO);
        set(width, Some(PropertyValue::Length(side_width)));
        if side.style != BorderStyle::None {
            set(style, Some(word(side.style.as_str())));
            set(side_color, color(side.color));
        }
    }
    let padding = border.padding.physical(writing_mode);
    let ids = [
        P::PaddingTop,
        P::PaddingRight,
        P::PaddingBottom,
        P::PaddingLeft,
    ];
    for (side, id) in padding.into_iter().zip(ids) {
        set(id, side.length.as_length().and_then(length));
    }
    let radii = border.radii;
    let (left, right) = (
        (radii.before_start, radii.after_start),
        (radii.before_end, radii.after_end),
    );
    let (left, right) = if is_left_to_right {
        (left, right)
    } else {
        (right, left)
    };
    set(P::XBorderBeforeStartRadius, length(left.0));
    set(P::XBorderBeforeEndRadius, length(right.0));
    set(P::XBorderAfterEndRadius, length(right.1));
    set(P::XBorderAfterStartRadius, length(left.1));

    let background = &style.background;
    set(P::BackgroundColor, color(background.color));
    let opacity = f64::from(background.opacity);
    set(
        P::Opacity,
        (opacity < 1.0).then_some(PropertyValue::Number(opacity)),
    );

    let dimensions = &style.dimensions;
    let (width, height) = if writing_mode.is_horizontal() {
        (
            &dimensions.inline_progression,
            &dimensions.block_progression,
        )
    } else {
        (
            &dimensions.block_progression,
            &dimensions.inline_progression,
        )
    };
    set(P::Width, fixed(width.optimum).map(PropertyValue::Length));
    set(P::Height, fixed(height.optimum).map(PropertyValue::Length));
    set(
        P::InlineProgressionDimension,
        fixed(dimensions.inline_progression.optimum).map(PropertyValue::Length),
    );
    set(
        P::Overflow,
        match dimensions.overflow {
            // Like `hidden`, with an error message in addition
            Overflow::Hidden | Overflow::ErrorIfOverflow => Some(word("hidden")),
            Overflow::Scroll => Some(word("scroll")),
            Overflow::Auto | Overflow::Visible | Overflow::Repeat => None,
        },
    );
    let clear = style.position.clear;
    let clear = match clear {
        Clear::Inside => Clear::Start,
        Clear::Outside => Clear::End,
        other => other,
    };
    set(
        P::Clear,
        (clear != Clear::None).then(|| word(clear.as_str())),
    );
    set(
        P::BaselineShift,
        match style.inline.baseline_shift {
            BaselineShift::Baseline => None,
            BaselineShift::Sub => Some(word("sub")),
            BaselineShift::Super => Some(word("super")),
            BaselineShift::Length(shift) => Some(PropertyValue::Length(shift)),
        },
    );
    let role = style.semantics.role.as_deref();
    set(
        P::Role,
        role.map(|role| PropertyValue::String(Cow::Owned(role.to_string()))),
    );

    // The rest matters only to certain objects.
    let page = &style.page;
    match data {
        D::SimplePageMaster { .. } => {
            let size = |size| match size {
                PageSize::Length(length) => Some(PropertyValue::Length(length)),
                PageSize::Auto | PageSize::Indefinite => None,
            };
            set(P::PageWidth, size(page.width));
            set(P::PageHeight, size(page.height));
        }
        D::RegionBefore { .. }
        | D::RegionAfter { .. }
        | D::RegionStart { .. }
        | D::RegionEnd { .. } => {
            set(
                P::Extent,
                page.extent.as_length().map(PropertyValue::Length),
            );
        }
        D::Leader => {
            let leader = &style.leader;
            set(P::LeaderPattern, Some(word(leader.pattern.as_str())));
            set(
                P::LeaderPatternWidth,
                fixed(leader.pattern_width).map(PropertyValue::Length),
            );
            set(
                P::RuleThickness,
                Some(PropertyValue::Length(leader.rule_thickness)),
            );
            set(P::RuleStyle, Some(word(leader.rule_style.as_str())));
        }
        D::ListBlock => {
            let distances = [
                (
                    P::ProvisionalDistanceBetweenStarts,
                    stacking.provisional_distance_between_starts,
                ),
                (
                    P::ProvisionalLabelSeparation,
                    stacking.provisional_label_separation,
                ),
            ];
            for (id, distance) in distances {
                set(id, distance.as_length().map(PropertyValue::Length));
            }
        }
        D::Table => {
            let is_auto = style.table.layout == TableLayout::Auto;
            let layout = if is_auto {
                PropertyValue::Auto
            } else {
                word("fixed")
            };
            set(P::TableLayout, Some(layout));
            set(
                P::BorderCollapse,
                Some(word(stacking.border_collapse.as_str())),
            );
            set(P::BorderSpacing, length(stacking.border_separation_inline));
        }
        D::TableColumn => {
            let width = match style.table.column_width {
                ColumnWidth::Auto => PropertyValue::Auto,
                ColumnWidth::Given { fixed, share } => match fixed.as_length() {
                    Some(length) if share == 0.0 => PropertyValue::Length(length),
                    // The engine would leave out any other column, and its cells.
                    _ => PropertyValue::Auto,
                },
            };
            set(P::ColumnWidth, Some(width));
        }
        D::TableCell => {
            let span = |count: u32| Some(PropertyValue::Number(f64::from(count)));
            set(
                P::NumberColumnsSpanned,
                span(style.table.number_columns_spanned),
            );
            set(P::NumberRowsSpanned, span(style.table.number_rows_spanned));
        }
        D::ExternalGraphic { .. } | D::InstreamForeignObject { .. } => {
            let size = |size| match size {
                ContentSize::Length(length) => length.as_length().map(PropertyValue::Length),
                _ => None,
            };
            set(P::ContentWidth, size(style.graphic.content_width));
            set(P::ContentHeight, size(style.graphic.content_height));
        }
        D::Float => {
            let float = style.position.float;
            set(
                P::Float,
                (float != Float::None).then(|| word(float.as_str())),
            );
        }
        D::ChangeBarBegin { .. } => {
            set(
                P::ChangeBarColor,
                color(style.miscellaneous.change_bar_color),
            );
        }
        _ => {}
    }
    if matches!(data, D::SimplePageMaster { .. } | D::RegionBody { .. }) {
        let margins = [
            (P::MarginTop, margin.top),
            (P::MarginRight, margin.right),
            (P::MarginBottom, margin.bottom),
            (P::MarginLeft, margin.left),
        ];
        for (id, margin) in margins {
            let value = margin.given().map(|margin| match margin.as_length() {
                Some(length) => PropertyValue::Length(length),
                None => {
                    PropertyValue::Percentage(Percentage::from_percent(f64::from(margin.percent)))
                }
            });
            set(id, value);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_core::FoTreeBuilder;

    fn parse(root: &str, masters: &str, content: &str) -> (FoTree, FoArena<'static>) {
        let tree = FoTreeBuilder::new()
            .parse_str(&format!(
                r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" {root}>
<fo:layout-master-set>{masters}</fo:layout-master-set>
<fo:page-sequence master-reference="p">
<fo:static-content flow-name="xsl-region-before"><fo:block color="red"><fo:retrieve-marker retrieve-class-name="m" retrieve-boundary="page"/></fo:block></fo:static-content>
<fo:flow flow-name="xsl-region-body" id="flow">{content}</fo:flow>
</fo:page-sequence></fo:root>"#
            ))
            .expect("test: a document");
        let arena = convert(&tree);
        (tree, arena)
    }

    const MASTER: &str = r#"<fo:simple-page-master master-name="p" page-width="200pt" margin-left="10%" margin-top="1em"><fo:region-body column-count="2" column-gap="5pt"/><fo:region-before extent="20pt"/></fo:simple-page-master>"#;

    fn value(tree: &FoTree, arena: &FoArena, id: &str, property: P) -> Option<PropertyValue> {
        let id = tree.id_registry().lookup_id(id).expect("test: an id");
        let properties = arena.get(id)?.data.properties()?;
        properties
            .is_explicit(property)
            .then(|| properties.get(property).ok())
            .flatten()
    }

    fn points(points: f64) -> Option<PropertyValue> {
        Some(PropertyValue::Length(Length::from_pt(points)))
    }

    #[test]
    fn the_trees_have_the_same_shape() {
        let (tree, arena) = parse(
            "",
            MASTER,
            "<fo:block>a<fo:inline>b</fo:inline>c</fo:block>",
        );
        assert_eq!(arena.len(), tree.len());
        for (id, node) in tree.iter() {
            let converted = arena.get(id).expect("test: a node");
            assert_eq!(converted.data.element_name(), node.data.element_name());
            assert_eq!(converted.parent, node.parent());
            assert_eq!(arena.children(id), tree.children(id).collect::<Vec<_>>());
        }
        assert!(arena.id_registry().lookup_id("flow").is_some());
    }

    /// The engine applies an indent on top of those of the areas around, which
    /// are part of the computed indent.
    #[test]
    fn indents_are_set_where_they_change() {
        let content = r#"<fo:block id="a" start-indent="10pt"><fo:block id="b"/><fo:block id="c" margin-left="5pt"/></fo:block>
<fo:table><fo:table-body><fo:table-row><fo:table-cell id="d" start-indent="4pt"><fo:block id="e"/></fo:table-cell></fo:table-row></fo:table-body></fo:table>
<fo:block-container id="f" start-indent="3pt"><fo:block id="g"/><fo:block id="h" start-indent="0pt"/></fo:block-container>"#;
        let (tree, arena) = parse("", MASTER, content);
        let start = |id| value(&tree, &arena, id, P::StartIndent);
        assert_eq!(start("a"), points(10.0));
        assert_eq!(start("b"), None);
        assert_eq!(start("c"), points(15.0));
        // XSL-FO 1.1 section 7.11.7: measured from the nearest reference area
        assert_eq!(start("d"), None);
        assert_eq!(start("e"), points(4.0));
        assert_eq!(start("f"), points(3.0));
        assert_eq!(start("g"), points(6.0));
        assert_eq!(start("h"), None);
    }

    #[test]
    fn parts_of_lists_are_placed_by_the_engine() {
        let content = r#"<fo:list-block start-indent="10pt" end-indent="7pt"><fo:list-item>
<fo:list-item-label id="label" end-indent="label-end()"><fo:block id="a"/></fo:list-item-label>
<fo:list-item-body id="body" start-indent="body-start()"><fo:block id="b"/><fo:block id="c" margin-left="5pt"/></fo:list-item-body>
</fo:list-item></fo:list-block>"#;
        let (tree, arena) = parse("", MASTER, content);
        for id in ["label", "a", "b"] {
            for property in [P::StartIndent, P::EndIndent] {
                let expected = None;
                assert_eq!(value(&tree, &arena, id, property), expected, "{id}");
            }
        }
        // 10pt + 24pt, the initial provisional-distance-between-starts
        assert_eq!(value(&tree, &arena, "body", P::StartIndent), points(34.0));
        assert_eq!(value(&tree, &arena, "c", P::StartIndent), points(39.0));
    }

    /// XSL-FO 1.1 section 7.27.2: the columns are those of the region.
    #[test]
    fn columns_come_from_the_page_master() {
        let sequence = r#"<fo:page-sequence-master master-name="p"><fo:repeatable-page-master-alternatives><fo:conditional-page-master-reference master-reference="q"/></fo:repeatable-page-master-alternatives></fo:page-sequence-master>"#;
        let nested = MASTER.replace(r#""p""#, r#""q""#) + sequence;
        for masters in [MASTER, &nested] {
            let (tree, arena) = parse("", masters, "<fo:block/>");
            let count = value(&tree, &arena, "flow", P::ColumnCount);
            assert_eq!(count, Some(PropertyValue::Integer(2)));
            assert_eq!(value(&tree, &arena, "flow", P::ColumnGap), points(5.0));
        }
    }

    #[test]
    fn page_geometry_is_computed() {
        let (tree, arena) = parse(r#"font-size="8pt""#, MASTER, "<fo:block/>");
        let find = |name: &str| {
            let mut nodes = arena.iter();
            let node = nodes.find(|(_, node)| node.data.element_name() == name);
            let (_, node) = node.expect("test: a node");
            node.data.properties().expect("test: properties")
        };
        let master = find("simple-page-master");
        let get = |property| master.get(property).ok();
        assert_eq!(get(P::PageWidth), points(200.0));
        assert_eq!(get(P::MarginTop), points(8.0));
        let percentage = PropertyValue::Percentage(Percentage::from_percent(10.0));
        assert_eq!(get(P::MarginLeft), Some(percentage));
        let extent = find("region-before").get(P::Extent).ok();
        assert_eq!(extent, points(20.0));
        assert_eq!(tree.len(), arena.len());
    }

    #[test]
    fn markers_have_the_styles_of_the_place_that_retrieves_them() {
        let content = r#"<fo:block color="blue"><fo:marker marker-class-name="m"><fo:inline id="x">a</fo:inline></fo:marker></fo:block>"#;
        let (tree, arena) = parse("", MASTER, content);
        let color = value(&tree, &arena, "x", P::Color);
        assert_eq!(color, Some(PropertyValue::Color(fop_types::Color::RED)));
        let (_, retriever) = arena
            .iter()
            .find(|(_, node)| node.data.element_name() == "retrieve-marker")
            .expect("test: fo:retrieve-marker");
        let properties = retriever.data.properties().expect("test: properties");
        let boundary = properties.get(P::RetrieveBoundary).ok();
        assert_eq!(boundary, Some(word("page")));
    }
}
