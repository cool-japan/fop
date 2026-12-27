# fop-core

[![Crates.io](https://img.shields.io/crates/v/fop-core.svg)](https://crates.io/crates/fop-core)
[![Documentation](https://docs.rs/fop-core/badge.svg)](https://docs.rs/fop-core)
[![License](https://img.shields.io/crates/l/fop-core.svg)](LICENSE)

Parses XSL-FO into a tree of formatting objects with computed styles.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development and not ready for real documents.** The
programming interface will change. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md).

## What it does

- Reads XML with namespaces, entities of the DTD, and the encoding that the
  document declares, within limits for depth and size.
- Builds the formatting object tree (`FoTree`), which owns its nodes and is `Send` and `Sync`. Unknown or invalid elements,
  attributes and values give a warning with line and column in
  `FoTree::diagnostics`; an invalid value is ignored. Objects that the content
  models do not allow where they are, and properties that do not apply to an
  object, give a warning as well.
- Computes the style of every node: inheritance, initial values, expressions and
  functions, relative units, shorthands and compound properties of all 272
  properties of XSL-FO 1.1. Nodes with equal styles share one. The rules come from
  [`oxixml-fo`](https://github.com/cool-japan/oxixml).
- Keeps XMP metadata from `fo:declarations`.

Known to the parser does not mean supported in the output. The main gaps of this
crate:

- `size="landscape"` does not set the size of the page.
- The fonts of the system (`font="caption"`, `system-font()`) are not known.
- `active-state`, `switch-to`, `case-name` and the properties of
  `fo:retrieve-table-marker` are not stored.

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

A value that only layout can finish, such as a percentage, says what it refers to:

```rust
use fop_core::style::{LengthPercent, PercentBase};
use fop_core::{FoNodeData, FoTreeBuilder, FopError, Length};

let tree = FoTreeBuilder::new().parse_str(
    r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-size="10pt">
         <fo:layout-master-set>
           <fo:simple-page-master master-name="A4"><fo:region-body/></fo:simple-page-master>
         </fo:layout-master-set>
         <fo:page-sequence master-reference="A4">
           <fo:flow flow-name="xsl-region-body">
             <fo:block font-size="1.2em" text-indent="5% + 2pt"/>
           </fo:flow>
         </fo:page-sequence>
       </fo:root>"#,
)?;
let block = tree.iter().find(|(_, node)| node.data == FoNodeData::Block);
let (_, block) = block.ok_or_else(|| FopError::Generic("no block".into()))?;
assert_eq!(block.style.font.size, Length::from_pt(12.0));
let base = PercentBase::ContainingBlockWidth;
let indent = LengthPercent::new(Length::from_pt(2.0), 5.0, base);
assert_eq!(block.style.text.indent, indent);
# Ok::<(), FopError>(())
```

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
