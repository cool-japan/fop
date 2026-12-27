use super::*;

fn uri(text: &str) -> Uri {
    Uri::parse(text).expect("test: valid URI")
}

fn joined(base: &str, reference: &str) -> String {
    let result = uri(base).join(reference).expect("test: valid reference");
    result.as_str().to_string()
}

#[track_caller]
fn check_rfc(vectors: &[(&str, &str)]) {
    for (reference, target) in vectors {
        assert_eq!(
            joined("http://a/b/c/d;p?q", reference),
            *target,
            "{reference:?}"
        );
    }
}

/// RFC 3986 section 5.4.1, all of it
#[test]
fn normal_examples_of_the_rfc() {
    check_rfc(&[
        ("g:h", "g:h"),
        ("g", "http://a/b/c/g"),
        ("./g", "http://a/b/c/g"),
        ("g/", "http://a/b/c/g/"),
        ("/g", "http://a/g"),
        ("//g", "http://g"),
        ("?y", "http://a/b/c/d;p?y"),
        ("g?y", "http://a/b/c/g?y"),
        ("#s", "http://a/b/c/d;p?q#s"),
        ("g#s", "http://a/b/c/g#s"),
        ("g?y#s", "http://a/b/c/g?y#s"),
        (";x", "http://a/b/c/;x"),
        ("g;x", "http://a/b/c/g;x"),
        ("g;x?y#s", "http://a/b/c/g;x?y#s"),
        ("", "http://a/b/c/d;p?q"),
        (".", "http://a/b/c/"),
        ("./", "http://a/b/c/"),
        ("..", "http://a/b/"),
        ("../", "http://a/b/"),
        ("../g", "http://a/b/g"),
        ("../..", "http://a/"),
        ("../../", "http://a/"),
        ("../../g", "http://a/g"),
    ]);
}

/// RFC 3986 section 5.4.2, all of it; the last one as strict parsers do
#[test]
fn abnormal_examples_of_the_rfc() {
    check_rfc(&[
        ("../../../g", "http://a/g"),
        ("../../../../g", "http://a/g"),
        ("/./g", "http://a/g"),
        ("/../g", "http://a/g"),
        ("g.", "http://a/b/c/g."),
        (".g", "http://a/b/c/.g"),
        ("g..", "http://a/b/c/g.."),
        ("..g", "http://a/b/c/..g"),
        ("./../g", "http://a/b/g"),
        ("./g/.", "http://a/b/c/g/"),
        ("g/./h", "http://a/b/c/g/h"),
        ("g/../h", "http://a/b/c/h"),
        ("g;x=1/./y", "http://a/b/c/g;x=1/y"),
        ("g;x=1/../y", "http://a/b/c/y"),
        ("g?y/./x", "http://a/b/c/g?y/./x"),
        ("g?y/../x", "http://a/b/c/g?y/../x"),
        ("g#s/./x", "http://a/b/c/g#s/./x"),
        ("g#s/../x", "http://a/b/c/g#s/../x"),
        ("http:g", "http:g"),
    ]);
}

/// Section 5.2.4 has these two with every step.
#[test]
fn dot_segments() {
    assert_eq!(remove_dot_segments("/a/b/c/./../../g"), "/a/g");
    assert_eq!(remove_dot_segments("mid/content=5/../6"), "mid/6");
}

#[test]
fn bases_of_other_shapes() {
    // Section 5.2.3: a host without a path
    assert_eq!(joined("http://a", "g"), "http://a/g");
    assert_eq!(joined("http://a?q", "?y"), "http://a?y");
    // The fragment of the base is not used, section 5.1.
    assert_eq!(joined("http://a/b#s", ""), "http://a/b");
    assert_eq!(joined("http://a/b#s", "#t"), "http://a/b#t");
    assert_eq!(joined("file:///a/b.fo", "/c"), "file:///c");
    assert_eq!(joined("urn:a:b", "../c"), "urn:c");
    // A path with two slashes in front must not turn into a host.
    assert_eq!(joined("a1:/b", "/..//c"), "a1:/.//c");
    assert_eq!(joined("a1:/.//c", "d"), "a1:/.//d");
}

