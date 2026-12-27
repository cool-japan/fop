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

/// A sequence of numbers that is the same in every run (xorshift)
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % limit as u64).expect("test: below usize")
    }

    fn pick<'a>(&mut self, choices: &[&'a str]) -> &'a str {
        choices[self.below(choices.len())]
    }

    fn segments(&mut self) -> Vec<&'static str> {
        let count = self.below(7);
        let choices = ["", ".", "..", "a", "b;c", "..d", "e.", "%2e", "..."];
        (0..count).map(|_| self.pick(&choices)).collect()
    }
}

/// Resolves references without the text operations of RFC 3986: a path is a list
/// of names, of which `..` takes the last one away.
#[test]
fn random_references_against_lists_of_segments() {
    fn walk(segments: &[&str]) -> String {
        let mut stack = Vec::new();
        for (at, segment) in segments.iter().enumerate() {
            let is_last = at + 1 == segments.len();
            match *segment {
                "." => {}
                ".." => drop(stack.pop()),
                name => {
                    stack.push(name);
                    continue;
                }
            }
            if is_last {
                stack.push("");
            }
        }
        format!("/{}", stack.join("/"))
    }
    /// The text of a path without a host, which must not look like one
    fn compose(authority: &str, path: &str, rest: &str) -> String {
        let dot = if authority.is_empty() && path.starts_with("//") {
            "/."
        } else {
            ""
        };
        format!("s1:{authority}{dot}{path}{rest}")
    }

    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    for _ in 0..50_000 {
        let authority = random.pick(&["", "//", "//h", "//u@h:1"]);
        let mut base = random.segments();
        // Two slashes would begin a host.
        if base.first() == Some(&"") {
            base[0] = "z";
        }
        let query = random.pick(&["", "?", "?q/../r"]);
        let base_text = format!("s1:{authority}/{}{query}", base.join("/"));
        let base_path = walk(&base);

        let mut segments = random.segments();
        if segments.first() == Some(&"") {
            segments[0] = "y";
        }
        let rest = random.pick(&["", "?p", "#f/../g", "?p/./x#f"]);
        let written = segments.join("/");
        let (reference, expected) = match random.below(3) {
            0 => (
                format!("/{written}{rest}"),
                compose(authority, &walk(&segments), rest),
            ),
            1 => (
                format!("//n/{written}{rest}"),
                compose("//n", &walk(&segments), rest),
            ),
            _ if written.is_empty() => {
                let query = if rest.starts_with('?') { "" } else { query };
                (
                    rest.to_string(),
                    compose(authority, &base_path, &format!("{query}{rest}")),
                )
            }
            _ => {
                let mut all: Vec<&str> = base_path[1..].split('/').collect();
                all.pop();
                all.extend(&segments);
                (
                    format!("{written}{rest}"),
                    compose(authority, &walk(&all), rest),
                )
            }
        };
        let target = joined(&base_text, &reference);
        assert_eq!(target, expected, "{base_text} and {reference}");
        assert_eq!(uri(&target).as_str(), target, "read again");
    }
}

/// Whatever the text is: the result is ASCII, reading it again changes nothing,
/// and reading it with a base gives the same as without.
#[test]
fn random_text() {
    let mut random = Random(42);
    let choices = [
        "file:", "s1:", "s:", "data:", "C:", "/", "//", "/", "\\", ".", "..", "%", "%2", "2e",
        "%00", "#", "?", "@", "[", "]", ":", "::1", "a", " ", "\n", "東", "é", "|", "\"", "\u{0}",
    ];
    let base = uri("http://a/b/c?d");
    let mut valid = 0;
    for _ in 0..50_000 {
        let count = random.below(9);
        let text: String = (0..count).map(|_| random.pick(&choices)).collect();
        if let Ok(joined) = base.join(&text) {
            let again = Uri::parse(joined.as_str());
            assert_eq!(again.as_ref(), Ok(&joined), "{text:?}");
            assert!(joined.as_str().bytes().all(|b| b.is_ascii_graphic()));
        }
        match Uri::parse(&text) {
            Err(UriError::Relative) => {}
            result => {
                valid += usize::from(result.is_ok());
                assert_eq!(result, base.join(&text), "{text:?}");
            }
        }
        let specification = uri_specification(&text);
        assert!(text.contains(specification), "{text:?}");
    }
    assert!(valid > 1000, "{valid}");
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
        // Reading them alone or relative to a base gives the same.
        ("http://a/x/../b/.", "http://a/b/"),
        ("http://a/..", "http://a/"),
        ("a1:/..//b", "a1:/.//b"),
        ("a1:b/../c", "a1:b/../c"),
        (r"C:\a\..\b.png", "file:///C:/b.png"),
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
    // What is relative to a damaged base has none, and what is absolute needs none.
    assert_eq!(
        base(Some(&document), &["//b:x/", "en/"]),
        Err(UriError::InvalidAuthority)
    );
    assert_eq!(
        base(None, &["http://b:x/", "en/", "http://c/", "de/"]),
        Ok(Some(uri("http://c/de/")))
    );
}

#[test]
fn only_relative_references_need_a_base() {
    let document = uri("http://a/doc/x.fo");
    let base = |reference, bases: &[&'static str]| {
        Uri::base_for(reference, Some(&document), bases.iter().copied())
    };
    let damaged = ["//b:x/"];
    for absolute in ["http://c/d", " DATA:,x", "C:\\x.png", "file:x"] {
        assert_eq!(base(absolute, &["img/"]), Ok(None), "{absolute}");
        assert_eq!(base(absolute, &damaged), Ok(None), "{absolute}");
    }
    // Neither a colon in a later segment nor a host makes a reference absolute.
    for relative in ["y.png", "", "#part", "./a:b", "1:2", "//c/d"] {
        let expected = Ok(Some(uri("http://a/doc/img/")));
        assert_eq!(base(relative, &["img/"]), expected, "{relative}");
        assert_eq!(base(relative, &damaged), Err(UriError::InvalidAuthority));
    }
}

/// A short document could otherwise ask for a long base again and again.
#[test]
fn long_bases_are_refused_and_long_references_are_not() {
    let long = "a".repeat(16 * 1024);
    let base = uri(&format!("http://h/{}/", &long["http://h//".len()..]));
    assert_eq!(base.as_str().len(), 16 * 1024);
    assert_eq!(base.join("x"), Ok(uri(&format!("{base}x"))));
    let longer = uri(&format!("{base}x"));
    for reference in ["y", "", "#y", "/y", "//y"] {
        assert_eq!(longer.join(reference), Err(UriError::BaseTooLong));
    }
    assert_eq!(longer.join("http://a/y"), Ok(uri("http://a/y")));

    let document = uri("http://a/");
    let data = format!("data:,{long}{long}");
    assert_eq!(document.join(&data), Ok(uri(&data)));
    assert_eq!(
        Uri::base_in_scope(Some(&document), [&*data]),
        Err(UriError::BaseTooLong)
    );
    // The parts are short, and what they add up to is not.
    let part = format!("{}/", &long[..6000]);
    assert_eq!(
        Uri::base_in_scope(Some(&document), [&*part, &part, &part, &part]),
        Err(UriError::BaseTooLong)
    );
    assert_eq!(
        Uri::base_in_scope(Some(&document), [&*data, "x/", "http://b/"]),
        Ok(Some(uri("http://b/")))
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
    let with_dots = Uri::from_file_path(Path::new("/a/../b/./c"));
    assert_eq!(with_dots, Ok(uri("file:///b/c")));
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
