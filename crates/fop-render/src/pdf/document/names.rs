//! Name trees and number trees (ISO 32000-1, 7.9.6 and 7.9.7)

use super::object::{ObjectWriter, PdfDict, PdfValue};
use fop_types::Result;
use std::io::Write;

/// Pairs in a node. PDF/A-1 allows 8191 elements in an array.
const PAIRS: usize = 1000;

/// Writes the leaves of a tree, unless it is so small that the root has everything, and
/// returns the root. `key` is `Names` or `Nums`; the pairs have to be in order.
pub(super) fn tree(
    writer: &mut ObjectWriter<impl Write>,
    key: &str,
    pairs: Vec<(PdfValue, PdfValue)>,
) -> Result<PdfDict> {
    let flat = |pairs: &[(PdfValue, PdfValue)]| -> Vec<PdfValue> {
        let elements = pairs.iter().flat_map(|(key, value)| [key, value]);
        elements.cloned().collect()
    };
    if pairs.len() <= PAIRS {
        return Ok(PdfDict::new().with(key, flat(&pairs)));
    }
    let mut kids = Vec::new();
    for leaf in pairs.chunks(PAIRS) {
        let ends = [leaf.first(), leaf.last()].into_iter().flatten();
        let limits: Vec<PdfValue> = ends.map(|(key, _)| key.clone()).collect();
        let target = writer.allocate();
        let dict = PdfDict::new().with("Limits", limits).with(key, flat(leaf));
        writer.write_dict(target, dict)?;
        kids.push(target.into());
    }
    Ok(PdfDict::new().with("Kids", kids))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(count: i64) -> Vec<(PdfValue, PdfValue)> {
        (0..count).map(|n| (n.into(), PdfValue::Null)).collect()
    }

    #[test]
    fn a_large_tree_has_leaves_with_limits() {
        let mut writer = ObjectWriter::new(Vec::new(), "1.4", false, None).expect("test: writer");
        let small = tree(&mut writer, "Nums", entries(1000)).expect("test: writable");
        let numbers = small.get("Nums").and_then(PdfValue::as_array);
        assert_eq!(numbers.map(<[_]>::len), Some(2000));
        let large = tree(&mut writer, "Nums", entries(1001)).expect("test: writable");
        let kids = large.get("Kids").and_then(PdfValue::as_array);
        assert_eq!(kids.map(<[_]>::len), Some(2));
        let text = String::from_utf8_lossy(writer.output()).into_owned();
        for limits in ["/Limits [0 999]", "/Limits [1000 1000]"] {
            assert!(text.contains(limits), "{limits}");
        }
    }
}
