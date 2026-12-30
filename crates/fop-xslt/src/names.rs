//! Short names of files for messages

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
        // A stylesheet can write the same address in this way too.
        let mut message = message.replace("file://localhost/", "file:///");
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
            names.shorten("file://localhost/etc/a.xml, file://localhost/home/x/styles/a.xsl"),
            "a.xml, a.xsl"
        );
        assert_eq!(
            names.shorten("`file:///etc/a/b.xml`, file:///c.xml and file:///"),
            "`b.xml`, c.xml and "
        );
    }
}
