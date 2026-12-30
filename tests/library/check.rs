//! `fop::check`: what is wrong with a document without laying it out

use crate::convert;
use fop::{check, Context, ErrorKind, Event, Format, Input, Severity};

/// Every kind of name that leads nowhere, each in a line of its own. An id that does not exist
/// is reported once, however many references to it there are.
const LOST: &str = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" xmlns:fox="http://xmlgraphics.apache.org/fop/extensions">
<fo:layout-master-set>
<fo:simple-page-master master-name="a" page-width="300pt" page-height="400pt"><fo:region-body/><fo:region-before extent="20pt"/></fo:simple-page-master>
<fo:simple-page-master master-name="a"><fo:region-body/></fo:simple-page-master>
<fo:simple-page-master master-name="b" page-width="300pt" page-height="400pt"><fo:region-body region-name="other"/></fo:simple-page-master>
<fo:page-sequence-master master-name="s"><fo:single-page-master-reference master-reference="none"/><fo:repeatable-page-master-reference master-reference="b"/></fo:page-sequence-master>
</fo:layout-master-set>
<fox:destination internal-destination="gone1"/>
<fo:bookmark-tree>
<fo:bookmark internal-destination="gone2"><fo:bookmark-title>B</fo:bookmark-title></fo:bookmark>
</fo:bookmark-tree>
<fo:page-sequence master-reference="a">
<fo:static-content flow-name="head"><fo:block>H</fo:block></fo:static-content>
<fo:static-content flow-name="xsl-region-before"><fo:block>1</fo:block></fo:static-content>
<fo:static-content flow-name="xsl-region-before"><fo:block>2</fo:block></fo:static-content>
<fo:flow flow-name="xsl-region-body"><fo:block id="here">text</fo:block>
<fo:block id="here">twice</fo:block>
<fo:block><fo:page-number-citation ref-id="gone3"/><fo:page-number-citation ref-id="here"/></fo:block>
<fo:block><fo:page-number-citation-last ref-id="gone4"/></fo:block>
<fo:block><fo:basic-link internal-destination="gone5">link</fo:basic-link><fo:basic-link internal-destination="gone6" external-destination="https://a.example/">web</fo:basic-link></fo:block>
<fo:block><fo:page-number-citation/></fo:block>
</fo:flow></fo:page-sequence>
<fo:page-sequence master-reference="s"><fo:flow flow-name="xsl-region-body"><fo:block>text</fo:block></fo:flow></fo:page-sequence>
<fo:page-sequence master-reference="nowhere"><fo:flow flow-name="xsl-region-body"><fo:block>text</fo:block></fo:flow></fo:page-sequence>
</fo:root>"#;

fn sorted(events: &[Event]) -> Vec<(u32, u32, &str, Severity)> {
    let all = events.iter().map(|event| {
        let place = event.location.expect("test: a place");
        (
            place.line as u32,
            place.column as u32,
            event.id.as_str(),
            event.severity,
        )
    });
    let mut all: Vec<_> = all.collect();
    all.sort();
    all
}

#[test]
fn names_that_lead_nowhere_are_found() {
    let report = check(Input::text(LOST), &Context::new()).expect("test: a check");
    assert_eq!((report.pages, report.bytes), (0, 0));
    let (warning, error) = (Severity::Warning, Severity::Error);
    let reference = "layout.unresolved-reference";
    let expected = [
        (4, 1, "layout.repeated-page-master", warning),
        // The region body of "b", which the page sequence of line 23 uses
        (5, 79, "layout.unknown-flow-name", warning),
        (8, 1, reference, warning),
        (10, 1, reference, warning),
        (13, 1, "layout.unknown-flow-name", warning),
        (15, 1, "layout.repeated-flow-name", warning),
        (17, 1, "fo.duplicate-id", warning),
        (18, 11, reference, warning),
        (19, 11, reference, warning),
        (20, 11, reference, warning),
        (21, 11, "fo.missing-property", error),
        (23, 1, "layout.unknown-page-master", warning),
        (24, 1, "layout.unknown-page-master", error),
    ];
    assert_eq!(sorted(&report.events), expected);
    // A conversion says the same.
    let (_, converted) =
        convert(Input::text(LOST), Format::Text, &Context::new()).expect("test: text");
    assert_eq!(sorted(&converted.events), expected);
}

/// With strict validation each of them alone is a reason to refuse the document.
#[test]
fn strict_validation_refuses_such_names() {
    let strict = Context::new().with_strict_validation(true);
    let right =
        crate::document("<fo:block id=\"a\"><fo:page-number-citation ref-id=\"a\"/></fo:block>");
    let report = check(Input::text(&right), &strict).expect("test: a check");
    assert_eq!(report.events, []);
    for (from, to, code) in [
        (
            "ref-id=\"a\"",
            "ref-id=\"b\"",
            "layout.unresolved-reference",
        ),
        ("ref-id=\"a\"", "", "fo.missing-property"),
        (
            "master-reference=\"A\"",
            "master-reference=\"B\"",
            "layout.unknown-page-master",
        ),
        (
            "<fo:region-body/>",
            "<fo:region-body region-name=\"b\"/>",
            "layout.unknown-flow-name",
        ),
    ] {
        let wrong = right.replace(from, to);
        assert_ne!(wrong, right);
        let error = check(Input::text(&wrong), &strict).expect_err("test: refused");
        assert_eq!((error.kind(), error.code()), (ErrorKind::Event, Some(code)));
        assert!(error.location().is_some());
        let error = convert(Input::text(&wrong), Format::Text, &strict);
        assert_eq!(error.expect_err("test: refused").code(), Some(code));
        let report = check(Input::text(&wrong), &Context::new()).expect("test: a check");
        let ids: Vec<_> = report
            .events
            .iter()
            .map(|event| event.id.as_str())
            .collect();
        assert_eq!(ids, [code]);
    }
}

/// What a conversion makes of a document without required properties: the text is there.
#[test]
fn a_document_without_required_properties_has_its_text() {
    let source = r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format"><fo:layout-master-set>
<fo:simple-page-master><fo:region-body/></fo:simple-page-master></fo:layout-master-set>
<fo:page-sequence><fo:static-content><fo:block>head</fo:block></fo:static-content>
<fo:flow><fo:block>one <fo:external-graphic/><fo:page-number-citation/><fo:character/>two<fo:marker>mark</fo:marker></fo:block>
<fo:block><fo:basic-link>three</fo:basic-link></fo:block></fo:flow></fo:page-sequence></fo:root>"#;
    let (data, report) =
        convert(Input::text(source), Format::Text, &Context::new()).expect("test: text");
    let text = String::from_utf8(data).expect("test: UTF-8");
    let words: Vec<_> = text.split_whitespace().collect();
    assert_eq!(words, ["one", "two", "three"]);
    let missing = ("fo.missing-property", Severity::Error);
    let mut expected = vec![(2, missing), (3, missing), (3, missing)];
    expected.extend([(4, missing); 5]);
    let found: Vec<_> = sorted(&report.events)
        .into_iter()
        .filter(|(_, _, id, _)| *id != "fo.invalid-nesting")
        .map(|(line, _, id, severity)| (line, (id, severity)))
        .collect();
    expected.push((5, ("fo.missing-destination", Severity::Warning)));
    assert_eq!(found, expected);
    // It ends the conversion only if the caller wants that.
    let careful = Context::new().with_abort_on(Severity::Error);
    let error = convert(Input::text(source), Format::Text, &careful).expect_err("test: stopped");
    assert_eq!(error.code(), Some("fo.missing-property"));
}
