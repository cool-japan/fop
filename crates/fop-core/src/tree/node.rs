//! The nodes of the FO tree

use super::{Accessibility, NodeId};
use crate::style::ComputedStyle;
use fop_types::Location;
use oxixml_fo::FoElement;
use std::sync::Arc;

/// A node of the [`FoTree`](super::FoTree): a formatting object or text
#[derive(Debug, Clone)]
pub struct FoNode {
    /// What the node is, with the attributes that belong to the formatting
    /// object itself
    pub data: FoNodeData,

    /// The values of all other properties. Text has the style of its parent.
    pub style: Arc<ComputedStyle>,

    /// The attribute `id`
    pub id: Option<String>,

    /// What the document says about it for readers that do not see the pages; most objects
    /// have nothing of it
    pub accessibility: Option<Box<Accessibility>>,

    /// Where the start tag or the text begins
    pub location: Location,

    /// The attributes as they are written, on formatting objects in an
    /// `fo:marker` and after an `fo:initial-property-set`. Their style depends on where they
    /// are retrieved or on their line.
    pub(crate) specified: Option<Box<[(String, String)]>>,

    /// Whether it is an `fo:marker` or inside of one; the tree sets it
    pub(crate) in_marker: bool,

    pub(crate) parent: Option<NodeId>,
    pub(crate) first_child: Option<NodeId>,
    pub(crate) last_child: Option<NodeId>,
    pub(crate) next_sibling: Option<NodeId>,
}

impl FoNode {
    /// A node that is not in a tree yet
    #[must_use]
    pub fn new(data: FoNodeData, style: Arc<ComputedStyle>, location: Location) -> Self {
        Self {
            data,
            style,
            id: None,
            accessibility: None,
            location,
            specified: None,
            in_marker: false,
            parent: None,
            first_child: None,
            last_child: None,
            next_sibling: None,
        }
    }

    /// The parent, unless this is the root
    #[must_use]
    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// The first child
    #[must_use]
    pub fn first_child(&self) -> Option<NodeId> {
        self.first_child
    }

    /// The next child of the same parent
    #[must_use]
    pub fn next_sibling(&self) -> Option<NodeId> {
        self.next_sibling
    }

    /// Whether the node has children
    #[must_use]
    pub fn has_children(&self) -> bool {
        self.first_child.is_some()
    }
}

