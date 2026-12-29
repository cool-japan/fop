# fop-resources

[![Crates.io](https://img.shields.io/crates/v/fop-resources.svg)](https://crates.io/crates/fop-resources)
[![Documentation](https://docs.rs/fop-resources/badge.svg)](https://docs.rs/fop-resources)
[![License](https://img.shields.io/crates/l/fop-resources.svg)](LICENSE)

URIs, the access policy for external resources, resolvers, and images.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent XSL-FO
processor in Rust. It is not a product of the Apache Software Foundation.

**Version 0.2.0 is in development; check the output before you use it.** The
programming interface can still change. The layout measures pictures with this crate, and all
output formats load them through it. What does not work yet is in
[LIMITATIONS.md](../../docs/LIMITATIONS.md).

## Contents

| Module | Purpose |
|---|---|
| `uri`, `data_uri` | URIs as in RFC 3986, and `data:` |
| `policy` | what a document may load |
| `resolver` | loading from memory, from directories, or by the host |
| `image` | recognising and measuring pictures, and decoding PNG, JPEG, TIFF, GIF and BMP; `fop-render` paints SVG |
| `events` | names of the events that this crate reports |

## Features

| Feature | Default | Purpose |
|---|---|---|
| `fs` | yes | read files below allowed directories |
| `tiff`, `gif` | yes | decode these formats |

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
