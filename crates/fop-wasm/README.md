# @cooljapan/fop: XSL-FO in WebAssembly

[![npm](https://img.shields.io/npm/v/@cooljapan/fop.svg)](https://www.npmjs.com/package/@cooljapan/fop)
[![Crates.io](https://img.shields.io/crates/v/fop-wasm.svg)](https://crates.io/crates/fop-wasm)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](https://github.com/cool-japan/fop/blob/master/LICENSE)

Converts XSL-FO documents to PDF, SVG and plain text in JavaScript.

These are the WebAssembly bindings of [COOLJAPAN FOP](https://github.com/cool-japan/fop),
an independent XSL-FO processor in Rust. It is not a product of the Apache
Software Foundation.

**Version 0.2.0 is in development and not ready for real documents.** What does
not work yet is in [LIMITATIONS.md](https://github.com/cool-japan/fop/blob/master/docs/LIMITATIONS.md). In addition, these
bindings write no bookmarks, document language or XMP metadata, and have no way
to pass fonts, images, a title or other options.

## Usage

The npm package is built with `wasm-pack --target bundler`. It is for bundlers
that load WebAssembly modules, such as webpack 5 with `asyncWebAssembly`, and has
no `init` function:

```javascript
import { FopConverter } from '@cooljapan/fop';

const converter = new FopConverter();
try {
  const pdf = converter.convertToPdf(xslFo);   // Uint8Array
  const url = URL.createObjectURL(new Blob([pdf], { type: 'application/pdf' }));
  window.open(url);
} catch (message) {
  console.error(message);                      // a string, not an Error
}
```

For a page without a bundler or for Node.js, build the package yourself:

```bash
wasm-pack build crates/fop-wasm --release --target web      # needs `await init()` first
wasm-pack build crates/fop-wasm --release --target nodejs   # CommonJS, for require()
```

## Functions

| Function | Result |
|---|---|
| `convertFoToPdf(fo)` | `Uint8Array` |
| `convertFoToSvg(fo)` | string; the pages of a longer document are drawn over each other |
| `supportedFormats()` | `["pdf", "svg", "text"]` |

| Method of `FopConverter` | Result |
|---|---|
| `convertToPdf(fo)`, `convertToSvg(fo)` | as above |
| `convertToText(fo)` | string |
| `validate(fo)` | JSON text, `{"valid": true, "nodes": 7}` or `{"valid": false, "error": "..."}`; tells whether the document can be read, not whether it follows the Recommendation |
| `setVerbose(on)` | has no effect yet |
| `version()` | string |

wasm-pack adds type declarations for TypeScript.

## Tests

```bash
cargo test -p fop-wasm                               # native
wasm-pack test --headless --firefox crates/fop-wasm  # in a browser
```

## License

Apache License, Version 2.0; see [LICENSE](https://github.com/cool-japan/fop/blob/master/LICENSE) and [NOTICE](https://github.com/cool-japan/fop/blob/master/crates/fop-wasm/NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
