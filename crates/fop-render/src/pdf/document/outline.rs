//! The outline of a document (bookmarks; ISO 32000-1, 12.3.3)

use std::io::Write;

use super::object::{ObjectRef, ObjectWriter, PdfDict, PdfValue};
use super::serialize::ascii_uri;
use super::types::{PdfOutline, PdfOutlineItem, Targets};
use fop_types::Result;

/// The number of items and all their descendants. All of them are open, so that is
/// also what `/Count` has to be (table 153).
fn count_items(items: &[PdfOutlineItem]) -> usize {
    let below: usize = items.iter().map(|item| count_items(&item.children)).sum();
    items.len() + below
}

/// Write the outline, whose root is `root`
pub(super) fn write_outline(
    writer: &mut ObjectWriter<impl Write>,
    outline: &PdfOutline,
    root: ObjectRef,
    targets: &Targets,
) -> Result<()> {
    let mut dict = PdfDict::of_type("Outlines");
    write_items(writer, &outline.items, root, &mut dict, targets)?;
    writer.write_dict(root, dict)
}

/// Write the children of `parent` and add the entries about them to its dictionary
fn write_items(
    writer: &mut ObjectWriter<impl Write>,
    items: &[PdfOutlineItem],
    parent: ObjectRef,
    parent_dict: &mut PdfDict,
    targets: &Targets,
) -> Result<()> {
    let objects = writer.allocate_many(items.len());
    let (Some(&first), Some(&last)) = (objects.first(), objects.last()) else {
        return Ok(());
    };
    parent_dict.insert("First", first);
    parent_dict.insert("Last", last);
    parent_dict.insert("Count", count_items(items) as i64);
    for (index, (item, &object)) in items.iter().zip(&objects).enumerate() {
        let mut dict = PdfDict::new()
            .with("Title", PdfValue::text(&item.title))
            .with("Parent", parent);
        if let Some(&previous) = index.checked_sub(1).and_then(|i| objects.get(i)) {
            dict.insert("Prev", previous);
        }
        if let Some(&next) = objects.get(index + 1) {
            dict.insert("Next", next);
        }
        if let Some(uri) = &item.external_destination {
            let action = PdfDict::new()
                .with("S", PdfValue::name("URI"))
                .with("URI", PdfValue::Bytes(ascii_uri(uri)));
            dict.insert("A", action);
        } else if let Some(id) = &item.internal_destination {
            dict.insert("Dest", targets.destination(id, "a bookmark"));
        } else if let Some(&page) = item.page_index.and_then(|i| targets.pages.get(i)) {
            // The page as the reader shows it
            let fit = [PdfValue::Null, PdfValue::Null, PdfValue::Null];
            let mut destination = vec![page.into(), PdfValue::name("XYZ")];
            destination.extend(fit);
            dict.insert("Dest", destination);
        }
        write_items(writer, &item.children, object, &mut dict, targets)?;
        writer.write_dict(object, dict)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::types::Destination;
    use super::*;
    use std::collections::HashMap;

    fn item(title: &str, children: Vec<PdfOutlineItem>) -> PdfOutlineItem {
        PdfOutlineItem {
            title: title.to_string(),
            page_index: Some(0),
            internal_destination: None,
            external_destination: None,
            children,
        }
    }

    /// The outline object that contains `entry`; the page is object 1
    fn written(items: Vec<PdfOutlineItem>, entry: &str) -> String {
        let mut writer = ObjectWriter::new(Vec::new(), "1.4", false, None).expect("test: writer");
        let pages = writer.allocate_many(2);
        let root = writer.allocate();
        let chapter = Destination {
            page_index: 1,
            left: 72.0,
            top: 600.5,
        };
        let targets = Targets {
            pages: &pages,
            destinations: &HashMap::from([("ch2".to_string(), chapter)]),
        };
        write_outline(&mut writer, &PdfOutline { items }, root, &targets).expect("test: writable");
        let text = String::from_utf8_lossy(writer.output()).into_owned();
        let mut objects = text.split("endobj").filter(|object| object.contains(entry));
        let object = objects.next().expect("test: object").to_string();
        assert!(objects.next().is_none(), "{entry} is there twice");
        object
    }

    /// ISO 32000-1, table 153: the number of visible descendants at all levels
    #[test]
    fn an_item_counts_all_its_descendants() {
        let tree = || {
            let inner = vec![item("b", vec![item("c", vec![])]), item("d", vec![])];
            vec![item("a", inner)]
        };
        assert!(written(tree(), "/Type /Outlines").contains("/Count 4\n"));
        let a = written(tree(), "/Title (a)");
        assert!(a.contains("/Count 3\n") && a.contains("/First 5 0 R\n/Last 6 0 R\n"));
        let b = written(tree(), "/Title (b)");
        assert!(b.contains("/Count 1\n") && b.contains("/Next 6 0 R\n"));
        assert!(written(tree(), "/Title (d)").contains("/Prev 5 0 R\n"));
        assert!(!written(tree(), "/Title (c)").contains("/Count"));
    }

    #[test]
    fn an_external_bookmark_opens_its_uri() {
        let mut external = item("web", vec![]);
        external.external_destination = Some("https://example.org/(x)".to_string());
        let web = written(vec![external], "/Title (web)");
        assert!(web.contains("/URI (https://example.org/\\(x\\))"), "{web}");
        assert!(web.contains("/S /URI") && !web.contains("/Dest"));
    }

    /// ISO 32000-1, 12.3.2.2
    #[test]
    fn an_internal_bookmark_leads_to_its_element() {
        let to = |id: &str| PdfOutlineItem {
            internal_destination: Some(id.to_string()),
            ..item(id, vec![])
        };
        let known = written(vec![to("ch2"), to("nowhere")], "/Title (ch2)");
        assert!(
            known.contains("/Dest [2 0 R /XYZ 72 600.5 null]\n"),
            "{known}"
        );
        let unknown = written(vec![to("ch2"), to("nowhere")], "/Title (nowhere)");
        assert!(unknown.contains("/Dest (nowhere)\n"), "{unknown}");
    }
}
