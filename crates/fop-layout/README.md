# fop-layout

[![Crates.io](https://img.shields.io/crates/v/fop-layout.svg)](https://crates.io/crates/fop-layout)
[![Documentation](https://docs.rs/fop-layout/badge.svg)](https://docs.rs/fop-layout)
[![License](https://img.shields.io/crates/l/fop-layout.svg)](LICENSE)

Turns the formatting object tree of `fop-core` into pages with positioned areas, which
`fop-render` paints.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Check the output of version 0.2.2 before you use it.** The programming
interface can still change. What does not work yet is in [LIMITATIONS.md](../../docs/LIMITATIONS.md).

## Contents

- `DocumentLayout` lays out a document and hands each page to a `PageSink` as soon as it is
  finished. Most programs do not call it, but the `convert` or `stream` functions of the
  renderers in `fop-render`.
- `area` has the model of a page: a list of areas with positions in millipoints, with
  the glyphs of the text, the styles of boxes, pictures and links. A line that cites the
  number of a later page is handed over when this is known.
- `Services` are what a job has: limits and events, fonts and pictures.
- `events` names the messages about what does not fit or cannot be done as asked.
- `flow` has the functions that turn a style into a request for a font, for renderers.

The engine of 0.1.x (`LayoutEngine`, `StreamingLayoutEngine`, `AreaTree`) does not exist any
more; the [changelog](../../CHANGELOG.md) says what takes its place.

```rust
use fop_context::Context;
use fop_core::FoTreeBuilder;
use fop_fonts::{FontPolicy, FontSession, FontSet, StandardFonts};
use fop_layout::area::{PageArea, PageNode, PageSink};
use fop_layout::hyphenation::Hyphenator;
use fop_layout::{DocumentLayout, Services};
use fop_resources::{DenyAll, ImageStore, ImageStoreOptions};
use std::sync::Arc;

struct Count(usize);

impl PageSink for Count {
    fn page(&mut self, _: PageArea) -> fop_layout::Result<()> {
        self.0 += 1;
        Ok(())
    }

    fn late(&mut self, _: u32, _: u32, _: Vec<PageNode>) -> fop_layout::Result<()> {
        Ok(())
    }
}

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
let policy = FontPolicy {
    need_embedding: false,
    standard_fonts: StandardFonts::ByName,
};
let services = Services {
    ctx: &Context::default(),
    fonts: &FontSession::new(FontSet::standard_only(), policy),
    images: &ImageStore::new(Arc::new(DenyAll), ImageStoreOptions::default()),
    base: None,
    hyphenation: Hyphenator::built_in(),
};
let mut pages = Count(0);
DocumentLayout::new(&tree, services).run(&mut pages)?;
assert_eq!(pages.0, 1);
# Ok::<(), fop_layout::FopError>(())
```

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
