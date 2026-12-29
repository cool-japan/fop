# fop-types

[![Crates.io](https://img.shields.io/crates/v/fop-types.svg)](https://crates.io/crates/fop-types)
[![Documentation](https://docs.rs/fop-types/badge.svg)](https://docs.rs/fop-types)
[![License](https://img.shields.io/crates/l/fop-types.svg)](LICENSE)

Basic types: lengths, colours, geometry, font metrics, errors and diagnostics.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development; check the output before you use it.** The
programming interface can still change. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md).

## Contents

| Type | Purpose |
|---|---|
| `Length` | a length as a whole number of 1/1000 pt; `Mpt` for long sums |
| `Color`, `Gradient` | RGBA colours, also from CSS and XSL-FO notations; colour gradients |
| `Point` | a position |
| `StandardFont` | selection, metrics and character widths of the 14 standard PDF fonts |
| `FopError`, `Result`, `Location` | errors with the place in the document |
| `Diagnostic`, `Diagnostics` | collected warnings |
| `EventId`, `Resource`, `StopReason` | names of events, what can be limited, and why a job stopped |
| `NumberMap`, `NumberSet` | quick maps for keys that the program gives out itself, such as numbers of nodes |

```rust
use fop_types::{Color, Length, StandardFont};

assert_eq!(Length::from_inch(1.0), Length::from_pt(72.0));
assert_eq!(Color::parse("#f80"), Some(Color::rgb(255, 136, 0)));

// In thousandths of the font size
let width = |c| StandardFont::Helvetica.glyph(c).width();
assert_eq!("Hello".chars().map(width).sum::<u16>(), 2278);
```

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
