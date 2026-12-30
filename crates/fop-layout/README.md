# fop-layout

[![Crates.io](https://img.shields.io/crates/v/fop-layout.svg)](https://crates.io/crates/fop-layout)
[![docs.rs](https://img.shields.io/docsrs/fop-layout)](https://docs.rs/fop-layout)
[![License](https://img.shields.io/crates/l/fop-layout.svg)](https://github.com/cool-japan/fop/blob/master/LICENSE)

Layout engine for the Apache FOP Rust implementation. Transforms the FO tree (from `fop-core`) into an area tree that can be rendered to PDF or other formats.

**Version:** 0.1.4, in development | **Last Release:** 0.1.3, 2026-12-30

New in 0.1.3:

- `LayoutEngine` breaks paragraphs with the Knuth-Plass algorithm and splits flows, also in several columns, into pages.
- Table rows are as high as their content; long tables break between rows and repeat their header; spans and automatic column widths take effect.
- Images inside blocks and `data:` URIs are laid out; a missing image is left out with a warning; Japanese and Chinese text breaks between characters.
- `LayoutEngine::with_font_registry` measures text with the widths of embedded fonts.
- API changes: `PageBreaker::split_area` has a fourth parameter `empty_page: bool`; `Area` has the new public fields `child_flow` and `repeated_children`.

## Pipeline

```
FO Tree (fop-core)
    |
    v
LayoutEngine        -- coordinates the process
    |
    +-- BlockLayout  -- stacks blocks vertically
    +-- InlineLayout -- positions text horizontally, breaks lines
    +-- TableLayout  -- computes column widths, positions cells
    +-- ListLayout   -- positions labels and bodies side-by-side
    +-- PageBreaker  -- splits content across pages
    |
    v
Area Tree            -- positioned rectangles ready for rendering
```

## Installation

Add `fop-layout` to your `Cargo.toml`:

```toml
[dependencies]
fop-layout = "0.1.4"
```

Or with `cargo add`:

```sh
cargo add fop-layout
```

## Usage

```rust
use fop_core::FoTreeBuilder;
use fop_layout::LayoutEngine;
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
                <fo:block>Hello, Layout!</fo:block>
            </fo:flow>
        </fo:page-sequence>
    </fo:root>"#;

    let fo_tree = FoTreeBuilder::new().parse(Cursor::new(xml))?;
    let engine = LayoutEngine::new();
    let area_tree = engine.layout(&fo_tree)?;

    println!("Generated {} areas", area_tree.len());
    Ok(())
}
```

## Architecture

### `area/` — Area Tree Data Structures

| File | Lines | Description |
|------|------:|-------------|
| `types.rs` | 822 | `Area`, `AreaType` (16 types), `TraitSet`, `FontStyle` |
| `area_tree.rs` | 1,175 | `AreaTree`, `AreaNode`, `AreaId` (arena-allocated) |

**Area Types:** Page, Region, Header, Footer, SidebarStart, SidebarEnd, Column, Block, Line, Inline, Text, Space, Viewport, FloatArea, Footnote, FootnoteSeparator

Each area has a `Rect` (position + size) and a `TraitSet` for styling (font, color, borders).

### `layout/` — Layout Algorithms

| File | Lines | Description |
|------|------:|-------------|
| `engine/` | 11,485 | `LayoutEngine` — main coordinator, wires all algorithms |
| `block.rs` | 503 | `BlockLayoutContext` — vertical block stacking |
| `inline.rs` | 681 | `InlineArea`, `InlineLayoutContext`, `LineBreaker` |
| `knuth_plass.rs` | 1,279 | `KnuthPlassBreaker` — optimal line breaking algorithm |
| `table/` | 2,438 | `TableLayout`, `ColumnWidth` — table column computation |
| `list.rs` | 497 | `ListLayout`, `ListMarkerStyle` — list positioning |
| `page_break.rs` | 1,387 | `PageBreaker` — multi-page content splitting |
| `area_split.rs` | 323 | Splitting of one area at a page or column break |
| `page_number_resolver.rs` | 410 | Page numbers for `fo:page-number-citation` |
| `streaming.rs` | 1,616 | `StreamingLayoutEngine` — one area tree per page |
| `properties/` | 2,861 | Property extraction (FO properties → area traits) |

**Total: 26,355 lines across 38 files**

### Key Algorithms

#### Knuth-Plass Line Breaking

Optimal line breaking using the Knuth-Plass algorithm (same as TeX). Minimizes total "badness" across all lines rather than greedily filling each line.

```rust
use fop_layout::area::TraitSet;
use fop_layout::KnuthPlassBreaker;
use fop_types::Length;

fn break_lines() -> Result<(), Box<dyn std::error::Error>> {
    let breaker = KnuthPlassBreaker::new(Length::from_pt(300.0));
    let lines = breaker.break_text("Long paragraph text...", &TraitSet::default());
    println!("Lines: {:?}", lines);
    Ok(())
}
```

#### Table Layout

Computes column widths using fixed, proportional, or automatic sizing.

```rust
use fop_layout::{TableLayout, ColumnWidth};
use fop_types::Length;

fn compute_table() -> Result<(), Box<dyn std::error::Error>> {
    let layout = TableLayout::new(Length::from_pt(500.0))
        .with_border_spacing(Length::from_pt(2.0));

    let widths = layout.compute_fixed_widths(&[
        ColumnWidth::Fixed(Length::from_pt(100.0)),
        ColumnWidth::Proportional(2.0),
        ColumnWidth::Proportional(1.0),
    ]);
    println!("Column widths: {:?}", widths);
    Ok(())
}
```

#### List Layout

Positions list labels (markers) and bodies side-by-side with 9 marker styles.

```rust
use fop_layout::{ListLayout, ListMarkerStyle};
use fop_types::Length;

fn layout_list() -> Result<(), Box<dyn std::error::Error>> {
    let layout = ListLayout::new(Length::from_pt(400.0))
        .with_label_width(Length::from_pt(30.0))
        .with_label_separation(Length::from_pt(10.0));

    let marker = layout.generate_marker(1, ListMarkerStyle::Decimal); // "1."
    let bullet = layout.generate_marker(1, ListMarkerStyle::Disc);    // "•"
    println!("{marker} {bullet}");
    Ok(())
}
```

**Marker Styles:** Disc, Circle, Square, Decimal, LowerAlpha, UpperAlpha, LowerRoman, UpperRoman, None

#### Page Breaking

Splits content across multiple pages when it overflows.

```rust
use fop_layout::PageBreaker;
use fop_types::Length;

fn page_break_demo() -> Result<(), Box<dyn std::error::Error>> {
    let breaker = PageBreaker::new(
        Length::from_mm(210.0),  // A4 width
        Length::from_mm(297.0),  // A4 height
        [Length::from_inch(1.0); 4],  // 1-inch margins
    );

    assert_eq!(breaker.content_height(), Length::from_mm(297.0) - Length::from_inch(2.0));
    assert!(breaker.fits_on_page(Length::from_pt(100.0), Length::from_pt(200.0)));
    Ok(())
}
```

## Tests

658 tests covering:

- Block layout vertical stacking
- Inline layout horizontal positioning
- Knuth-Plass line breaking (various paragraph widths)
- Table layout (fixed, proportional, auto, mixed columns)
- List layout (all 9 marker styles, positioning)
- Page breaking (overflow detection, multi-page, area splitting)
- Area tree construction and traversal
- Property extraction from FO nodes

## Dependencies

| Crate | Version | Kind |
|-------|---------|------|
| [fop-types](https://crates.io/crates/fop-types) | workspace | Internal |
| [fop-core](https://crates.io/crates/fop-core) | workspace | Internal |
| [thiserror](https://crates.io/crates/thiserror) | 2.0 | Error handling |
| [log](https://crates.io/crates/log) | 0.4 | Logging |
| [oxiarc-png](https://crates.io/crates/oxiarc-png) | 0.4.2 | Size of PNG images (used under the name `png`) |
| [jpeg-decoder](https://crates.io/crates/jpeg-decoder) | 0.3 | Size of JPEG images |

## Related Crates

| Crate | Description |
|-------|-------------|
| [fop-types](https://crates.io/crates/fop-types) | Core types (lengths, colors, geometry, font metrics) |
| [fop-core](https://crates.io/crates/fop-core) | FO tree parser and builder |
| [fop-render](https://crates.io/crates/fop-render) | Output as PDF, SVG, PostScript, PNG/JPEG, and text |
| [fop-pdf-renderer](https://crates.io/crates/fop-pdf-renderer) | PDF reader: page images and text extraction |
| [fop-cli](https://crates.io/crates/fop-cli) | Command-line interface |

## License

Licensed under the Apache License, Version 2.0. See [LICENSE](../../LICENSE) for details.

## Author

Copyright 2024–2026 COOLJAPAN OU (Team KitaSan)
