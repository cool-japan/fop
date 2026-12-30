# fop-types

[![Crates.io](https://img.shields.io/crates/v/fop-types.svg)](https://crates.io/crates/fop-types)
[![docs.rs](https://img.shields.io/docsrs/fop-types)](https://docs.rs/fop-types)
[![License](https://img.shields.io/crates/l/fop-types.svg)](../../LICENSE)

Foundational types for the FOP (Formatting Objects Processor) Rust implementation.
This crate has no internal dependencies. All other FOP crates except the standalone
`fop-pdf-renderer` use it for lengths, colors, geometry, font metrics, and error handling.

New in 0.1.3: bold and italic variants of the standard fonts have their own character
widths, and `FontRegistry::add_family` takes the metrics of other fonts.

## Installation

Add `fop-types` to your `Cargo.toml`:

```toml
[dependencies]
fop-types = "0.1.4"
```

## Types

### `Length`

Dimensional measurements stored as integer millipoints (1/1000 of a typographic point)
for precision without floating-point errors.

```rust
use fop_types::Length;

fn example() -> Result<(), Box<dyn std::error::Error>> {
    let a = Length::from_pt(72.0);    // 72 points
    let b = Length::from_inch(1.0);   // 1 inch = 72 points
    assert_eq!(a, b);

    let c = Length::from_mm(210.0);   // A4 width
    let d = Length::from_cm(21.0);    // Same thing
    assert_eq!(c, d);

    // Arithmetic
    let sum = a + b;
    let half = a / 2;

    // Convert back to physical units
    println!("sum = {} pt", sum.to_pt());
    println!("half = {} mm", half.to_mm());
    Ok(())
}
```

### `Color`

RGBA color values with named color constants and hex parsing.

```rust
use fop_types::Color;

fn example() -> Result<(), Box<dyn std::error::Error>> {
    let red = Color::RED;
    let custom = Color::from_hex("#FF8800").ok_or("invalid color")?;
    let transparent = Color::rgba(255, 0, 0, 128);

    assert_eq!(red.r, 255);
    assert_eq!(custom.g, 0x88);
    assert_eq!(transparent.a, 128);
    Ok(())
}
```

### `Point`, `Size`, `Rect`

2D geometry types using `Length` for coordinates.

```rust
use fop_types::{Length, Point, Size, Rect};

fn example() -> Result<(), Box<dyn std::error::Error>> {
    let origin = Point::new(Length::from_pt(10.0), Length::from_pt(20.0));
    let size = Size::new(Length::from_pt(100.0), Length::from_pt(50.0));
    let rect = Rect::from_point_size(origin, size);

    assert!(rect.contains(Point::new(
        Length::from_pt(50.0),
        Length::from_pt(30.0),
    )));
    Ok(())
}
```

### `FontMetrics` / `FontRegistry`

Font measurement data for layout calculations. Provides character widths, ascender,
descender, cap height, and x-height for the 14 standard PDF fonts.

```rust
use fop_types::{FontRegistry, Length};

fn example() -> Result<(), Box<dyn std::error::Error>> {
    let registry = FontRegistry::new();
    let helvetica = registry
        .get("Helvetica")
        .ok_or("font not found")?;
    let width = helvetica.measure_text("Hello", Length::from_pt(12.0));

    println!("\"Hello\" in 12pt Helvetica = {} pt", width.to_pt());
    Ok(())
}
```

### `FopError` / `Result`

Base error type of the FOP crates, built on `thiserror`.

```rust
use fop_types::{FopError, Result};

fn parse_something(input: &str) -> Result<i32> {
    input.parse::<i32>().map_err(|e| {
        FopError::ParseError(format!("invalid integer: {e}"))
    })
}
```

## Modules

| Module | Lines | Description |
|--------|------:|-------------|
| `length.rs` | 1,155 | Length type with unit conversions (pt, mm, cm, inch, millipoints) |
| `color.rs` | 1,108 | RGBA color with hex parsing and named constants |
| `geometry.rs` | 661 | Point, Size, Rect — 2D geometry primitives |
| `font_metrics.rs` | 1,685 | FontMetrics, FontRegistry — font measurement for layout |
| `percentage.rs` | 963 | Percentage values that resolve against a base length |
| `expression.rs` | 1,062 | Expression, EvalContext — arithmetic such as `calc()` in property values |
| `gradient.rs` | 514 | Linear and radial gradients with color stops |
| `error.rs` | 93 | FopError enum with thiserror derive |
| `lib.rs` | 25 | Public re-exports |
| **Total** | **7,266** | |

## Tests

462 tests covering:

- Length unit conversions (pt, mm, cm, inch) and arithmetic
- Color hex parsing, named colors, edge cases
- Geometry containment, intersection, size calculations
- Font metrics string width computation
- Error type Display/Debug

## Dependencies

| Crate | Version | Purpose |
|-------|---------|---------|
| `thiserror` | 2.0 | Derive macro for error types |

## Related Crates

| Crate | Description |
|-------|-------------|
| [`fop-core`](https://crates.io/crates/fop-core) | XSL-FO parser and document model |
| [`fop-layout`](https://crates.io/crates/fop-layout) | Page layout engine |
| [`fop-render`](https://crates.io/crates/fop-render) | Output as PDF, SVG, PostScript, PNG/JPEG, and text |
| [`fop-pdf-renderer`](https://crates.io/crates/fop-pdf-renderer) | PDF reader: page images and text extraction |
| [`fop-cli`](https://crates.io/crates/fop-cli) | Command-line interface |

## License

Licensed under the Apache License, Version 2.0. See [LICENSE](../../LICENSE) for details.

## Author

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)

Repository: <https://github.com/cool-japan/fop>
