//! Short names of files for messages, and the two forms of their URIs

use std::borrow::Cow;

const WITHOUT_HOST: &str = "file:///";
const WITH_HOST: &str = "file://localhost/";

/// The same `file:` URI with the name of the host, for the static base URI of stylesheets
///
/// `parse-xml()` reads the external entities in its argument itself, from the directory of
/// that URI: it asks neither the resolver nor the access policy, and the argument can be from
/// the XML document. It does not do so if the URI has a host, whichever it is, and `localhost`
/// means the same file.
pub(crate) fn with_host(uri: &str) -> String {
    match path_without_host(uri) {
        Some(path) => format!("{WITH_HOST}{path}"),
        None => uri.to_string(),
    }
}

/// What follows the root in a `file:` URI without a host, which can be `file:/path` too
fn path_without_host(uri: &str) -> Option<&str> {
    let (scheme, rest) = uri.split_at_checked("file:".len())?;
    if !scheme.eq_ignore_ascii_case("file:") {
        return None;
    }
    let path = rest.strip_prefix("//").unwrap_or(rest);
    path.strip_prefix('/')
}

/// The text of a stylesheet in which each `xml:base` with a `file:` URI has the host, because
/// it is the static base URI of what is in the element
pub(crate) fn with_hosts(stylesheet: &str) -> Cow<'_, str> {
    const NAME: &str = "xml:base";
    let mut result = String::new();
    let mut rest = stylesheet;
    while let Some(start) = rest.find(NAME) {
        let (before, value) = rest.split_at(start + NAME.len());
        result.push_str(before);
        rest = value;
        let quoted = value.trim_start().strip_prefix('=').map(str::trim_start);
        let Some(quoted) = quoted.filter(|text| text.starts_with(['"', '\''])) else {
            continue;
        };
        let uri = quoted[1..].trim_start();
        if let Some(path) = path_without_host(uri) {
            result.push_str(&value[..value.len() - uri.len()]);
            result.push_str(WITH_HOST);
            rest = path;
        }
    }
    if result.is_empty() {
        return stylesheet.into();
    }
    result.push_str(rest);
    result.into()
}

/// The URI for everything else than [`with_host`]
pub(crate) fn without_host(uri: &str) -> Cow<'_, str> {
    match uri.strip_prefix(WITH_HOST) {
        Some(path) => format!("{WITHOUT_HOST}{path}").into(),
        None => uri.into(),
    }
}

/// Names files as they are seen from the directory of the main stylesheet. Messages
/// are to contain no absolute paths.
#[derive(Debug, Clone)]
pub(crate) struct Names {
    /// Name and URI of the documents that the caller has named
    given: Vec<(String, String)>,
    /// The name of the main stylesheet if it has no URI
    without_uri: Option<String>,
}

impl Names {
    pub(crate) fn new<'a>(
        stylesheet: (&'a str, Option<&'a str>),
        document: (&'a str, Option<&'a str>),
    ) -> Self {
        let (name, uri) = stylesheet;
        Self {
            without_uri: uri.is_none().then(|| name.to_string()),
            given: [stylesheet, document]
                .into_iter()
                .filter_map(|(name, uri)| Some((name.to_string(), uri?.to_string())))
                .collect(),
        }
    }

    /// The name of the main stylesheet if its instructions have no URI
    pub(crate) fn without_uri(&self) -> Option<String> {
        self.without_uri.clone()
    }

    /// The name for messages: that which the caller uses, the path below the directory
    /// of such a file, or the last part of the URI.
    pub(crate) fn of(&self, uri: &str) -> String {
        let uri = &*without_host(uri);
        if let Some((name, _)) = self.given.iter().find(|(_, given)| given == uri) {
            return name.clone();
        }
        let below = self.directories().find_map(|directory| {
            let rest = uri.strip_prefix(directory)?;
            (!rest.is_empty()).then_some(rest)
        });
        let last = || uri.trim_end_matches('/').rsplit('/').next();
        below.or_else(last).unwrap_or(uri).to_string()
    }

    fn directories(&self) -> impl Iterator<Item = &str> {
        self.given
            .iter()
            .filter_map(|(_, uri)| Some(&uri[..=uri.rfind('/')?]))
    }

    /// A message of the XSLT processor, which contains URIs, with short names
    pub(crate) fn shorten(&self, message: &str) -> String {
        let mut message = message.replace(WITH_HOST, WITHOUT_HOST);
        for (name, uri) in &self.given {
            message = message.replace(uri, name);
        }
        for directory in self.directories() {
            message = message.replace(directory, "");
        }
        while let Some(start) = message.find("file:///") {
            let uri = &message[start..];
            let end = uri.find(|c: char| c.is_whitespace() || "`'\"<>".contains(c));
            let uri = &uri[..end.unwrap_or(uri.len())];
            let directory = uri.rfind('/').map_or(uri.len(), |slash| slash + 1);
            message.replace_range(start..start + directory, "");
        }
        message
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_of_base_uris() {
        for (uri, hosted) in [
            ("file:///a/b", "file://localhost/a/b"),
            ("file:/a/b", "file://localhost/a/b"),
            ("FILE:///a", "file://localhost/a"),
            ("file://localhost/a", "file://localhost/a"),
            ("file://other/a", "file://other/a"),
            ("http:///a", "http:///a"),
            ("a", "a"),
            ("日本語", "日本語"),
        ] {
            assert_eq!(with_host(uri), hosted, "{uri}");
        }
        assert_eq!(
            with_hosts(
                "<a xml:base='file:///x/'><b xml:base = \" file:/y\"/>xml:base \
                 <c xml:base='z/'/></a>"
            ),
            "<a xml:base='file://localhost/x/'><b xml:base = \" file://localhost/y\"/>xml:base \
             <c xml:base='z/'/></a>"
        );
        assert!(matches!(
            with_hosts("<a base='file:///x'/>"),
            Cow::Borrowed(_)
        ));
    }

    #[test]
    fn names_are_short() {
        let names = Names::new(
            ("styles/main.xsl", Some("file:///home/x/styles/main.xsl")),
            ("standard input", None),
        );
        assert_eq!(names.without_uri(), None);
        let names_of_text = Names::new(("standard input", None), ("a.xml", None));
        assert_eq!(
            names_of_text.without_uri().as_deref(),
            Some("standard input")
        );
        assert_eq!(
            names.of("file:///home/x/styles/main.xsl"),
            "styles/main.xsl"
        );
        assert_eq!(names.of("file:///home/x/styles/a/b.xsl"), "a/b.xsl");
        assert_eq!(names.of("file:///usr/share/c.xsl"), "c.xsl");
        assert_eq!(names.of("urn:x"), "urn:x");
        assert_eq!(
            names.shorten("`file:///home/x/styles/a.xsl` in file:///home/x/styles/main.xsl:1:2"),
            "`a.xsl` in styles/main.xsl:1:2"
        );
        assert_eq!(
            names.shorten("`file:///etc/a/b.xml`, file:///c.xml and file:///"),
            "`b.xml`, c.xml and "
        );
    }
}
