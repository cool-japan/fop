# fop-core

[![Crates.io](https://img.shields.io/crates/v/fop-core.svg)](https://crates.io/crates/fop-core)
[![Documentation](https://docs.rs/fop-core/badge.svg)](https://docs.rs/fop-core)
[![License](https://img.shields.io/crates/l/fop-core.svg)](LICENSE)

Parses XSL-FO into a tree of formatting objects with typed properties.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development and not ready for real documents.** The
programming interface will change. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md).

## What it does

- Reads XML with namespaces, entities of the DTD, and the encoding that the
  document declares, within limits for depth and size.
- Builds the formatting object tree (`FoArena`). Unknown or invalid elements,
  attributes and values give a warning with line and column in
  `FoArena::diagnostics`; an invalid value is replaced by the initial value.
- Converts property values to lengths, colours and keywords, and expands
  shorthands such as `margin`, `border` and `font`.
- Keeps XMP metadata from `fo:declarations`.

Known to the parser does not mean supported in the output. The main gaps of this
crate:

- **No inheritance.** `PropertyList::with_parent` exists, but the parser does not
  connect elements to their parents.
- Expressions are not evaluated, apart from `label-end()` and `body-start()`.
- Compound properties such as `space-before.optimum` are ignored.
- `NestingValidator` is not used by the parser.

```rust
use fop_core::FoTreeBuilder;

let tree = FoTreeBuilder::new().parse_str(
    r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
         <fo:layout-master-set>
           <fo:simple-page-master master-name="A4"><fo:region-body/></fo:simple-page-master>
         </fo:layout-master-set>
         <fo:page-sequence master-reference="A4">
           <fo:flow flow-name="xsl-region-body"><fo:block colour="red">Hello</fo:block></fo:flow>
         </fo:page-sequence>
       </fo:root>"#,
)?;
for warning in tree.diagnostics.iter() {
    eprintln!("{warning}"); // colour is not a property of XSL-FO
}
assert_eq!(tree.diagnostics.len(), 1);
# Ok::<(), fop_core::FopError>(())
```

Property numbers are derived from Apache FOP; see NOTICE.

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
