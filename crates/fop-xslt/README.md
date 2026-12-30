# fop-xslt

[![Crates.io](https://img.shields.io/crates/v/fop-xslt.svg)](https://crates.io/crates/fop-xslt)
[![Documentation](https://docs.rs/fop-xslt/badge.svg)](https://docs.rs/fop-xslt)
[![License](https://img.shields.io/crates/l/fop-xslt.svg)](LICENSE)

Makes XSL-FO of an XML document with an XSLT stylesheet, inside of the program.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development; check the output before you use it.** The
programming interface can still change. The transformation is that of the library `oxixml-xslt`:
XSLT 1.0 with the essentials of 2.0 and 3.0. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md#command-line-xslt-and-bindings).

To convert a document with a stylesheet to PDF or another format, the library
[`fop`](https://docs.rs/fop) is easier; it uses this crate. This one is for programs that need the
result of the stylesheet itself.

## A transformation

The result is the tree for the layout, without XML in between, or the XSL-FO document as text:

```rust
use fop_context::Context;
use fop_xslt::{Source, Transformation};

let stylesheet = br#"<xsl:stylesheet version="1.0"
    xmlns:xsl="http://www.w3.org/1999/XSL/Transform"
    xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <xsl:param name="size"/>
  <xsl:template match="/greeting">
    <fo:block font-size="{$size}"><xsl:value-of select="."/></fo:block>
  </xsl:template>
</xsl:stylesheet>"#;
let document = b"<greeting>Hello</greeting>";

let result = Transformation::new(Source::new("style.xsl", stylesheet))
    .with_parameter("size", "12pt")
    .run(&Context::default(), Source::new("data.xml", document))?;
assert!(result.to_xml().contains(r#"font-size="12pt">Hello</fo:block>"#));
# Ok::<(), fop_xslt::XsltError>(())
```

`FoResult::fo_tree` gives the tree for `fop-layout` and `fop-render`, if the result is a whole
document with `fo:root`. A place in that tree is one in the stylesheet, and `FoResult::file_at`
says in which file.

## Other files

`xsl:import`, `xsl:include`, `document()` and external entities read nothing unless the program
gives a `ResourceResolver`, whose access policy then holds. Here, it has one file in memory:

```rust
use fop_context::Context;
use fop_resources::{MemoryResolver, Uri};
use fop_xslt::{Source, Transformation};
use std::sync::Arc;

let common = br#"<xsl:stylesheet version="1.0"
    xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:template match="/"><title/></xsl:template>
</xsl:stylesheet>"#;
let stylesheet = br#"<xsl:stylesheet version="1.0"
    xmlns:xsl="http://www.w3.org/1999/XSL/Transform">
  <xsl:import href="common.xsl"/>
</xsl:stylesheet>"#;
let place = Uri::parse("http://example.org/style.xsl")?;
let transform = || {
    let source = Source::new("style.xsl", stylesheet).with_uri(&place);
    Transformation::new(source)
};
let document = Source::new("data.xml", b"<data/>");

let mut files = MemoryResolver::new();
files.insert(&Uri::parse("http://example.org/common.xsl")?, common.to_vec());
let result = transform()
    .with_resolver(Arc::new(files))
    .run(&Context::default(), document)?;
assert!(result.to_xml().ends_with("<title/>"));

// Without a resolver, the stylesheet cannot be used.
assert!(transform().run(&Context::default(), document).is_err());
# Ok::<(), Box<dyn std::error::Error>>(())
```

The **external entities of the XML document** are a kind of their own,
`ResourceKind::InputEntity`, because the document chooses them and not the caller. The policy
`AccessPolicy::any_local_file` does not allow them; `AccessPolicy::below` does in its
directories, and so does a catalog that leads to the file. One that is not read is the
error `XsltError::EntityRefused` with its name and place. The same kind is asked for when a
stylesheet gives a text with such entities to `parse-xml()`, or to `transform()` as
`stylesheet-text`; there it is an error of the stylesheet, `FODC0006`. A document type definition that is not
read is left out with the event `xslt.dtd-not-read`, and `xi:include` has no effect
(`xslt.xinclude-not-read`).

No process is started and nothing is written: `xsl:result-document` gives the event
`xslt.secondary-result`. `Catalogs` has XML catalogs, which lead to other places.

## Limits, messages and errors

- The limits, the deadline and the cancellation of the `Context` hold for the transformation.
  `Limits::max_stylesheet_memory` is for its strings, sequences, compiled form and the texts that
  it parses: 400 MB by default and 100 MB in `Limits::strict`. The process can need about four times
  as much for a moment. See [Documents of strangers](../../docs/README.md#documents-of-strangers).
- What the stylesheet says with `xsl:message` is the event `xslt.message`; the module `events` has
  the names of all events.
- `XsltError` has the file, line, column and code of an error, such as `XTSE0010`.
- On `wasm32-unknown-unknown` there is no clock, so that `set_time_source` has to give one.

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
