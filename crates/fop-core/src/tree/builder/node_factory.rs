//! FO node factory - creates FoNodeData from parsed XML element names and attributes
//!
//! The `create_node_data` function is the central dispatcher that matches
//! XSL-FO element names to their corresponding `FoNodeData` variants.

use super::report::Report;
use crate::properties::PropertyList;
use crate::tree::{BlankOrNotBlank, FoNodeData, OddOrEven, PagePosition, RetrievePosition};
use crate::{FopError, Result};
use fop_types::DiagnosticCode;

/// Create `FoNodeData` from an element name, its parsed attributes, and a pre-allocated
/// property list that has already been populated with common property attributes.
///
/// Elements that have no effect on the output yet are reported; they stay in the
/// tree. A missing attribute that the element is useless without is an error.
pub(super) fn create_node_data<'a>(
    name: &str,
    attributes: &[(String, String)],
    properties: PropertyList<'a>,
    report: &mut Report<'_>,
) -> Result<FoNodeData<'a>> {
    let get = |attribute: &str| {
        let (_, value) = attributes.iter().find(|(key, _)| key == attribute)?;
        Some(value.as_str())
    };
    let optional = |attribute: &str| get(attribute).map(str::to_string);
    let required = |attribute: &str| {
        optional(attribute).ok_or_else(|| FopError::MissingAttribute {
            element: name.to_string(),
            attribute: attribute.to_string(),
        })
    };
    match name {
        "root" => Ok(FoNodeData::Root),
        "layout-master-set" => Ok(FoNodeData::LayoutMasterSet),
        "repeatable-page-master-alternatives" => {
            let maximum_repeats = maximum_repeats(get("maximum-repeats"), report);
            Ok(FoNodeData::RepeatablePageMasterAlternatives { maximum_repeats })
        }
        "conditional-page-master-reference" => {
            let master_reference = required("master-reference")?;

            let page_position = keyword(
                "page-position",
                get("page-position"),
                &[
                    ("any", PagePosition::Any),
                    ("only", PagePosition::Only),
                    ("first", PagePosition::First),
                    ("last", PagePosition::Last),
                    ("rest", PagePosition::Rest),
                ],
                report,
            );
            let odd_or_even = keyword(
                "odd-or-even",
                get("odd-or-even"),
                &[
                    ("any", OddOrEven::Any),
                    ("odd", OddOrEven::Odd),
                    ("even", OddOrEven::Even),
                ],
                report,
            );
            let blank_or_not_blank = keyword(
                "blank-or-not-blank",
                get("blank-or-not-blank"),
                &[
                    ("any", BlankOrNotBlank::Any),
                    ("blank", BlankOrNotBlank::Blank),
                    ("not-blank", BlankOrNotBlank::NotBlank),
                ],
                report,
            );

            Ok(FoNodeData::ConditionalPageMasterReference {
                master_reference,
                page_position,
                odd_or_even,
                blank_or_not_blank,
            })
        }
        "simple-page-master" => {
            let master_name = required("master-name")?;

            Ok(FoNodeData::SimplePageMaster {
                master_name,
                properties,
            })
        }
        "region-body" => Ok(FoNodeData::RegionBody { properties }),
        "region-before" => Ok(FoNodeData::RegionBefore { properties }),
        "region-after" => Ok(FoNodeData::RegionAfter { properties }),
        "region-start" => Ok(FoNodeData::RegionStart { properties }),
        "region-end" => Ok(FoNodeData::RegionEnd { properties }),
        "page-sequence" => {
            let master_reference = required("master-reference")?;

            let format = optional("format").unwrap_or_else(|| "1".to_string());

            let grouping_separator = get("grouping-separator").and_then(|v| v.chars().next());
            let grouping_size = get("grouping-size").and_then(|v| v.trim().parse::<usize>().ok());

            Ok(FoNodeData::PageSequence {
                master_reference,
                format,
                grouping_separator,
                grouping_size,
                properties,
            })
        }
        "flow" => {
            let flow_name = required("flow-name")?;

            Ok(FoNodeData::Flow {
                flow_name,
                properties,
            })
        }
        "static-content" => {
            let flow_name = required("flow-name")?;

            Ok(FoNodeData::StaticContent {
                flow_name,
                properties,
            })
        }
        "block" => Ok(FoNodeData::Block { properties }),
        "inline" => Ok(FoNodeData::Inline { properties }),
        "list-block" => Ok(FoNodeData::ListBlock { properties }),
        "list-item" => Ok(FoNodeData::ListItem { properties }),
        "list-item-label" => Ok(FoNodeData::ListItemLabel { properties }),
        "list-item-body" => Ok(FoNodeData::ListItemBody { properties }),
        "table" => Ok(FoNodeData::Table { properties }),
        "table-column" => Ok(FoNodeData::TableColumn { properties }),
        "table-header" => Ok(FoNodeData::TableHeader { properties }),
        "table-footer" => Ok(FoNodeData::TableFooter { properties }),
        "table-body" => Ok(FoNodeData::TableBody { properties }),
        "table-row" => Ok(FoNodeData::TableRow { properties }),
        "table-cell" => Ok(FoNodeData::TableCell { properties }),
        "external-graphic" => {
            let src = required("src")?;

            let content_width = optional("content-width");
            let content_height = optional("content-height");
            let scaling = optional("scaling");

            Ok(FoNodeData::ExternalGraphic {
                src,
                content_width,
                content_height,
                scaling,
                properties,
            })
        }
        "instream-foreign-object" => {
            let content_width = optional("content-width");
            let content_height = optional("content-height");
            let scaling = optional("scaling");
            Ok(FoNodeData::InstreamForeignObject {
                content_width,
                content_height,
                scaling,
                foreign_xml: String::new(),
                properties,
            })
        }
        "basic-link" => {
            let internal_destination = optional("internal-destination");

            let external_destination = optional("external-destination");

            Ok(FoNodeData::BasicLink {
                internal_destination,
                external_destination,
                properties,
            })
        }
        "bookmark-tree" => Ok(FoNodeData::BookmarkTree { properties }),
        "bookmark" => {
            let internal_destination = optional("internal-destination");

            let external_destination = optional("external-destination");

            Ok(FoNodeData::Bookmark {
                internal_destination,
                external_destination,
                properties,
            })
        }
        "bookmark-title" => Ok(FoNodeData::BookmarkTitle { properties }),
        "page-number-citation" => {
            let ref_id = required("ref-id")?;

            Ok(FoNodeData::PageNumberCitation { ref_id, properties })
        }
        "page-number-citation-last" => {
            let ref_id = optional("ref-id").unwrap_or_default();

            Ok(FoNodeData::PageNumberCitationLast { ref_id, properties })
        }
        "leader" => Ok(FoNodeData::Leader { properties }),
        "footnote" => Ok(FoNodeData::Footnote { properties }),
        "footnote-body" => Ok(FoNodeData::FootnoteBody { properties }),
        "float" => Ok(FoNodeData::Float { properties }),
        "marker" => {
            let marker_class_name = required("marker-class-name")?;

            Ok(FoNodeData::Marker {
                marker_class_name,
                properties,
            })
        }
        "retrieve-marker" => {
            let retrieve_class_name = required("retrieve-class-name")?;

            let retrieve_position = keyword(
                "retrieve-position",
                get("retrieve-position"),
                &[
                    (
                        "first-starting-within-page",
                        RetrievePosition::FirstStartingWithinPage,
                    ),
                    (
                        "first-including-carryover",
                        RetrievePosition::FirstIncludingCarryover,
                    ),
                    (
                        "last-starting-within-page",
                        RetrievePosition::LastStartingWithinPage,
                    ),
                    (
                        "last-ending-within-page",
                        RetrievePosition::LastEndingWithinPage,
                    ),
                ],
                report,
            );

            Ok(FoNodeData::RetrieveMarker {
                retrieve_class_name,
                retrieve_position,
                properties,
            })
        }
        "bidi-override" => {
            let direction = optional("direction").unwrap_or_else(|| "ltr".to_string());
            Ok(FoNodeData::BidiOverride {
                direction,
                properties,
            })
        }

        "initial-property-set" => Ok(FoNodeData::InitialPropertySet { properties }),

        "wrapper" => Ok(FoNodeData::Wrapper { properties }),

        "page-number" => Ok(FoNodeData::PageNumber { properties }),

        "block-container" => Ok(FoNodeData::BlockContainer { properties }),

        "inline-container" => Ok(FoNodeData::InlineContainer { properties }),

        "table-and-caption" => Ok(FoNodeData::TableAndCaption { properties }),

        "table-caption" => Ok(FoNodeData::TableCaption { properties }),

        "page-sequence-master" => {
            let master_name = optional("master-name").unwrap_or_default();
            Ok(FoNodeData::PageSequenceMaster { master_name })
        }

        "declarations" => Ok(FoNodeData::Declarations),

        "color-profile" => {
            let src = optional("src").unwrap_or_default();
            let color_profile_name = optional("color-profile-name").unwrap_or_default();
            Ok(FoNodeData::ColorProfile {
                src,
                color_profile_name,
            })
        }

        "character" => {
            // replacement character if missing
            let char_value = get("character")
                .and_then(|v| v.chars().next())
                .unwrap_or('\u{FFFD}');
            Ok(FoNodeData::Character {
                character: char_value,
                properties,
            })
        }

        "multi-switch" => Ok(FoNodeData::MultiSwitch { properties }),

        "multi-case" => {
            let starting_state =
                optional("starting-state").unwrap_or_else(|| "visible".to_string());
            Ok(FoNodeData::MultiCase {
                starting_state,
                properties,
            })
        }

        "multi-toggle" => Ok(FoNodeData::MultiToggle { properties }),
        "multi-properties" => Ok(FoNodeData::MultiProperties { properties }),
        "multi-property-set" => Ok(FoNodeData::MultiPropertySet { properties }),

        "change-bar-begin" => {
            let change_bar_class =
                optional("change-bar-class").unwrap_or_else(|| "default".to_string());
            Ok(FoNodeData::ChangeBarBegin {
                change_bar_class,
                properties,
            })
        }

        "change-bar-end" => {
            let change_bar_class =
                optional("change-bar-class").unwrap_or_else(|| "default".to_string());
            Ok(FoNodeData::ChangeBarEnd { change_bar_class })
        }

        "single-page-master-reference" => Ok(FoNodeData::SinglePageMasterReference {
            master_reference: required("master-reference")?,
        }),
        "repeatable-page-master-reference" => Ok(FoNodeData::RepeatablePageMasterReference {
            master_reference: required("master-reference")?,
            maximum_repeats: maximum_repeats(get("maximum-repeats"), report),
        }),
        "page-sequence-wrapper" => Ok(FoNodeData::PageSequenceWrapper { properties }),
        "title" => {
            unsupported(name, report);
            Ok(FoNodeData::Title { properties })
        }
        "retrieve-table-marker" => {
            unsupported(name, report);
            Ok(FoNodeData::RetrieveTableMarker {
                retrieve_class_name: required("retrieve-class-name")?,
                properties,
            })
        }
        "folio-prefix" => {
            unsupported(name, report);
            Ok(FoNodeData::FolioPrefix { properties })
        }
        "folio-suffix" => {
            unsupported(name, report);
            Ok(FoNodeData::FolioSuffix { properties })
        }
        "scaling-value-citation" => {
            unsupported(name, report);
            Ok(FoNodeData::ScalingValueCitation {
                ref_id: required("ref-id")?,
                properties,
            })
        }

        _ => {
            if is_formatting_object(name) {
                unsupported(name, report);
            } else {
                report.warn_once(
                    DiagnosticCode::UnknownElement,
                    name,
                    "this is not a formatting object of XSL-FO 1.1; it has no effect",
                );
            }
            Ok(FoNodeData::UnsupportedElement {
                element_name: name.to_string(),
                attributes: attributes.to_vec(),
                properties,
            })
        }
    }
}

