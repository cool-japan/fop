use super::*;
use oxiarc_deflate::gzip_compress;

fn points(tag: &str) -> Option<(f64, f64)> {
    let info = probe(tag.as_bytes()).ok()?;
    let (width, height) = info.intrinsic_size(72.0);
    Some((width.to_pt(), height.to_pt()))
}

#[test]
fn images_tell_their_size() {
    for (xml, expected) in [
        // A pixel is 0.75pt.
        (r#"<svg width="40" height="8px"/>"#, Some((30.0, 6.0))),
        (r#"<svg width='1in' height='12pt'>"#, Some((72.0, 12.0))),
        (r#"<svg width="2.54cm" height="25.4mm"/>"#, Some((72.0, 72.0))),
        (r#"<svg width="1e2" height="1.5E+1px"/>"#, Some((75.0, 11.25))),
        // 12 and 20 pixels are the size of the font.
        (r#"<svg width="2em" height="2ex"/>"#, Some((18.0, 9.0))),
        (r#"<svg font-size="20" width="2em" height="1"/>"#, Some((30.0, 0.75))),
        (
            "<?xml version=\"1.0\"?><!-- <svg width='1'> --><s:svg xmlns:s=\"x\" viewBox=\"0 0 100,40\"/>",
            Some((75.0, 30.0)),
        ),
        (
            "<!DOCTYPE svg [ <!ENTITY a '<svg width=\"1\">'> ]><svg width='4' height='8'/>",
            Some((3.0, 6.0)),
        ),
        (r#"<svg width="10pt" viewBox="0 0 5 20"/>"#, Some((10.0, 40.0))),
        (r#"<svg height="10pt" viewBox="0 0 5 20"/>"#, Some((2.5, 10.0))),
        (r#"<svg stroke-width="3" title="a > b" height="1pt" width="2pt"/>"#, Some((2.0, 1.0))),
        // 50% of the width 40 and 100% of the height 20
        (r#"<svg width="50%" height="100%" viewBox="0 0 40 20"/>"#, Some((15.0, 15.0))),
        // What is not given is 100 pixels, as in Apache FOP.
        (r#"<svg width="100%" height="8"/>"#, Some((75.0, 6.0))),
        (r#"<svg width="é" height="=8"/>"#, Some((75.0, 75.0))),
        ("<svg/>", Some((75.0, 75.0))),
        (r#"<svg width="0" height="8"/>"#, None),
        (r#"<svg width="-3" height="8"/>"#, None),
        (r#"<svg width="1e999" height="8"/>"#, None),
        ("<svg width=", None),
        ("<!-- ", None),
        ("", None),
    ] {
        assert_eq!(points(xml), expected, "{xml}");
    }
}

#[test]
fn a_view_box_is_noted() {
    let vector = |xml: &str| probe(xml.as_bytes()).expect("test: an image").vector;
    let with = vector(r#"<svg width="30" height="20" viewBox="0 0 3 2"/>"#).expect("test: SVG");
    assert_eq!((with.width, with.height), (30.0, 20.0));
    assert!(with.has_view_box);
    // One without an area is an error, which leaves the attribute out.
    for tag in [
        "<svg/>",
        r#"<svg viewBox="0 0 0 2"/>"#,
        r#"<svg viewBox="0 0 3"/>"#,
    ] {
        assert!(!vector(tag).expect("test: SVG").has_view_box, "{tag}");
    }
}

const LIMIT: u64 = 1000;

fn text_of(source: &[u8]) -> Result<String, ImageError> {
    let text = normalize(source.into(), LIMIT)?;
    Ok(String::from_utf8(text.to_vec()).expect("test: UTF-8"))
}

#[test]
fn compressed_images_are_unpacked_within_the_limit() {
    let gzip = |data: &[u8]| gzip_compress(data, 6).expect("test: compress");
    let svg = "<svg width='1' height='1'/>";
    assert_eq!(text_of(&gzip(svg.as_bytes())).as_deref(), Ok(svg));
    let full = format!("{svg}{}", " ".repeat(LIMIT as usize - svg.len()));
    assert_eq!(text_of(&gzip(full.as_bytes())).as_deref(), Ok(&*full));
    // A megabyte in a kilobyte
    let bomb = gzip(format!("{svg}{}", " ".repeat(1 << 20)).as_bytes());
    assert!(bomb.len() < 2000);
    let error = text_of(&bomb).expect_err("test: too long");
    assert_eq!(error, ResourceError::TooLarge { maximum: LIMIT }.into());
    let error = text_of(&gzip(b"a text")).expect_err("test: no image");
    assert_eq!(error, ImageError::UnsupportedFormat(ImageFormat::Unknown));
    let mut damaged = gzip(svg.as_bytes());
    damaged.truncate(damaged.len() - 9);
    let error = text_of(&damaged).expect_err("test: damaged");
    assert!(matches!(error, ImageError::Damaged { .. }), "{error}");
}

#[test]
fn other_encodings_become_utf_8() {
    let svg = "<svg><title>\u{e9}\u{1f600}</title></svg>";
    for (mark, order) in [
        ([0xff, 0xfe], u16::to_le_bytes as fn(u16) -> [u8; 2]),
        ([0xfe, 0xff], u16::to_be_bytes),
    ] {
        let mut file = mark.to_vec();
        file.extend(svg.encode_utf16().flat_map(order));
        assert_eq!(text_of(&file).as_deref(), Ok(svg));
    }
    let latin = b"<?xml version='1.0' encoding='ISO-8859-1'?><svg><title>\xe9</title></svg>";
    assert!(text_of(latin).is_ok_and(|text| text.contains("<title>\u{e9}</title>")));
    let unmarked = b"<svg><title>\xe9</title></svg>";
    assert!(matches!(text_of(unmarked), Err(ImageError::Damaged { .. })));
    let unknown = b"<?xml version='1.0' encoding='Shift_JIS'?><svg><title>\x82\xa0</title></svg>";
    let error = text_of(unknown).expect_err("test: encoding");
    assert!(error.to_string().contains("shift_jis"), "{error}");
}

#[test]
fn other_files_stay_as_they_are() {
    for file in [&b"\xff\xfe1"[..], b"\x89PNG\r\n\x1a\n", b"\xff\xfea\0", b""] {
        assert_eq!(normalize(file.into(), LIMIT).as_deref(), Ok(file));
    }
}