#[test]
fn text_that_is_not_a_uri_by_the_letter() {
    let cases = [
        (" file:///a b.png\n", "file:///a%20b.png"),
        ("file:///東.png", "file:///%E6%9D%B1.png"),
        ("file:///100%.png", "file:///100%25.png"),
        ("file:///a%2Fb%zz", "file:///a%2Fb%25zz"),
        ("file:///a[1].png", "file:///a%5B1%5D.png"),
        ("file:///a#b#c", "file:///a#b%23c"),
        ("HTTP://a/", "http://a/"),
        ("http://a/?b c", "http://a/?b%20c"),
        (
            r"C:\my files\100%20.png",
            "file:///C:/my%20files/100%2520.png",
        ),
        ("c:/x#y", "file:///c:/x%23y"),
        ("c:x", "c:x"),
        ("data:,a/../b", "data:,a/../b"),
    ];
    for (text, expected) in cases {
        assert_eq!(uri(text).as_str(), expected, "{text:?}");
        assert_eq!(joined("http://a/b", text), expected, "joined: {text:?}");
    }
    assert_eq!(joined("http://a/b/c", "1:2"), "http://a/b/1:2");
}

#[test]
fn hosts() {
    for valid in [
        "http://u:p@a.example:80/",
        "http://[::1]:80/",
        "http://[2001:db8::7]",
        "http://[v1.a:b]/",
        "http://a:/",
        "http:///x",
    ] {
        assert_eq!(uri(valid).as_str(), valid);
    }
    assert_eq!(uri("http://ä@b/").as_str(), "http://%C3%A4@b/");
    assert_eq!(uri("http://a@b@c/").as_str(), "http://a%40b@c/");
    for invalid in [
        "http://a:b/",
        "http://a:1:2/",
        "http://[::1/",
        "http://[::1]x/",
        "http://[a]/",
        "http://[v.x]/",
        "http://[v1.]/",
    ] {
        assert_eq!(
            Uri::parse(invalid),
            Err(UriError::InvalidAuthority),
            "{invalid}"
        );
    }
    assert_eq!(
        uri("http://a/").join("//b:c"),
        Err(UriError::InvalidAuthority)
    );
}

#[test]
fn a_relative_reference_needs_a_base() {
    for text in [
        "",
        "logo.png",
        "/logo.png",
        "//host/x",
        "1:x",
        "a/b:c",
        "#x",
    ] {
        assert_eq!(Uri::parse(text), Err(UriError::Relative), "{text:?}");
        assert_eq!(Uri::resolve(None, text), Err(UriError::Relative));
    }
    let base = uri("http://a/b");
    assert_eq!(Uri::resolve(Some(&base), "c"), Ok(uri("http://a/c")));
    assert_eq!(Uri::resolve(None, "http://a/c"), Ok(uri("http://a/c")));
}

#[test]
fn parts_of_a_uri() {
    let with_fragment = uri("FILE:///a.svg?q#icon");
    assert_eq!(with_fragment.scheme(), "file");
    assert_eq!(with_fragment.fragment(), Some("icon"));
    assert_eq!(with_fragment.without_fragment(), uri("file:///a.svg?q"));
    assert_eq!(uri("urn:x").fragment(), None);
    assert_eq!(uri("urn:x").without_fragment(), uri("urn:x"));
}

#[test]
fn base_from_nested_elements() {
    let document = uri("http://a/doc/x.fo");
    let base = |document: Option<&Uri>, references: &[&str]| {
        Uri::base_in_scope(document, references.iter().copied())
    };
    assert_eq!(base(None, &[]), Ok(None));
    assert_eq!(base(Some(&document), &[]), Ok(Some(document.clone())));
    // The example of XML Base: a document, and a list in it with another base
    let example = ["http://example.org/today/", "/hotpicks/"];
    assert_eq!(
        base(Some(&document), &example),
        Ok(Some(uri("http://example.org/hotpicks/")))
    );
    // The last segment is a file and does not count, a directory needs a slash.
    assert_eq!(
        base(Some(&document), &["img/", "en", "../de/"]),
        Ok(Some(uri("http://a/doc/de/")))
    );
    assert_eq!(base(None, &["img/", "en/"]), Ok(None));
    assert_eq!(
        base(None, &["img/", "http://b/", "en/"]),
        Ok(Some(uri("http://b/en/")))
    );
    assert_eq!(
        base(None, &["http://b:x/"]),
        Err(UriError::InvalidAuthority)
    );
}

