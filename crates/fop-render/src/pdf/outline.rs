//! PDF outline (bookmarks) extraction from FO tree

use super::document::{PdfOutline, PdfOutlineItem};
use super::writer::{encode_uri, uri_function};
use fop_core::{FoNodeData, FoTree, NodeId};
use fop_types::Result;

/// Extract PDF outline from FO tree
pub fn extract_outline_from_fo_tree(fo_tree: &FoTree) -> Result<Option<PdfOutline>> {
    // Find the bookmark-tree element
    if let Some((root_id, _)) = fo_tree.root() {
        if let Some(bookmark_tree_id) = find_bookmark_tree(fo_tree, root_id) {
            let items = extract_outline_items(fo_tree, bookmark_tree_id)?;
            if !items.is_empty() {
                return Ok(Some(PdfOutline { items }));
            }
        }
    }

    Ok(None)
}

/// Find the bookmark-tree node in the FO tree
fn find_bookmark_tree(fo_tree: &FoTree, node_id: NodeId) -> Option<NodeId> {
    let node = fo_tree.get(node_id)?;

    // Check if this is a bookmark-tree
    if matches!(node.data, FoNodeData::BookmarkTree) {
        return Some(node_id);
    }

    // Search children
    for child_id in fo_tree.children(node_id) {
        if let Some(result) = find_bookmark_tree(fo_tree, child_id) {
            return Some(result);
        }
    }

    None
}

/// Extract the `fo:bookmark` children of a bookmark tree or bookmark.
fn extract_outline_items(fo_tree: &FoTree, parent_id: NodeId) -> Result<Vec<PdfOutlineItem>> {
    let mut items = Vec::new();
    for child_id in fo_tree.children(parent_id) {
        let Some(FoNodeData::Bookmark {
            internal_destination,
            external_destination,
            ..
        }) = fo_tree.get(child_id).map(|node| &node.data)
        else {
            continue;
        };
        items.push(PdfOutlineItem {
            title: extract_bookmark_title(fo_tree, child_id),
            page_index: None,
            internal_destination: internal_destination.clone(),
            external_destination: external_destination.as_deref().map(external_uri),
            children: extract_outline_items(fo_tree, child_id)?,
        });
    }
    Ok(items)
}

/// The URI in the value of `external-destination`: a uri-specification
/// (XSL-FO 1.1, 5.11) or, as other processors accept it, a bare URI.
fn external_uri(value: &str) -> String {
    encode_uri(uri_function(value).unwrap_or(value).trim())
}

/// The text of the `fo:bookmark-title` of a bookmark.
fn extract_bookmark_title(fo_tree: &FoTree, bookmark_id: NodeId) -> String {
    let title = fo_tree
        .children(bookmark_id)
        .into_iter()
        .find(|&id| {
            let node = fo_tree.get(id);
            node.is_some_and(|node| matches!(node.data, FoNodeData::BookmarkTitle))
        })
        .map(|id| extract_text_content(fo_tree, id))
        .unwrap_or_default();
    if title.is_empty() {
        "Untitled".to_string()
    } else {
        title
    }
}

/// The text of a node and everything in it, white space collapsed.
fn extract_text_content(fo_tree: &FoTree, node_id: NodeId) -> String {
    fn collect(fo_tree: &FoTree, id: NodeId, text: &mut String) {
        if let Some(FoNodeData::Text(content)) = fo_tree.get(id).map(|node| &node.data) {
            text.push_str(content);
        }
        for child in fo_tree.children(id) {
            collect(fo_tree, child, text);
        }
    }
    let mut text = String::new();
    collect(fo_tree, node_id, &mut text);
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fop_core::FoTreeBuilder;
    use std::io::Cursor;

    #[test]
    fn test_extract_simple_outline() {
        let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:bookmark-tree>
        <fo:bookmark internal-destination="ch1">
            <fo:bookmark-title>Chapter 1</fo:bookmark-title>
        </fo:bookmark>
        <fo:bookmark internal-destination="ch2">
            <fo:bookmark-title>Chapter 2</fo:bookmark-title>
        </fo:bookmark>
    </fo:bookmark-tree>
</fo:root>"#;

        let cursor = Cursor::new(xml);
        let builder = FoTreeBuilder::new();
        let fo_tree = builder.parse(cursor).expect("test: should succeed");

        let outline = extract_outline_from_fo_tree(&fo_tree).expect("test: should succeed");
        assert!(outline.is_some());

        let outline = outline.expect("test: should succeed");
        assert_eq!(outline.items.len(), 2);
        assert_eq!(outline.items[0].title, "Chapter 1");
        assert_eq!(outline.items[1].title, "Chapter 2");
    }

    #[test]
    fn test_extract_nested_outline() {
        let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:bookmark-tree>
        <fo:bookmark internal-destination="ch1">
            <fo:bookmark-title>Chapter 1</fo:bookmark-title>
            <fo:bookmark internal-destination="s1.1">
                <fo:bookmark-title>Section 1.1</fo:bookmark-title>
            </fo:bookmark>
            <fo:bookmark internal-destination="s1.2">
                <fo:bookmark-title>Section 1.2</fo:bookmark-title>
            </fo:bookmark>
        </fo:bookmark>
    </fo:bookmark-tree>
</fo:root>"#;

        let cursor = Cursor::new(xml);
        let builder = FoTreeBuilder::new();
        let fo_tree = builder.parse(cursor).expect("test: should succeed");

        let outline = extract_outline_from_fo_tree(&fo_tree).expect("test: should succeed");
        assert!(outline.is_some());

        let outline = outline.expect("test: should succeed");
        assert_eq!(outline.items.len(), 1);
        assert_eq!(outline.items[0].title, "Chapter 1");
        assert_eq!(outline.items[0].children.len(), 2);
        assert_eq!(outline.items[0].children[0].title, "Section 1.1");
        assert_eq!(outline.items[0].children[1].title, "Section 1.2");
    }

    #[test]
    fn test_no_outline() {
        let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
</fo:root>"#;

        let cursor = Cursor::new(xml);
        let builder = FoTreeBuilder::new();
        let fo_tree = builder.parse(cursor).expect("test: should succeed");

        let outline = extract_outline_from_fo_tree(&fo_tree).expect("test: should succeed");
        assert!(outline.is_none());
    }
}

