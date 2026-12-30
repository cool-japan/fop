//! FO node factory - creates FoNodeData from parsed XML element names and attributes
//!
//! The `create_node_data` function is the central dispatcher that matches
//! XSL-FO element names to their corresponding `FoNodeData` variants.

use super::report::Report;
use crate::style::Problems;
use crate::tree::{
    BlankOrNotBlank, FoNodeData, OddOrEven, PagePosition, RetrieveBoundary,
    RetrieveBoundaryWithinTable, RetrievePosition, RetrievePositionWithinTable,
};
use fop_types::DiagnosticCode;

/// Create `FoNodeData` from an element name and its attributes.
///
/// Elements that have no effect on the output yet are reported; they stay in the
/// tree. So does an element without a property that it is useless without, as a
/// [`FoNodeData::UnsupportedElement`], so that the rest of the document has an output.
/// Only an `fo:page-sequence` and an `fo:flow`, which have the text, get a substitute.
pub(super) fn create_node_data(
    name: &str,
    attributes: &[(String, String)],
    report: &mut Report<'_>,
) -> FoNodeData {
    node_data(name, attributes, report).unwrap_or_else(|| FoNodeData::UnsupportedElement {
        element_name: name.to_string(),
        attributes: attributes.to_vec(),
    })
}

/// The same, or `None` for an element that has no effect. It has been reported.
fn node_data(
    name: &str,
    attributes: &[(String, String)],
    report: &mut Report<'_>,
) -> Option<FoNodeData> {
    let get = |attribute: &str| {
        let (_, value) = attributes.iter().find(|(key, _)| key == attribute)?;
        Some(value.as_str())
    };
    let optional = |attribute: &str| get(attribute).map(str::to_string);
    // Stylesheets write an empty attribute when they have no value.
    let given = |attribute: &str| optional(attribute).filter(|value| !value.trim().is_empty());
    let required = |attribute: &str, report: &mut Report<'_>| {
        let value = given(attribute);
        if value.is_none() {
            report.missing(attribute, "the object is left out");
        }
        value
    };
    // XSL-FO 1.1 section 7.27.17: the name of a region has a default.
    let region_name = || optional("region-name").unwrap_or_else(|| format!("xsl-{name}"));
    match name {
        "root" => Some(FoNodeData::Root),
        "layout-master-set" => Some(FoNodeData::LayoutMasterSet),
        "repeatable-page-master-alternatives" => {
            let maximum_repeats = maximum_repeats(get("maximum-repeats"), report);
            Some(FoNodeData::RepeatablePageMasterAlternatives { maximum_repeats })
        }
        "conditional-page-master-reference" => {
            let master_reference = required("master-reference", report)?;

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

            Some(FoNodeData::ConditionalPageMasterReference {
                master_reference,
                page_position,
                odd_or_even,
                blank_or_not_blank,
            })
        }
        "simple-page-master" => {
            let master_name = required("master-name", report)?;

            Some(FoNodeData::SimplePageMaster { master_name })
        }
        "region-body" => Some(FoNodeData::RegionBody {
            region_name: region_name(),
        }),
        "region-before" => Some(FoNodeData::RegionBefore {
            region_name: region_name(),
        }),
        "region-after" => Some(FoNodeData::RegionAfter {
            region_name: region_name(),
        }),
        "region-start" => Some(FoNodeData::RegionStart {
            region_name: region_name(),
        }),
        "region-end" => Some(FoNodeData::RegionEnd {
            region_name: region_name(),
        }),
        "page-sequence" => {
            // Its text is worth more than the right size of the pages.
            let master_reference = given("master-reference").unwrap_or_else(|| {
                report.missing("master-reference", "the pages are A4");
                String::new()
            });

            Some(FoNodeData::PageSequence { master_reference })
        }
        "flow" => {
            let flow_name = given("flow-name").unwrap_or_else(|| {
                report.missing("flow-name", "it is laid out in the region body");
                "xsl-region-body".to_string()
            });

            Some(FoNodeData::Flow { flow_name })
        }
        "static-content" => {
            let flow_name = required("flow-name", report)?;

            Some(FoNodeData::StaticContent { flow_name })
        }
        "block" => Some(FoNodeData::Block),
        "inline" => Some(FoNodeData::Inline),
        "list-block" => Some(FoNodeData::ListBlock),
        "list-item" => Some(FoNodeData::ListItem),
        "list-item-label" => Some(FoNodeData::ListItemLabel),
        "list-item-body" => Some(FoNodeData::ListItemBody),
        "table" => Some(FoNodeData::Table),
        "table-column" => Some(FoNodeData::TableColumn),
        "table-header" => Some(FoNodeData::TableHeader),
        "table-footer" => Some(FoNodeData::TableFooter),
        "table-body" => Some(FoNodeData::TableBody),
        "table-row" => Some(FoNodeData::TableRow),
        "table-cell" => Some(FoNodeData::TableCell),
        "external-graphic" => {
            let src = required("src", report)?;

            Some(FoNodeData::ExternalGraphic { src })
        }
        "instream-foreign-object" => Some(FoNodeData::InstreamForeignObject {
            foreign_xml: String::new(),
        }),
        "basic-link" => {
            let internal_destination = optional("internal-destination");

            let external_destination = optional("external-destination");
            if given("internal-destination").is_none() && given("external-destination").is_none() {
                leads_nowhere("its content is no link", report);
            }

            Some(FoNodeData::BasicLink {
                internal_destination,
                external_destination,
            })
        }
        "bookmark-tree" => Some(FoNodeData::BookmarkTree),
        "bookmark" => {
            let internal_destination = optional("internal-destination");

            let external_destination = optional("external-destination");
            if given("internal-destination").is_none() && given("external-destination").is_none() {
                leads_nowhere("nothing happens when it is chosen", report);
            }

            // 7.23.10
            let is_closed = keyword(
                "starting-state",
                get("starting-state"),
                &[("show", false), ("hide", true)],
                report,
            );
            Some(FoNodeData::Bookmark {
                internal_destination,
                external_destination,
                is_closed,
            })
        }
        "bookmark-title" => Some(FoNodeData::BookmarkTitle),
        "page-number-citation" => {
            let ref_id = required("ref-id", report)?;

            Some(FoNodeData::PageNumberCitation { ref_id })
        }
        "page-number-citation-last" => {
            let ref_id = required("ref-id", report)?;

            Some(FoNodeData::PageNumberCitationLast { ref_id })
        }
        "leader" => Some(FoNodeData::Leader),
        "footnote" => Some(FoNodeData::Footnote),
        "footnote-body" => Some(FoNodeData::FootnoteBody),
        "float" => Some(FoNodeData::Float),
        "marker" => {
            let marker_class_name = required("marker-class-name", report)?;

            Some(FoNodeData::Marker { marker_class_name })
        }
        "retrieve-marker" => {
            let retrieve_class_name = required("retrieve-class-name", report)?;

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

            let retrieve_boundary = keyword(
                "retrieve-boundary",
                get("retrieve-boundary"),
                &[
                    ("page-sequence", RetrieveBoundary::PageSequence),
                    ("page", RetrieveBoundary::Page),
                    ("document", RetrieveBoundary::Document),
                ],
                report,
            );

            Some(FoNodeData::RetrieveMarker {
                retrieve_class_name,
                retrieve_position,
                retrieve_boundary,
            })
        }
        "bidi-override" => Some(FoNodeData::BidiOverride),

        "initial-property-set" => Some(FoNodeData::InitialPropertySet),

        "wrapper" => Some(FoNodeData::Wrapper),

        "page-number" => Some(FoNodeData::PageNumber),

        "block-container" => Some(FoNodeData::BlockContainer),

        "inline-container" => Some(FoNodeData::InlineContainer),

        "table-and-caption" => Some(FoNodeData::TableAndCaption),

        "table-caption" => Some(FoNodeData::TableCaption),

        "page-sequence-master" => {
            let master_name = required("master-name", report)?;
            Some(FoNodeData::PageSequenceMaster { master_name })
        }

        "declarations" => Some(FoNodeData::Declarations),

        "color-profile" => {
            // `rgb-icc()` shows the sRGB values that it has as a fallback.
            unsupported(name, report);
            let src = optional("src").unwrap_or_default();
            let color_profile_name = optional("color-profile-name").unwrap_or_default();
            Some(FoNodeData::ColorProfile {
                src,
                color_profile_name,
            })
        }

        "character" => {
            // White space is a character as well.
            let Some(character) = get("character").and_then(|value| value.chars().next()) else {
                report.missing("character", "the object is left out");
                return None;
            };
            Some(FoNodeData::Character { character })
        }

        "multi-switch" => Some(FoNodeData::MultiSwitch),

        "multi-case" => {
            let starting_state = optional("starting-state").unwrap_or_else(|| "show".to_string());
            Some(FoNodeData::MultiCase { starting_state })
        }

        "multi-toggle" => Some(FoNodeData::MultiToggle),
        "multi-properties" => Some(FoNodeData::MultiProperties),
        "multi-property-set" => Some(FoNodeData::MultiPropertySet),

        "change-bar-begin" => {
            unsupported(name, report);
            let change_bar_class =
                optional("change-bar-class").unwrap_or_else(|| "default".to_string());
            Some(FoNodeData::ChangeBarBegin { change_bar_class })
        }

        "change-bar-end" => {
            let change_bar_class =
                optional("change-bar-class").unwrap_or_else(|| "default".to_string());
            Some(FoNodeData::ChangeBarEnd { change_bar_class })
        }

        "single-page-master-reference" => Some(FoNodeData::SinglePageMasterReference {
            master_reference: required("master-reference", report)?,
        }),
        "repeatable-page-master-reference" => Some(FoNodeData::RepeatablePageMasterReference {
            master_reference: required("master-reference", report)?,
            maximum_repeats: maximum_repeats(get("maximum-repeats"), report),
        }),
        "page-sequence-wrapper" => Some(FoNodeData::PageSequenceWrapper),
        "title" => {
            unsupported(name, report);
            Some(FoNodeData::Title)
        }
        "retrieve-table-marker" => {
            use {
                RetrieveBoundaryWithinTable as Boundary, RetrievePositionWithinTable as Position,
            };
            Some(FoNodeData::RetrieveTableMarker {
                retrieve_class_name: required("retrieve-class-name", report)?,
                retrieve_position: keyword(
                    "retrieve-position-within-table",
                    get("retrieve-position-within-table"),
                    &[
                        ("first-starting", Position::FirstStarting),
                        (
                            "first-including-carryover",
                            Position::FirstIncludingCarryover,
                        ),
                        ("last-starting", Position::LastStarting),
                        ("last-ending", Position::LastEnding),
                    ],
                    report,
                ),
                retrieve_boundary: keyword(
                    "retrieve-boundary-within-table",
                    get("retrieve-boundary-within-table"),
                    &[
                        ("table", Boundary::Table),
                        ("table-fragment", Boundary::TableFragment),
                        ("page", Boundary::Page),
                    ],
                    report,
                ),
            })
        }
        "folio-prefix" => Some(FoNodeData::FolioPrefix),
        "folio-suffix" => Some(FoNodeData::FolioSuffix),
        "scaling-value-citation" => {
            unsupported(name, report);
            Some(FoNodeData::ScalingValueCitation {
                ref_id: required("ref-id", report)?,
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
            None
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

/// 7.23.6 and 7.23.8: a link should have a destination, of one kind or the other.
fn leads_nowhere(consequence: &str, report: &mut Report<'_>) {
    report.warn(
        DiagnosticCode::MissingDestination,
        &format!("it has neither internal-destination nor external-destination; {consequence}"),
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