/// Whether a name without a node type of its own is defined in XSL-FO 1.1.
fn is_formatting_object(name: &str) -> bool {
    matches!(
        name,
        // Section 6.4: mapping of flows to regions
        "flow-map"
            | "flow-assignment"
            | "flow-source-list"
            | "flow-name-specifier"
            | "flow-target-list"
            | "region-name-specifier"
            // Section 6.10: indexes
            | "index-page-number-prefix"
            | "index-page-number-suffix"
            | "index-range-begin"
            | "index-range-end"
            | "index-key-reference"
            | "index-page-citation-list"
            | "index-page-citation-list-separator"
            | "index-page-citation-range-separator"
    )
}

fn unsupported(name: &str, report: &mut Report<'_>) {
    report.warn_once(
        DiagnosticCode::UnsupportedElement,
        name,
        "this formatting object has no effect on the output yet",
    );
}

/// Look up a keyword; the first one listed is the initial value.
fn keyword<T: Copy, const N: usize>(
    attribute: &str,
    value: Option<&str>,
    keywords: &[(&str, T); N],
    report: &mut Report<'_>,
) -> T {
    let value = value.unwrap_or(keywords[0].0).trim();
    match keywords.iter().find(|(keyword, _)| *keyword == value) {
        Some((_, parsed)) => *parsed,
        None => {
            let allowed: Vec<&str> = keywords.iter().map(|(keyword, _)| *keyword).collect();
            report.invalid(
                attribute,
                value,
                &format!("use one of: {}", allowed.join(", ")),
            );
            keywords[0].1
        }
    }
}

/// Parse `maximum-repeats` (XSL-FO 1.1 section 7.27.10): a number, where less
/// than zero counts as zero, or no limit.
fn maximum_repeats(value: Option<&str>, report: &mut Report<'_>) -> Option<i32> {
    let value = value.unwrap_or("no-limit").trim();
    if value == "no-limit" {
        return None;
    }
    // Numbers that are not integers are rounded.
    match value.parse::<f64>() {
        Ok(number) if number.is_finite() => Some(number.round().max(0.0) as i32),
        _ => {
            report.invalid("maximum-repeats", value, "use a number or 'no-limit'");
            None
        }
    }
}