/// What a node is
///
/// Only attributes that have no place in a style are here: names, references and
/// content.
#[derive(Debug, Clone, PartialEq)]
pub enum FoNodeData {
    /// `fo:root`
    Root,
    /// `fo:layout-master-set`
    LayoutMasterSet,
    /// `fo:simple-page-master`
    SimplePageMaster {
        /// `master-name`
        master_name: String,
    },
    /// `fo:repeatable-page-master-alternatives`
    RepeatablePageMasterAlternatives {
        /// `maximum-repeats`; `None` is `no-limit`
        maximum_repeats: Option<i32>,
    },
    /// `fo:conditional-page-master-reference`
    ConditionalPageMasterReference {
        /// `master-reference`
        master_reference: String,
        /// `page-position`
        page_position: PagePosition,
        /// `odd-or-even`
        odd_or_even: OddOrEven,
        /// `blank-or-not-blank`
        blank_or_not_blank: BlankOrNotBlank,
    },
    /// `fo:single-page-master-reference`
    SinglePageMasterReference {
        /// `master-reference`
        master_reference: String,
    },
    /// `fo:repeatable-page-master-reference`
    RepeatablePageMasterReference {
        /// `master-reference`
        master_reference: String,
        /// `maximum-repeats`; `None` is `no-limit`
        maximum_repeats: Option<i32>,
    },
    /// `fo:region-body`
    RegionBody {
        /// `region-name`
        region_name: String,
    },
    /// `fo:region-before`
    RegionBefore {
        /// `region-name`
        region_name: String,
    },
    /// `fo:region-after`
    RegionAfter {
        /// `region-name`
        region_name: String,
    },
    /// `fo:region-start`
    RegionStart {
        /// `region-name`
        region_name: String,
    },
    /// `fo:region-end`
    RegionEnd {
        /// `region-name`
        region_name: String,
    },
    /// `fo:page-sequence`
    PageSequence {
        /// `master-reference`
        master_reference: String,
    },
    /// `fo:flow`
    Flow {
        /// `flow-name`
        flow_name: String,
    },
    /// `fo:static-content`
    StaticContent {
        /// `flow-name`
        flow_name: String,
    },
    /// `fo:block`
    Block,
    /// `fo:inline`
    Inline,
    /// `fo:list-block`
    ListBlock,
    /// `fo:list-item`
    ListItem,
    /// `fo:list-item-label`
    ListItemLabel,
    /// `fo:list-item-body`
    ListItemBody,
    /// `fo:table`
    Table,
    /// `fo:table-column`
    TableColumn,
    /// `fo:table-header`
    TableHeader,
    /// `fo:table-footer`
    TableFooter,
    /// `fo:table-body`
    TableBody,
    /// `fo:table-row`
    TableRow,
    /// `fo:table-cell`
    TableCell,
    /// `fo:external-graphic`
    ExternalGraphic {
        /// `src`
        src: String,
    },
    /// `fo:instream-foreign-object`
    InstreamForeignObject {
        /// The content, as a complete XML document element
        foreign_xml: String,
    },
    /// `fo:basic-link`
    BasicLink {
        /// `internal-destination`
        internal_destination: Option<String>,
        /// `external-destination`
        external_destination: Option<String>,
    },
    /// `fo:bookmark-tree`
    BookmarkTree,
    /// `fo:bookmark`
    Bookmark {
        /// `internal-destination`
        internal_destination: Option<String>,
        /// `external-destination`
        external_destination: Option<String>,
        /// Whether `starting-state` hides the bookmarks in it
        is_closed: bool,
    },
    /// `fo:bookmark-title`
    BookmarkTitle,
    /// `fo:page-number-citation`
    PageNumberCitation {
        /// `ref-id`
        ref_id: String,
    },
    /// `fo:page-number-citation-last`
    PageNumberCitationLast {
        /// `ref-id`
        ref_id: String,
    },
    /// `fo:leader`
    Leader,
    /// `fo:marker`
    Marker {
        /// `marker-class-name`
        marker_class_name: String,
    },
    /// `fo:retrieve-marker`
    RetrieveMarker {
        /// `retrieve-class-name`
        retrieve_class_name: String,
        /// `retrieve-position`
        retrieve_position: RetrievePosition,
        /// How far back markers are looked for
        retrieve_boundary: RetrieveBoundary,
    },
    /// `fo:footnote`
    Footnote,
    /// `fo:footnote-body`
    FootnoteBody,
    /// `fo:float`
    Float,
    /// `fo:page-number`
    PageNumber,
    /// `fo:block-container`
    BlockContainer,
    /// `fo:inline-container`
    InlineContainer,
    /// `fo:table-and-caption`
    TableAndCaption,
    /// `fo:table-caption`
    TableCaption,
    /// `fo:page-sequence-master`
    PageSequenceMaster {
        /// `master-name`
        master_name: String,
    },
    /// `fo:declarations`
    Declarations,
    /// `fo:color-profile`
    ColorProfile {
        /// `src`
        src: String,
        /// `color-profile-name`
        color_profile_name: String,
    },
    /// `fo:title`
    Title,
    /// `fo:page-sequence-wrapper`
    PageSequenceWrapper,
    /// `fo:retrieve-table-marker`
    RetrieveTableMarker {
        /// `retrieve-class-name`
        retrieve_class_name: String,
        /// `retrieve-position-within-table`
        retrieve_position: RetrievePositionWithinTable,
        /// `retrieve-boundary-within-table`
        retrieve_boundary: RetrieveBoundaryWithinTable,
    },
    /// `fo:folio-prefix`
    FolioPrefix,
    /// `fo:folio-suffix`
    FolioSuffix,
    /// `fo:scaling-value-citation`
    ScalingValueCitation {
        /// `ref-id`
        ref_id: String,
    },
    /// `fo:multi-switch`
    MultiSwitch,
    /// `fo:multi-case`
    MultiCase {
        /// `starting-state`
        starting_state: String,
    },
    /// `fo:multi-toggle`
    MultiToggle,
    /// `fo:multi-properties`
    MultiProperties,
    /// `fo:multi-property-set`
    MultiPropertySet,
    /// `fo:wrapper`
    Wrapper,
    /// `fo:character`
    Character {
        /// `character`
        character: char,
    },
    /// `fo:bidi-override`
    BidiOverride,
    /// `fo:initial-property-set`
    InitialPropertySet,
    /// `fo:change-bar-begin`
    ChangeBarBegin {
        /// `change-bar-class`
        change_bar_class: String,
    },
    /// `fo:change-bar-end`
    ChangeBarEnd {
        /// `change-bar-class`
        change_bar_class: String,
    },
    /// An element in the namespace of XSL-FO that has no variant of its own
    UnsupportedElement {
        /// The local name
        element_name: String,
        /// The attributes as they are written
        attributes: Vec<(String, String)>,
    },
    /// Character data
    Text(String),
}

