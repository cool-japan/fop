# fop-types

[![Crates.io](https://img.shields.io/crates/v/fop-types.svg)](https://crates.io/crates/fop-types)
[![Documentation](https://docs.rs/fop-types/badge.svg)](https://docs.rs/fop-types)
[![License](https://img.shields.io/crates/l/fop-types.svg)](LICENSE)

Basic types: lengths, colours, geometry, font metrics, errors and diagnostics.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development and not ready for real documents.** The
programming interface will change. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md).

## Contents

| Type | Purpose |
|---|---|
| `Length` | a length as a whole number of 1/1000 pt; `Mpt` for long sums |
| `Color`, `Gradient` | RGBA colours, also from CSS and XSL-FO notations; colour gradients |
| `Point`, `Size`, `Rect` | geometry |
| `StandardFont`, `FontMetrics`, `FontRegistry` | selection, metrics and character widths of the 14 standard PDF fonts |
| `FopError`, `Result`, `Location` | errors with the place in the document |
| `Diagnostic`, `Diagnostics` | collected warnings |
| `EventId`, `Resource`, `StopReason` | names of events, what can be limited, and why a job stopped |
| `Percentage`, `Expression` | percentages and arithmetic on lengths |

```rust
use fop_types::{Color, FontRegistry, Length};

assert_eq!(Length::from_inch(1.0), Length::from_pt(72.0));
assert_eq!(Color::parse("#f80"), Some(Color::rgb(255, 136, 0)));

let fonts = FontRegistry::new();
let helvetica = fonts.get_or_default("Helvetica");
let width = helvetica.measure_text("Hello", Length::from_pt(10.0));
assert_eq!(width, Length::from_pt(22.78));
```

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
