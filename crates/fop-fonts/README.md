# fop-fonts

[![Crates.io](https://img.shields.io/crates/v/fop-fonts.svg)](https://crates.io/crates/fop-fonts)
[![Documentation](https://docs.rs/fop-fonts/badge.svg)](https://docs.rs/fop-fonts)
[![License](https://img.shields.io/crates/l/fop-fonts.svg)](LICENSE)

Finding fonts, choosing one for each character, shaping, metrics, outlines and
subsets for embedding.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development and not ready for real documents.** This crate
is being built: it has its modules, features and the names of its events, and
the other crates do not use it yet. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md).

## Planned contents

| Module | Purpose |
|---|---|
| `index`, `face` | the available fonts |
| `request`, `matching`, `fallback` | choosing a font for a text, by family, style, language and character |
| `itemize`, `segment`, `shape` | dividing a paragraph, line breaks, and glyphs |
| `paragraph`, `line`, `session` | the interface for layout and renderers |
| `metrics`, `outline`, `substitute` | sizes and shapes of glyphs |
| `embed`, `subset` | what may be embedded, and the program for it |
| `events` | names of the events that this crate reports |

## Features

| Feature | Default | Purpose |
|---|---|---|
| `system-fonts` | yes | scan directories, among them those of the platform |
| `segment-icu` | yes | line breaks by `icu_segmenter`; otherwise by `unicode-linebreak` |
| `woff` | no | read WOFF and WOFF2 |

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
