# fop-core

[![Crates.io](https://img.shields.io/crates/v/fop-core.svg)](https://crates.io/crates/fop-core)
[![Documentation](https://docs.rs/fop-core/badge.svg)](https://docs.rs/fop-core)
[![License](https://img.shields.io/crates/l/fop-core.svg)](../../LICENSE)

XSL-FO document parser and property system for the COOLJAPAN FOP ecosystem. This crate reads XSL-FO XML and produces a typed, arena-allocated FO tree with property inheritance.

**Version:** 0.1.4, in development | **Last Release:** 0.1.3, 2026-12-30

New in 0.1.3: child elements inherit the text properties of their parent, `fo:root` included; entity and character references in text are kept, and entities that the document declares in its DTD are replaced; `em` font sizes resolve against the parent; `opacity` is parsed; XML parsing uses the pure Rust crate `oxixml-quickxml-compat`.

## Features

- **295 properties** as a compile-time enum (`PropertyId`): 269 of XSL-FO 1.1, 25 extensions, and `opacity`
- **Property inheritance** with parent chain lookup and caching
- **Arena-allocated FO tree** with index-based handles (no `Rc<RefCell<>>`)
- **SAX-like streaming parser** built on the `quick-xml` API; documents must be UTF-8
- **59 FO element types** covering pages, blocks, tables, lists, graphics; an unknown FO element is an error
- **Shorthand expansion** for margin, padding, border, background, and font shorthands
- **Nesting validation** with `NestingValidator`; `FoTreeBuilder` does not call it
- **XMP metadata extraction** from `x:xmpmeta` in `fo:declarations` for embedding in PDF output

## Installation

Add `fop-core` to your `Cargo.toml`:

```toml
[dependencies]
fop-core = "0.1.4"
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
    let arena = builder.parse(Cursor::new(xml))?;

    for (id, node) in arena.iter() {
        println!("{}: {}", id, node.data.element_name());
    }

    Ok(())
}
```

### Property Inheritance

A `PropertyList` with a parent looks up inheritable properties (like `font-size`, `color`) in the parent chain:

```rust
use fop_core::{PropertyId, PropertyValue, PropertyList};
use fop_types::Length;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut parent = PropertyList::new();
    parent.set(PropertyId::FontSize, PropertyValue::Length(Length::from_pt(14.0)));

    let child = PropertyList::with_parent(&parent);
    // child inherits font-size=14pt from parent
    if let Ok(size) = child.get(PropertyId::FontSize) {
        println!("Inherited font-size: {:?}", size);
    }

    Ok(())
}
```

`FoTreeBuilder` applies inheritance while it parses: `color`, `font-family`, `font-size`, `font-stretch`, `font-style`, `font-variant`, `font-weight`, `letter-spacing`, `line-height`, `text-align`, `text-transform`, and `word-spacing` are copied from the parent element. Other inheritable properties, such as `widows`, must be set on the element itself; `fop-layout` resolves indents.

## Architecture

### Modules

#### `properties/` — Property System

| File | Lines | Description |
|------|------:|-------------|
| `property_id.rs` | 1,880 | `PropertyId` enum with 295 properties |
| `property_value.rs` | 826 | `PropertyValue` enum (Length, Color, Enum, String…) |
| `property_list.rs` | 1,313 | `PropertyList` with inheritance and caching |
| `shorthand/` | 2,278 | Shorthand expansion (margin → 4 sides) |
| `initial_values.rs` | 1,753 | Initial values of all properties |
| `validation.rs` | 1,625 | `PropertyValidator` for values and ranges |

#### `tree/` — FO Tree

| File | Lines | Description |
|------|------:|-------------|
| `arena.rs` | 507 | `FoArena` index-based allocator |
| `node.rs` | 1,455 | `FoNode`, `FoNodeData` (59 element variants) |
| `builder/` | 3,229 | `FoTreeBuilder` SAX-like parser |
| `id_registry.rs` | 258 | `IdRegistry` for cross-references |
| `validation.rs` | 608 | `NestingValidator` spec compliance |

#### `xml/` — XML Parsing

| File | Lines | Description |
|------|------:|-------------|
| `parser.rs` | 1,761 | `XmlParser` wrapper around the `quick-xml` API |
| `entities.rs` | 201 | Entities that the document declares in its DTD |
| `namespace.rs` | 160 | XSL-FO, FOX, SVG namespace handling |

**Total: 18,561 lines across 28 files**

### Parsed FO Elements (59 types)

These are variants of `FoNodeData`. The [root README](../../README.md#supported-xsl-fo-elements) lists the elements that `fop-layout` and `fop-render` put into the output.

**Page Layout:** Root, LayoutMasterSet, SimplePageMaster, PageSequenceMaster, RepeatablePageMasterAlternatives, ConditionalPageMasterReference, RegionBody, RegionBefore, RegionAfter, RegionStart, RegionEnd

**Page Sequence:** PageSequence, Flow, StaticContent

**Block Level:** Block, BlockContainer

**Inline Level:** Inline, InlineContainer, Character, BidiOverride, InitialPropertySet, PageNumber, PageNumberCitation, PageNumberCitationLast

**Table:** Table, TableAndCaption, TableCaption, TableColumn, TableHeader, TableFooter, TableBody, TableRow, TableCell

**List:** ListBlock, ListItem, ListItemLabel, ListItemBody

**Footnotes, Floats, Markers:** Footnote, FootnoteBody, Float, Marker, RetrieveMarker

**Links, Bookmarks, Metadata:** BasicLink, BookmarkTree, Bookmark, BookmarkTitle, Declarations, ColorProfile

**Dynamic Effects, Change Bars:** MultiSwitch, MultiCase, MultiToggle, MultiProperties, MultiPropertySet, ChangeBarBegin, ChangeBarEnd

**Other:** ExternalGraphic, InstreamForeignObject, Leader, Wrapper

## Tests

706 tests covering:

- Property ID name/number mapping
- Property value parsing (lengths, colors, enums)
- Property inheritance chains
- Shorthand expansion (margin, padding, border)
- XSL-FO document parsing (simple and complex)
- Element nesting validation
- XML namespace handling
- Arena allocator operations

## Dependencies

| Crate | Version | Description |
|-------|---------|-------------|
| `fop-types` | (workspace) | Shared type definitions |
| `oxixml-quickxml-compat` | 0.1.4 | XML parsing (used under the name `quick-xml`) |
| `thiserror` | 2.0 | Error handling |
| `log` | 0.4 | Logging |

## Related Crates

| Crate | Description |
|-------|-------------|
| [`fop-types`](../fop-types/) | Shared types (Length, Color, enums) used across the FOP ecosystem |
| [`fop-layout`](../fop-layout/) | Layout engine — converts FO trees into page areas |
| [`fop-render`](../fop-render/) | Output as PDF, SVG, PostScript, PNG/JPEG, and text |
| [`fop-pdf-renderer`](../fop-pdf-renderer/) | PDF reader: page images and text extraction |
| [`fop-cli`](../fop-cli/) | Command-line interface for FOP |
| [`fop-wasm`](../fop-wasm/) | WebAssembly bindings |
| [`fop-python`](../fop-python/) | Python bindings via PyO3 |

## License

Apache-2.0

## Author

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)

Repository: <https://github.com/cool-japan/fop>
