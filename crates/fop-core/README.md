# fop-core

[![Crates.io](https://img.shields.io/crates/v/fop-core.svg)](https://crates.io/crates/fop-core)
[![Documentation](https://docs.rs/fop-core/badge.svg)](https://docs.rs/fop-core)
[![License](https://img.shields.io/crates/l/fop-core.svg)](LICENSE)

XSL-FO document parser and style computation for the COOLJAPAN FOP ecosystem. This crate reads XSL-FO XML and produces a tree of formatting objects in which every node has its computed property values.

**Version:** 0.2.0 (in development)

## Features

- **All 272 properties of XSL-FO 1.1**: inheritance, expressions and functions, shorthands and compound properties are evaluated by [`oxixml-fo`](https://crates.io/crates/oxixml-fo); the result is a typed `ComputedStyle`
- **Extensions**: `opacity`, `x-border-radius`, gradients, colors with an alpha value, `calc()`
- **FO tree that owns its nodes**, with index-based handles; it is `Send`, `Sync` and `'static`
- **Shared styles**: nodes with equal styles share one, and styles share the groups of properties in which they do not differ
- **Streaming parser** built on `quick-xml`
- **Diagnostics with line and column** for invalid values, unknown and inapplicable properties, and objects that the content models of XSL-FO 1.1 do not allow where they are
- **XMP metadata extraction** from `<fo:declarations>` for embedding in PDF output

## Installation

Add `fop-core` to your `Cargo.toml`:

```toml
[dependencies]
fop-core = "0.2"
```

Or via the command line:

```sh
cargo add fop-core
```

## Usage

### Parsing an XSL-FO Document

```rust
use fop_core::FoTreeBuilder;
use std::io::Cursor;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let xml = r#"<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
    <fo:layout-master-set>
        <fo:simple-page-master master-name="A4"
            page-width="210mm" page-height="297mm">
            <fo:region-body margin="1in"/>
        </fo:simple-page-master>
    </fo:layout-master-set>
    <fo:page-sequence master-reference="A4">
        <fo:flow flow-name="xsl-region-body">
            <fo:block font-size="14pt">Hello, FOP!</fo:block>
        </fo:flow>
    </fo:page-sequence>
</fo:root>"#;

    let builder = FoTreeBuilder::new();
    let tree = builder.parse(Cursor::new(xml))?;

    for (id, node) in tree.iter() {
        println!("{}: {}", id, node.data.element_name());
    }

    Ok(())
}
```

### Computed Values

Every node has the values that apply to it, whether they are set on it, inherited, or initial. A value that only layout can finish, such as a percentage, says what it refers to.

```rust
use fop_core::style::{LengthPercent, PercentBase};
use fop_core::{FoNodeData, FoTreeBuilder};
use fop_types::Length;

fn main() -> fop_types::Result<()> {
    let tree = FoTreeBuilder::new().parse_str(
        r#"<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format" font-size="10pt">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="page"><fo:region-body/></fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="page">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="1.2em" text-indent="5% + 2pt"/>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"#,
    )?;
    for (_, node) in tree.iter() {
        if node.data == FoNodeData::Block {
            assert_eq!(node.style.font.size, Length::from_pt(12.0));
            let base = PercentBase::ContainingBlockWidth;
            let indent = LengthPercent::new(Length::from_pt(2.0), 5.0, base);
            assert_eq!(node.style.text.indent, indent);
        }
    }
    Ok(())
}
```

## Architecture

| Module | Description |
|--------|-------------|
| `tree` | `FoTree`, `FoNode`, `FoNodeData`; `FoTreeBuilder`; content models |
| `style` | `ComputedStyle` and its groups, the types of the values, and their computation |
| `xml` | `XmlParser`, namespaces, limits for untrusted documents |
| `legacy` | Hidden; the property lists that `fop-layout` still reads. It goes away when layout reads `ComputedStyle` |

## Dependencies

| Crate | Version | Description |
|-------|---------|-------------|
| `fop-types` | (workspace) | Shared type definitions |
| `quick-xml` | (`oxixml-quickxml-compat`) | XML parsing |
| `oxixml-fo` | 0.1 | Properties and content models of XSL-FO 1.1 |
| `thiserror` | 2.0 | Error handling |
| `log` | 0.4 | Logging |

## Related Crates

| Crate | Description |
|-------|-------------|
| [`fop-types`](../fop-types/) | Shared types (Length, Color, enums) used across the FOP ecosystem |
| [`fop-layout`](../fop-layout/) | Layout engine — converts FO trees into page areas |
| [`fop-render`](../fop-render/) | Rendering abstraction layer |
| [`fop-pdf-renderer`](../fop-pdf-renderer/) | PDF output backend |
| [`fop-cli`](../fop-cli/) | Command-line interface for FOP |
| [`fop-wasm`](../fop-wasm/) | WebAssembly bindings |
| [`fop-python`](../fop-python/) | Python bindings via PyO3 |

## License

Apache-2.0

## Author

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)

Repository: <https://github.com/cool-japan/fop>
