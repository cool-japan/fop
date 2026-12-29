//! The time that stylesheets see. It is set for the whole process, so this has a file of its own.

use fop_context::Context;
use fop_core::FoNodeData;
use fop_xslt::{set_time_source, Source, TimeSourceIsSet, Transformation};
use std::time::Duration;

/// 1000000000 seconds after 1970 it was 2001-09-09T01:46:40Z.
#[test]
fn stylesheets_use_the_time_source() {
    let billion = || Duration::from_secs(1_000_000_000);
    assert_eq!(set_time_source(billion), Ok(()));
    let stylesheet = "<xsl:stylesheet version=\"2.0\" \
         xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\" \
         xmlns:fo=\"http://www.w3.org/1999/XSL/Format\"><xsl:template match=\"/\"><fo:root>\
         <fo:page-sequence master-reference=\"p\"><fo:flow flow-name=\"f\"><fo:block>\
         <xsl:value-of select=\"adjust-dateTime-to-timezone(current-dateTime(), \
         xs:dayTimeDuration('PT0H'))\" xmlns:xs=\"http://www.w3.org/2001/XMLSchema\"/>\
         </fo:block></fo:flow></fo:page-sequence></fo:root></xsl:template></xsl:stylesheet>";
    let result = Transformation::new(Source::new("time.xsl", stylesheet.as_bytes()))
        .run(&Context::default(), Source::new("a.xml", b"<a/>"));
    let result = result.expect("test: transformation");
    let tree = result.fo_tree(Default::default()).expect("test: FO");
    let text: String = tree
        .iter()
        .filter_map(|(_, node)| match &node.data {
            FoNodeData::Text(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(text, "2001-09-09T01:46:40Z");
    assert_eq!(set_time_source(|| Duration::ZERO), Err(TimeSourceIsSet));
}
