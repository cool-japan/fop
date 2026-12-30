use super::*;
use fop::{Error, ErrorKind, Format, Location, Stylesheet};

fn failure(input: Input<'_>, context: &Context) -> Error {
    convert(input, Format::Pdf, context).expect_err("test: must fail")
}

#[test]
fn a_document_that_is_not_well_formed() {
    // The flow starts on line 5, and the end tag that does not match is on line 6.
    let fo = document("<fo:block>\n  </fo:inline>");
    let error = failure(Input::text(&fo), &Context::new());
    assert_eq!(error.kind(), ErrorKind::Document);
    assert_eq!(error.location(), Some(Location::new(6, 3)));
    assert_eq!((error.file(), error.code()), (None, None));
    assert!(std::error::Error::source(&error).is_some());
}

#[test]
fn a_stylesheet_that_is_wrong() {
    let sheet = "<xsl:stylesheet version=\"1.0\" \
                 xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\n\
                 <xsl:template match=\"/\">\n\
                 <xsl:value-of select=\"/a[\"/>\n\
                 </xsl:template></xsl:stylesheet>";
    let stylesheet = Stylesheet::text(sheet).with_name("a.xsl");
    let input = Input::text("<a/>").with_stylesheet(stylesheet);
    let error = failure(input, &Context::new());
    assert_eq!(error.kind(), ErrorKind::Stylesheet);
    assert_eq!(error.location().map(|place| place.line), Some(3));
    assert_eq!(error.file(), Some("a.xsl"));
    // XPath 1.0 has no codes; XSLT 2.0 and 3.0 call a syntax error XPST0003.
    assert_eq!(error.code(), Some("XPST0003"));
}

/// Which of the two files is not well-formed decides about the kind.
#[test]
fn a_stylesheet_or_a_document_that_is_not_well_formed() {
    let sheet = "<xsl:stylesheet version=\"1.0\" \
                 xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"/>";
    for (document, sheet, kind) in [
        ("<a/>", "<b></c>", ErrorKind::Stylesheet),
        ("<b></c>", sheet, ErrorKind::Document),
    ] {
        let input = Input::text(document).with_stylesheet(Stylesheet::text(sheet));
        let error = failure(input, &Context::new());
        assert_eq!(error.kind(), kind, "{}", error.explain());
        assert_eq!(error.location().map(|place| place.line), Some(1));
    }
}

#[test]
fn a_file_that_does_not_exist() {
    let directory = directory();
    let missing = directory.path().join("none.fo");
    let error = failure(Input::file(&missing), &Context::new());
    assert_eq!(error.kind(), ErrorKind::Io);
    assert!(error.explain().contains("none.fo"));

    let fo = document("<fo:block/>");
    let output = Output::to_file(Format::Pdf, directory.path().join("none/a.pdf"));
    let error = process(Input::text(&fo), output, &Context::new()).expect_err("test: no directory");
    assert_eq!(error.kind(), ErrorKind::Io);
}

#[test]
fn a_configuration_file_that_is_wrong() {
    let directory = directory();
    let file = write(&directory, "fop.xconf", "<fop>\n<renderers></fop>");
    let context = Context::new().with_configuration_file(&file);
    let error = failure(Input::text(document("")), &context);
    assert_eq!(error.kind(), ErrorKind::Options);
    assert_eq!(error.location().map(|place| place.line), Some(2));
    assert!(error.file().is_some_and(|name| name.ends_with("fop.xconf")));
}