#[cfg(test)]
mod tests_outline_comprehensive {
    use super::super::document::by_hand::{ByHand, PdfPage};
    use super::super::document::{PdfOutline, PdfOutlineItem};
    use super::*;
    use fop_core::FoTreeBuilder;
    use fop_types::Length;
    use std::io::Cursor;

    fn parse_fo(xml: &'static str) -> fop_core::FoTree {
        let cursor = Cursor::new(xml);
        let builder = FoTreeBuilder::new();
        builder.parse(cursor).expect("test: should succeed")
    }

    // ── PdfOutlineItem construction ───────────────────────────────────────────

    #[test]
    fn test_outline_item_title_and_page_ref() {
        let item = PdfOutlineItem {
            title: "Introduction".to_string(),
            page_index: Some(0),
            internal_destination: None,
            external_destination: None,
            children: vec![],
        };
        assert_eq!(item.title, "Introduction");
        assert_eq!(item.page_index, Some(0));
        assert!(item.external_destination.is_none());
        assert!(item.children.is_empty());
    }

    #[test]
    fn test_outline_item_external_destination() {
        let item = PdfOutlineItem {
            title: "External Link".to_string(),
            page_index: None,
            internal_destination: None,
            external_destination: Some("https://example.com".to_string()),
            children: vec![],
        };
        assert!(item.page_index.is_none());
        assert_eq!(
            item.external_destination.as_deref(),
            Some("https://example.com")
        );
    }

    #[test]
    fn test_outline_item_clone() {
        let item = PdfOutlineItem {
            title: "Chapter".to_string(),
            page_index: Some(2),
            internal_destination: None,
            external_destination: None,
            children: vec![],
        };
        let cloned = item.clone();
        assert_eq!(cloned.title, "Chapter");
        assert_eq!(cloned.page_index, Some(2));
    }

    // ── Sibling outline items ─────────────────────────────────────────────────

    #[test]
    fn test_sibling_outline_items_three_siblings() {
        let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:bookmark-tree>
        <fo:bookmark internal-destination="p1">
            <fo:bookmark-title>Part 1</fo:bookmark-title>
        </fo:bookmark>
        <fo:bookmark internal-destination="p2">
            <fo:bookmark-title>Part 2</fo:bookmark-title>
        </fo:bookmark>
        <fo:bookmark internal-destination="p3">
            <fo:bookmark-title>Part 3</fo:bookmark-title>
        </fo:bookmark>
    </fo:bookmark-tree>
</fo:root>"#;
        let fo = parse_fo(xml);
        let outline = extract_outline_from_fo_tree(&fo)
            .expect("test: should succeed")
            .expect("test: should succeed");
        assert_eq!(outline.items.len(), 3);
        assert_eq!(outline.items[0].title, "Part 1");
        assert_eq!(outline.items[1].title, "Part 2");
        assert_eq!(outline.items[2].title, "Part 3");
    }

    // ── Nested children (3 levels deep) ──────────────────────────────────────

    #[test]
    fn test_three_level_nested_outline() {
        let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:bookmark-tree>
        <fo:bookmark internal-destination="ch1">
            <fo:bookmark-title>Chapter 1</fo:bookmark-title>
            <fo:bookmark internal-destination="s1">
                <fo:bookmark-title>Section 1</fo:bookmark-title>
                <fo:bookmark internal-destination="ss1">
                    <fo:bookmark-title>Subsection 1</fo:bookmark-title>
                </fo:bookmark>
            </fo:bookmark>
        </fo:bookmark>
    </fo:bookmark-tree>
</fo:root>"#;
        let fo = parse_fo(xml);
        let outline = extract_outline_from_fo_tree(&fo)
            .expect("test: should succeed")
            .expect("test: should succeed");
        assert_eq!(outline.items.len(), 1);
        let ch1 = &outline.items[0];
        assert_eq!(ch1.title, "Chapter 1");
        assert_eq!(ch1.children.len(), 1);
        let s1 = &ch1.children[0];
        assert_eq!(s1.title, "Section 1");
        assert_eq!(s1.children.len(), 1);
        assert_eq!(s1.children[0].title, "Subsection 1");
    }