#[test]
fn value_of_src() {
    let cases = [
        ("a.png", "a.png"),
        (" a b.png ", "a b.png"),
        ("url(a.png)", "a.png"),
        ("URL( a.png )", "a.png"),
        ("url('a.png')", "a.png"),
        ("url( \" a b.png \" )", "a b.png"),
        ("url(a(1).png)", "a(1).png"),
        ("url('it's.png')", "it's.png"),
        ("url('a.png\")", "'a.png\""),
        ("url(')", "'"),
        ("url()", ""),
        ("url(a.png", "url(a.png"),
        ("url", "url"),
        ("東東", "東東"),
        ("", ""),
    ];
    for (value, expected) in cases {
        assert_eq!(uri_specification(value), expected, "{value:?}");
    }
}

#[test]
fn uris_that_name_no_file() {
    for (text, error) in [
        ("http://a/b", UriError::NotAFile),
        ("file://server/share", UriError::RemoteFile),
        ("file://C:/x", UriError::RemoteFile),
        ("file:a.png", UriError::InvalidPath("it is relative")),
        ("file:///a%00b", UriError::InvalidPath("it contains NUL")),
        (
            "file:///a%2fb",
            UriError::InvalidPath("it contains an encoded slash"),
        ),
        (
            "file:///..%2F..%2Fetc",
            UriError::InvalidPath("it contains an encoded slash"),
        ),
    ] {
        assert_eq!(uri(text).to_file_path(), Err(error), "{text}");
    }
}

#[cfg(unix)]
#[test]
fn file_paths() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    for (path, text) in [
        ("/a b/100%25.png", "file:///a%20b/100%2525.png"),
        ("/a?b#c", "file:///a%3Fb%23c"),
        ("/dir/", "file:///dir/"),
        ("//a", "file:////a"),
        ("/東", "file:///%E6%9D%B1"),
    ] {
        let uri = Uri::from_file_path(Path::new(path)).expect("test: absolute path");
        assert_eq!(uri.as_str(), text);
        assert_eq!(uri.to_file_path(), Ok(PathBuf::from(path)));
    }
    let not_unicode = Path::new(OsStr::from_bytes(b"/\xFF"));
    let uri_of_it = Uri::from_file_path(not_unicode).expect("test: absolute path");
    assert_eq!(uri_of_it.as_str(), "file:///%FF");
    assert_eq!(uri_of_it.to_file_path().as_deref(), Ok(not_unicode));

    assert_eq!(
        Uri::from_file_path(Path::new("a.fo")),
        Err(UriError::InvalidPath("it is relative"))
    );
    for text in ["file:/a", "file://localhost/a", "file:///a?q#f"] {
        assert_eq!(uri(text).to_file_path(), Ok(PathBuf::from("/a")), "{text}");
    }
    assert_eq!(
        uri("file:///a/%2e%2e/b").to_file_path(),
        Ok(PathBuf::from("/a/../b"))
    );
}

#[cfg(windows)]
#[test]
fn file_paths() {
    let of_drive = Uri::from_file_path(Path::new(r"C:\a b\c.png")).expect("test: absolute path");
    assert_eq!(of_drive, uri("file:///C:/a%20b/c.png"));
    assert_eq!(of_drive.to_file_path(), Ok(PathBuf::from(r"C:\a b\c.png")));
    assert!(Uri::from_file_path(Path::new(r"\\server\share")).is_err());
    for text in [
        "file:////server/share",
        "file:///C:/a:b",
        "file:///C:/a%5Cb",
    ] {
        assert!(uri(text).to_file_path().is_err(), "{text}");
    }
}
