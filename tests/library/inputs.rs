use super::*;
use fop::{check, AccessPolicy, ErrorKind, Format, Stylesheet};

/// Writes the content of `a` in the document element, and a parameter after it.
fn stylesheet() -> String {
    let page = document("<fo:block><xsl:value-of select=\"concat(/a, $end)\"/></fo:block>");
    let page = page.split_once("?>").expect("test: declaration").1;
    format!(
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\">\n\
         <xsl:output method=\"xml\"/><xsl:param name=\"end\"/>\n\
         <xsl:template match=\"/\">{page}</xsl:template></xsl:stylesheet>"
    )
}

#[test]
fn text_bytes_file_and_reader() {
    let fo = document("<fo:block>café</fo:block>");
    let directory = directory();
    let path = write(&directory, "a.fo", &fo);
    let reader = fo.as_bytes();
    for input in [
        Input::text(&fo),
        Input::bytes(fo.as_bytes()),
        Input::file(&path),
        Input::reader(reader),
    ] {
        let text = text_of(input, &Context::new()).expect("test: converted");
        assert_eq!(text.trim(), "café");
    }
}

/// XML 1.0, 4.3.3: bytes have the encoding that they declare. A text has none any more.
#[test]
fn encodings() {
    let fo = document("<fo:block>café</fo:block>")
        .replace("\"1.0\"?", "\"1.0\" encoding=\"ISO-8859-1\"?");
    let latin: Vec<u8> = fo
        .chars()
        .map(|c| u8::try_from(u32::from(c)).expect("test: ISO 8859-1"))
        .collect();
    for input in [Input::text(&fo), Input::bytes(&latin)] {
        let text = text_of(input, &Context::new()).expect("test: converted");
        assert_eq!(text.trim(), "café");
    }
}

#[test]
fn a_stylesheet_with_parameters() {
    let sheet = stylesheet();
    for (parameter, expected) in [(None, "Tea"), (Some("pot"), "Teapot")] {
        let mut stylesheet = Stylesheet::text(&sheet);
        if let Some(value) = parameter {
            stylesheet = stylesheet.with_parameter("end", value);
        }
        let input = Input::text("<a>Tea</a>").with_stylesheet(stylesheet);
        let text = text_of(input, &Context::new()).expect("test: converted");
        assert_eq!(text.trim(), expected);
    }
}

/// The document brings in no file that nobody has allowed, however it is given, and also not
/// where the program allows every file (a decision of the owner for 0.2.0).
#[test]
fn external_entities_need_a_permission() {
    let directory = directory();
    let secret = write(&directory, "secret.txt", "TOPSECRET");
    let uri = fop::Uri::from_file_path(&secret).expect("test: a path");
    let text = format!("<!DOCTYPE a [<!ENTITY e SYSTEM \"{uri}\">]>\n<a>&e;</a>");
    let path = write(&directory, "a.xml", &text);
    let sheet = stylesheet();
    let any = AccessPolicy::any_local_file();
    let entities = (any.clone()).allow_kind(fop_resources::ResourceKind::InputEntity, true);
    let below = AccessPolicy::below([directory.path().to_path_buf()]);
    let with = |policy| Context::new().with_access(policy).expect("test: access");
    for (context, is_allowed) in [
        (Context::new(), false),
        (with(&any), false),
        (with(&entities), true),
        (with(&below), true),
    ] {
        for input in [
            Input::text(&text),
            Input::bytes(text.as_bytes()),
            Input::file(&path),
            Input::reader(text.as_bytes()),
        ] {
            let input = input.with_stylesheet(Stylesheet::text(&sheet));
            let result = text_of(input, &context);
            if is_allowed {
                assert_eq!(result.expect("test: allowed").trim(), "TOPSECRET");
                continue;
            }
            let error = result.expect_err("test: refused");
            assert_eq!(error.kind(), ErrorKind::Document);
            assert_eq!(error.code(), Some(fop::Error::EXTERNAL_ENTITY));
            let place = error.location().map(|place| (place.line, place.column));
            assert_eq!(place, Some((2, 4)));
            let message = error.explain();
            assert!(message.contains("the external entity &e; ("), "{message}");
            assert!(!message.contains("TOPSECRET"), "{message}");
        }
    }
}

/// `xsl:include` follows the access policy, but a file that the caller names does not.
#[test]
fn access_of_stylesheets() {
    let directory = directory();
    let including = stylesheet().replace(
        "<xsl:output method=\"xml\"/>",
        "<xsl:include href=\"part.xsl\"/><xsl:output method=\"xml\"/>",
    );
    let main = write(&directory, "main.xsl", including);
    write(
        &directory,
        "part.xsl",
        "<xsl:stylesheet version=\"1.0\" xmlns:xsl=\"http://www.w3.org/1999/XSL/Transform\"/>",
    );
    let input = || Input::text("<a>Tea</a>").with_stylesheet(Stylesheet::file(&main));
    let error = text_of(input(), &Context::new()).expect_err("test: denied");
    assert_eq!(error.kind(), ErrorKind::Stylesheet);
    assert!(error.explain().contains("part.xsl"), "{}", error.explain());

    let policy = AccessPolicy::below([directory.path().to_path_buf()]);
    let context = Context::new().with_access(&policy).expect("test: access");
    assert_eq!(
        text_of(input(), &context).expect("test: converted").trim(),
        "Tea"
    );
}

/// References are relative to the file, and only an allowed one is read.
#[test]
fn pictures_next_to_the_document() {
    // A bitmap with one red pixel: file header, BITMAPINFOHEADER and one row
    let mut bmp = b"BM".to_vec();
    for number in [58_u32, 0, 54, 40, 1, 1] {
        bmp.extend(number.to_le_bytes());
    }
    bmp.extend([1, 0, 24, 0]);
    bmp.extend([0; 24]);
    bmp.extend([0, 0, 255, 0]);
    let directory = directory();
    write(&directory, "red.bmp", bmp);
    let fo = document("<fo:block><fo:external-graphic src=\"red.bmp\"/></fo:block>");
    let path = write(&directory, "a.fo", fo);
    let svg = |context: &Context| {
        let (svg, report) = convert(Input::file(&path), Format::Svg, context)?;
        let svg = String::from_utf8(svg).expect("test: UTF-8");
        Result::Ok((svg.contains("<image"), report))
    };
    let (has_image, report) = svg(&Context::new()).expect("test: converted");
    assert!(!has_image);
    assert_eq!(ids(&report), ["resources.denied"]);

    let policy = AccessPolicy::below([directory.path().to_path_buf()]);
    let context = Context::new().with_access(&policy).expect("test: access");
    let (has_image, report) = svg(&context).expect("test: converted");
    assert!(has_image && report.events.is_empty());
}

#[test]
fn check_reads_without_converting() {
    let fo = document("<fo:block colour=\"red\">A</fo:block>");
    let report = check(Input::text(&fo), &Context::new()).expect("test: readable");
    assert_eq!((report.pages, report.bytes), (0, 0));
    assert_eq!(ids(&report), ["fo.unknown-property"]);
    let error = check(Input::text("<a"), &Context::new()).expect_err("test: broken");
    assert_eq!(error.kind(), ErrorKind::Document);
}