    // ── /Outlines dict structure in generated PDF ─────────────────────────────

    #[test]
    fn test_outlines_dict_present_in_pdf_bytes() {
        let mut doc = ByHand::new();
        let outline = PdfOutline {
            items: vec![PdfOutlineItem {
                title: "Only Chapter".to_string(),
                page_index: Some(0),
                internal_destination: None,
                external_destination: None,
                children: vec![],
            }],
        };
        doc.set_outline(outline);
        doc.add_page(PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0)));
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("/Outlines"));
    }

    #[test]
    fn test_catalog_references_outlines() {
        let mut doc = ByHand::new();
        let outline = PdfOutline {
            items: vec![PdfOutlineItem {
                title: "Intro".to_string(),
                page_index: Some(0),
                internal_destination: None,
                external_destination: None,
                children: vec![],
            }],
        };
        doc.set_outline(outline);
        doc.add_page(PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0)));
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        let (_, rest) = s.split_once("/Outlines ").expect("test: catalog");
        let (number, _) = rest.split_once(" 0 R").expect("test: reference");
        let outline = format!("\n{number} 0 obj\n<<\n/Type /Outlines");
        assert!(s.contains(&outline), "object {number}");
    }

    #[test]
    fn test_outline_title_appears_in_pdf_bytes() {
        let mut doc = ByHand::new();
        let outline = PdfOutline {
            items: vec![
                PdfOutlineItem {
                    title: "Alpha Chapter".to_string(),
                    page_index: Some(0),
                    internal_destination: None,
                    external_destination: None,
                    children: vec![],
                },
                PdfOutlineItem {
                    title: "Beta Chapter".to_string(),
                    page_index: Some(0),
                    internal_destination: None,
                    external_destination: None,
                    children: vec![],
                },
            ],
        };
        doc.set_outline(outline);
        doc.add_page(PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0)));
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(s.contains("Alpha Chapter"));
        assert!(s.contains("Beta Chapter"));
    }

    // ── Count field: total descendants ───────────────────────────────────────

    #[test]
    fn test_outline_count_reflected_in_pdf() {
        // Two top-level items → /Count 2 in /Outlines root dict
        let mut doc = ByHand::new();
        let outline = PdfOutline {
            items: vec![
                PdfOutlineItem {
                    title: "Item A".to_string(),
                    page_index: Some(0),
                    internal_destination: None,
                    external_destination: None,
                    children: vec![],
                },
                PdfOutlineItem {
                    title: "Item B".to_string(),
                    page_index: Some(0),
                    internal_destination: None,
                    external_destination: None,
                    children: vec![],
                },
            ],
        };
        doc.set_outline(outline);
        doc.add_page(PdfPage::new(Length::from_mm(210.0), Length::from_mm(297.0)));
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        // Outlines root has /Count 2
        assert!(s.contains("/Count 2"));
    }

    // ── No outline → no /Outlines in catalog ─────────────────────────────────

    #[test]
    fn test_no_outline_no_outlines_in_catalog() {
        let doc = ByHand::new();
        let bytes = doc.to_bytes().expect("test: should succeed");
        let s = String::from_utf8_lossy(&bytes);
        assert!(!s.contains("/Outlines 4 0 R"));
    }

    // ── PdfOutline struct ─────────────────────────────────────────────────────

    #[test]
    fn test_pdf_outline_items_count() {
        let outline = PdfOutline {
            items: vec![
                PdfOutlineItem {
                    title: "A".to_string(),
                    page_index: Some(0),
                    internal_destination: None,
                    external_destination: None,
                    children: vec![],
                },
                PdfOutlineItem {
                    title: "B".to_string(),
                    page_index: Some(1),
                    internal_destination: None,
                    external_destination: None,
                    children: vec![],
                },
                PdfOutlineItem {
                    title: "C".to_string(),
                    page_index: Some(2),
                    internal_destination: None,
                    external_destination: None,
                    children: vec![],
                },
            ],
        };
        assert_eq!(outline.items.len(), 3);
    }

    #[test]
    fn test_bookmark_untitled_defaults_to_untitled() {
        // A bookmark without a bookmark-title child should get "Untitled"
        let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4">
            <fo:region-body/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:bookmark-tree>
        <fo:bookmark internal-destination="x">
        </fo:bookmark>
    </fo:bookmark-tree>
</fo:root>"#;
        let fo = parse_fo(xml);
        let outline = extract_outline_from_fo_tree(&fo)
            .expect("test: should succeed")
            .expect("test: should succeed");
        assert_eq!(outline.items[0].title, "Untitled");
    }
}