/// `retrieve-boundary`: where markers are looked for
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RetrieveBoundary {
    /// On the page
    Page,
    /// In the page sequence, up to the page
    #[default]
    PageSequence,
    /// In the document, up to the page
    Document,
}

/// Position for retrieving markers from the page
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetrievePosition {
    /// First marker starting on the current page
    FirstStartingWithinPage,
    /// First marker including those carried over from previous pages
    FirstIncludingCarryover,
    /// Last marker starting on the current page
    LastStartingWithinPage,
    /// Last marker ending on the current page
    LastEndingWithinPage,
}

/// `retrieve-boundary-within-table`: in which of the areas of a table markers are looked for.
/// A table has one area on every page, or in every column of a page, that it is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RetrieveBoundaryWithinTable {
    /// In the area with the header or footer, and in all before it
    #[default]
    Table,
    /// Only in the area with the header or footer
    TableFragment,
    /// In that area, and in those before it on the same page
    Page,
}

/// `retrieve-position-within-table`: which of the markers in a table is retrieved
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RetrievePositionWithinTable {
    /// The first one that starts beside the header or footer
    #[default]
    FirstStarting,
    /// The first one beside it, also if it goes on from the area before
    FirstIncludingCarryover,
    /// The last one that has started
    LastStarting,
    /// The last one that has ended
    LastEnding,
}

/// Page position for conditional page master selection
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagePosition {
    /// First page in the page sequence
    First,
    /// Last page in the page sequence
    Last,
    /// The first and last page of a page sequence of one page
    Only,
    /// Any page except first and last
    Rest,
    /// Any page (default)
    Any,
}

/// Odd or even page for conditional page master selection
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OddOrEven {
    /// Odd-numbered pages
    Odd,
    /// Even-numbered pages
    Even,
    /// Any page (default)
    Any,
}

/// Blank or not blank page for conditional page master selection
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlankOrNotBlank {
    /// Blank pages (pages with no content)
    Blank,
    /// Non-blank pages (pages with content)
    NotBlank,
    /// Any page (default)
    Any,
}

