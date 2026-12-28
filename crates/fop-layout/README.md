# fop-layout

[![Crates.io](https://img.shields.io/crates/v/fop-layout.svg)](https://crates.io/crates/fop-layout)
[![Documentation](https://docs.rs/fop-layout/badge.svg)](https://docs.rs/fop-layout)
[![License](https://img.shields.io/crates/l/fop-layout.svg)](LICENSE)

Turns the formatting object tree of `fop-core` into areas with positions, which
`fop-render` paints.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development and not ready for real documents.** The
programming interface will change. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md).

Stages 4 and 5 of the [plan](../../TODO.md) replace this engine. Do not build on
its types.

## Contents

- `LayoutEngine` lays out a whole document and returns an `AreaTree`. It places
  blocks and lists, breaks lines (Knuth-Plass) and pages (with keeps, breaks,
  widows and orphans), and repeats static content.
- `layout::StreamingLayoutEngine` is a prototype that returns page after page.
  It ignores page masters and static content, and does not bound memory use.
- The engines read the computed styles of `fop-core` and do not interpret property
  values. `layout/properties/traits.rs` translates a style into the traits of
  areas; percentages are resolved against the box that the property names.
- `KnuthPlassBreaker`, `TableLayout`, `ListLayout` and `PageBreaker` are the
  parts of the engine.

The most serious gaps are inline elements that break the line, tables that do not
break across pages, and vertical margins, padding and images without effect. Text is
measured with the fonts of `LayoutEngine::with_services`; `LayoutEngine::new` knows
the standard fonts only.

```rust
use fop_core::FoTreeBuilder;
use fop_layout::{AreaType, LayoutEngine};

let tree = FoTreeBuilder::new().parse_str(
    r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
         <fo:layout-master-set>
           <fo:simple-page-master master-name="A4"><fo:region-body/></fo:simple-page-master>
         </fo:layout-master-set>
         <fo:page-sequence master-reference="A4">
           <fo:flow flow-name="xsl-region-body"><fo:block>Hello</fo:block></fo:flow>
         </fo:page-sequence>
       </fo:root>"#,
)?;
let areas = LayoutEngine::new().layout(&tree)?;
let pages = areas.iter().filter(|(_, n)| n.area.area_type == AreaType::Page).count();
assert_eq!(pages, 1);
# Ok::<(), fop_layout::FopError>(())
```

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