impl FoNodeData {
    /// The formatting object, unless this is text or not a formatting object
    pub(crate) fn element(&self) -> Option<FoElement> {
        Some(match self {
            Self::Root => FoElement::Root,
            Self::LayoutMasterSet => FoElement::LayoutMasterSet,
            Self::SimplePageMaster { .. } => FoElement::SimplePageMaster,
            Self::RepeatablePageMasterAlternatives { .. } => {
                FoElement::RepeatablePageMasterAlternatives
            }
            Self::ConditionalPageMasterReference { .. } => {
                FoElement::ConditionalPageMasterReference
            }
            Self::SinglePageMasterReference { .. } => FoElement::SinglePageMasterReference,
            Self::RepeatablePageMasterReference { .. } => FoElement::RepeatablePageMasterReference,
            Self::RegionBody { .. } => FoElement::RegionBody,
            Self::RegionBefore { .. } => FoElement::RegionBefore,
            Self::RegionAfter { .. } => FoElement::RegionAfter,
            Self::RegionStart { .. } => FoElement::RegionStart,
            Self::RegionEnd { .. } => FoElement::RegionEnd,
            Self::PageSequence { .. } => FoElement::PageSequence,
            Self::Flow { .. } => FoElement::Flow,
            Self::StaticContent { .. } => FoElement::StaticContent,
            Self::Block => FoElement::Block,
            Self::Inline => FoElement::Inline,
            Self::ListBlock => FoElement::ListBlock,
            Self::ListItem => FoElement::ListItem,
            Self::ListItemLabel => FoElement::ListItemLabel,
            Self::ListItemBody => FoElement::ListItemBody,
            Self::Table => FoElement::Table,
            Self::TableColumn => FoElement::TableColumn,
            Self::TableHeader => FoElement::TableHeader,
            Self::TableFooter => FoElement::TableFooter,
            Self::TableBody => FoElement::TableBody,
            Self::TableRow => FoElement::TableRow,
            Self::TableCell => FoElement::TableCell,
            Self::ExternalGraphic { .. } => FoElement::ExternalGraphic,
            Self::InstreamForeignObject { .. } => FoElement::InstreamForeignObject,
            Self::BasicLink { .. } => FoElement::BasicLink,
            Self::BookmarkTree => FoElement::BookmarkTree,
            Self::Bookmark { .. } => FoElement::Bookmark,
            Self::BookmarkTitle => FoElement::BookmarkTitle,
            Self::PageNumberCitation { .. } => FoElement::PageNumberCitation,
            Self::PageNumberCitationLast { .. } => FoElement::PageNumberCitationLast,
            Self::Leader => FoElement::Leader,
            Self::Marker { .. } => FoElement::Marker,
            Self::RetrieveMarker { .. } => FoElement::RetrieveMarker,
            Self::Footnote => FoElement::Footnote,
            Self::FootnoteBody => FoElement::FootnoteBody,
            Self::Float => FoElement::Float,
            Self::PageNumber => FoElement::PageNumber,
            Self::BlockContainer => FoElement::BlockContainer,
            Self::InlineContainer => FoElement::InlineContainer,
            Self::TableAndCaption => FoElement::TableAndCaption,
            Self::TableCaption => FoElement::TableCaption,
            Self::PageSequenceMaster { .. } => FoElement::PageSequenceMaster,
            Self::Declarations => FoElement::Declarations,
            Self::ColorProfile { .. } => FoElement::ColorProfile,
            Self::Title => FoElement::Title,
            Self::PageSequenceWrapper => FoElement::PageSequenceWrapper,
            Self::RetrieveTableMarker { .. } => FoElement::RetrieveTableMarker,
            Self::FolioPrefix => FoElement::FolioPrefix,
            Self::FolioSuffix => FoElement::FolioSuffix,
            Self::ScalingValueCitation { .. } => FoElement::ScalingValueCitation,
            Self::MultiSwitch => FoElement::MultiSwitch,
            Self::MultiCase { .. } => FoElement::MultiCase,
            Self::MultiToggle => FoElement::MultiToggle,
            Self::MultiProperties => FoElement::MultiProperties,
            Self::MultiPropertySet => FoElement::MultiPropertySet,
            Self::Wrapper => FoElement::Wrapper,
            Self::Character { .. } => FoElement::Character,
            Self::BidiOverride => FoElement::BidiOverride,
            Self::InitialPropertySet => FoElement::InitialPropertySet,
            Self::ChangeBarBegin { .. } => FoElement::ChangeBarBegin,
            Self::ChangeBarEnd { .. } => FoElement::ChangeBarEnd,
            Self::UnsupportedElement { element_name, .. } => {
                return FoElement::parse(element_name);
            }
            Self::Text(_) => return None,
        })
    }

    /// The local name of the element, or `#text`
    #[must_use]
    pub fn element_name(&self) -> &str {
        match self {
            Self::UnsupportedElement { element_name, .. } => element_name,
            Self::Text(_) => "#text",
            _ => self.element().map_or("", FoElement::local_name),
        }
    }

    /// Whether the content model of the object in XSL-FO 1.1 has #PCDATA
    ///
    /// For `fo:wrapper` and `fo:multi-case` that depends on where they stand.
    #[must_use]
    pub fn can_contain_text(&self) -> bool {
        match self {
            Self::Wrapper | Self::MultiCase { .. } => false,
            // The content of an element without a meaning is kept.
            Self::UnsupportedElement { .. } => true,
            _ => self
                .element()
                .is_some_and(|element| element.content_model().text),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_come_from_the_element() {
        let region = FoNodeData::RegionBody {
            region_name: "xsl-region-body".to_string(),
        };
        assert_eq!(region.element_name(), "region-body");
        assert_eq!(FoNodeData::Text(String::new()).element_name(), "#text");
        let unknown = FoNodeData::UnsupportedElement {
            element_name: "blok".to_string(),
            attributes: Vec::new(),
        };
        assert_eq!(unknown.element_name(), "blok");
        assert_eq!(unknown.element(), None);
    }

    #[test]
    fn content_models_decide_about_text() {
        assert!(FoNodeData::Block.can_contain_text());
        assert!(FoNodeData::BookmarkTitle.can_contain_text());
        assert!(!FoNodeData::BlockContainer.can_contain_text());
        assert!(!FoNodeData::TableCell.can_contain_text());
        assert!(!FoNodeData::Wrapper.can_contain_text());
    }
}
