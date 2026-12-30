# @cooljapan/fop

[![npm](https://img.shields.io/npm/v/@cooljapan/fop.svg)](https://www.npmjs.com/package/@cooljapan/fop)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](https://github.com/cool-japan/fop/blob/master/LICENSE)
[![WebAssembly](https://img.shields.io/badge/WebAssembly-ready-654FF0?logo=webassembly)](https://webassembly.org/)

WebAssembly bindings for [FOP](https://github.com/cool-japan/fop) -- a high-performance, pure-Rust reimplementation of the Apache FOP XSL-FO processor. Published as **`@cooljapan/fop`** on npm, this package exposes XSL-FO to PDF, SVG, and plain-text conversion in the browser and in Node.js via [wasm-bindgen](https://github.com/rustwasm/wasm-bindgen).

**Pure Rust implementation compiled to WebAssembly -- no native dependencies required.**

> **v0.1.3** released on 2026-12-30 -- long documents are split into pages; tables, lists, nested blocks, and `data:` images are laid out; Japanese and Chinese text breaks into lines; the PDF contains bookmarks, working links, the document language, and XMP metadata.

---

## Features

- **XSL-FO to PDF** -- converts XSL-FO documents to valid PDF bytes (`Uint8Array`) consumable directly by the browser or Node.js
- **XSL-FO to SVG** -- renders XSL-FO to scalable vector graphics (SVG string)
- **XSL-FO to plain text** -- extracts text content from XSL-FO documents
- **Document validation** -- checks that XSL-FO can be parsed, without rendering; returns a JSON result with node count or error details
- **Class-based API** (`FopConverter`) -- one object for many conversions
- **One-shot function API** (`convertFoToPdf`, `convertFoToSvg`) -- convenience functions for ad-hoc conversions without instantiating a class
- **Supported format query** (`supportedFormats`) -- returns the list of supported output format identifiers at runtime
- **TypeScript support** -- type declarations (`.d.ts`) included out of the box
- **Pure Rust** -- no native C/Fortran dependencies; compiles cleanly to `wasm32-unknown-unknown`

PDF text is set in Helvetica, so only Western European characters can be printed; others become `?`. Images must be PNG or JPEG in `data:` URIs; others are left out. More limits are listed in [docs/LIMITATIONS.md](https://github.com/cool-japan/fop/blob/master/docs/LIMITATIONS.md).

---

## Installation

```bash
npm install @cooljapan/fop
# or
yarn add @cooljapan/fop
```

The crate `fop-wasm` is not on crates.io. In Rust, use `fop-core`, `fop-layout`, and `fop-render`.

---

## Quick Start

### Bundler (Webpack / Vite)

The npm package is built for bundlers. The bundler loads the WASM module, so there is no `init()` call:

```javascript
import { FopConverter } from '@cooljapan/fop';

const fop = new FopConverter();
const pdfBytes = fop.convertToPdf(foXml);

// Display in browser
const blob = new Blob([pdfBytes], { type: 'application/pdf' });
const url = URL.createObjectURL(blob);
window.open(url);
```

### Node.js

Node.js must be able to import WASM modules; version 26 can.

```javascript
import { FopConverter } from '@cooljapan/fop';
import { writeFileSync } from 'node:fs';

const fop = new FopConverter();
const pdfBytes = fop.convertToPdf(foXml);

// Write to file
writeFileSync('output.pdf', pdfBytes);
console.log('PDF written to output.pdf');
```

### Browser without a bundler (web target)

This needs a [build from source](#building-from-source) with `--target web`. The WASM module must be initialized with `await init()` before calling any conversion function.

```javascript
import init, { FopConverter } from './pkg/fop_wasm.js';

await init();

const fop = new FopConverter();
const pdfBytes = fop.convertToPdf(foXml);
```

---

## Usage Examples

The following examples use a shared XSL-FO document for clarity:

```javascript
const foXml = `<?xml version="1.0" encoding="UTF-8"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4"
                           page-width="210mm" page-height="297mm"
                           margin-top="20mm" margin-bottom="20mm"
                           margin-left="25mm" margin-right="25mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="18pt" font-weight="bold">Hello, FOP!</fo:block>
      <fo:block font-size="12pt" space-before="6pt">
        Rendered entirely in WebAssembly.
      </fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>`;
```

### PDF Conversion

```javascript
import { FopConverter } from '@cooljapan/fop';

const fop = new FopConverter();

// Returns Uint8Array containing valid PDF bytes
const pdfBytes = fop.convertToPdf(foXml);

// Browser: display in a new tab
const blob = new Blob([pdfBytes], { type: 'application/pdf' });
const url = URL.createObjectURL(blob);
window.open(url);
```

### SVG Conversion

```javascript
import { FopConverter } from '@cooljapan/fop';

const fop = new FopConverter();

// Returns a string containing <svg>...</svg> markup
const svgString = fop.convertToSvg(foXml);

// Embed directly in the DOM
document.getElementById('preview').innerHTML = svgString;
```

### Text Extraction

```javascript
import { FopConverter } from '@cooljapan/fop';

const fop = new FopConverter();

// Returns plain text content extracted from the XSL-FO document
const textContent = fop.convertToText(foXml);
console.log(textContent);
// Output: "Hello, FOP!\nRendered entirely in WebAssembly."
```

### Document Validation

```javascript
import { FopConverter } from '@cooljapan/fop';

const fop = new FopConverter();

// Returns JSON: {"valid": true, "nodes": 10} or {"valid": false, "error": "..."}
const validationJson = fop.validate(foXml);
const result = JSON.parse(validationJson);

if (result.valid) {
  console.log(`Document is valid (${result.nodes} nodes)`);
} else {
  console.error(`Validation failed: ${result.error}`);
}
```

### One-shot Functions vs FopConverter Class

For simple one-off conversions, use the standalone functions without instantiating a class:

```javascript
import { convertFoToPdf, convertFoToSvg, supportedFormats } from '@cooljapan/fop';

// One-shot PDF conversion
const pdfBytes = convertFoToPdf(foXml);

// One-shot SVG conversion
const svgString = convertFoToSvg(foXml);

// Query available output formats
const formats = supportedFormats(); // ["pdf", "svg", "text"]
console.log('Supported formats:', formats.join(', '));
```

For repeated conversions, use the `FopConverter` class:

```javascript
import { FopConverter } from '@cooljapan/fop';

const fop = new FopConverter();

const pdf1 = fop.convertToPdf(document1);
const pdf2 = fop.convertToPdf(document2);
const svg1 = fop.convertToSvg(document3);

console.log(fop.version()); // "fop-wasm 0.1.4"
```

### Error Handling

All conversion methods throw when conversion fails. The thrown value is a string with the message, not an `Error` object:

```javascript
try {
  const pdf = fop.convertToPdf(invalidFoXml);
} catch (err) {
  console.error('Conversion failed:', err);
}
```

---

## API Reference

### `FopConverter` Class

The primary API surface. Create an instance and call conversion methods on it.

| Method | Signature | Returns | Description |
|---|---|---|---|
| `constructor` | `new FopConverter()` | `FopConverter` | Create a new converter instance |
| `convertToPdf` | `convertToPdf(fo_xml: string)` | `Uint8Array` | Convert XSL-FO to PDF bytes |
| `convertToSvg` | `convertToSvg(fo_xml: string)` | `string` | Convert XSL-FO to SVG markup |
| `convertToText` | `convertToText(fo_xml: string)` | `string` | Extract plain text from XSL-FO |
| `validate` | `validate(fo_xml: string)` | `string` | Validate XSL-FO and return JSON result |
| `setVerbose` | `setVerbose(verbose: boolean)` | `void` | Has no effect yet |
| `version` | `version()` | `string` | Get version string (`"fop-wasm 0.1.4"`) |
| `free` | `free()` | `void` | Explicitly free WASM memory (optional; GC handles this) |

### Standalone Functions

| Function | Signature | Returns | Description |
|---|---|---|---|
| `convertFoToPdf` | `convertFoToPdf(fo_xml: string)` | `Uint8Array` | One-shot XSL-FO to PDF conversion |
| `convertFoToSvg` | `convertFoToSvg(fo_xml: string)` | `string` | One-shot XSL-FO to SVG conversion |
| `supportedFormats` | `supportedFormats()` | `string[]` | Returns `["pdf", "svg", "text"]` |

### Initialization

| Function | Signature | Description |
|---|---|---|
| `init` (default export) | `init(input?: RequestInfo \| URL \| Response \| BufferSource \| WebAssembly.Module)` | Initialize the WASM module. Exists only in a build with `--target web`, where it is required before any API call. The npm package does not have it. |

---

## TypeScript Support

Type declarations are included in the package. The generated `.d.ts` provides full type safety:

```typescript
export class FopConverter {
  constructor();
  setVerbose(verbose: boolean): void;
  convertToPdf(fo_xml: string): Uint8Array;
  convertToSvg(fo_xml: string): string;
  convertToText(fo_xml: string): string;
  validate(fo_xml: string): string;
  version(): string;
  free(): void;
}

export function convertFoToPdf(fo_xml: string): Uint8Array;
export function convertFoToSvg(fo_xml: string): string;
export function supportedFormats(): string[];
```

---

## Platform Details

| Aspect | Bundler (`webpack`/`vite`) | Node.js | Browser (own build with `--target web`) |
|---|---|---|---|
| Import style | `import { ... } from '@cooljapan/fop'` | `import { ... } from '@cooljapan/fop'` | `import init, { ... } from './pkg/fop_wasm.js'` |
| Initialization | Handled by bundler | Not required | `await init()` required |
| PDF output | `Uint8Array` -> `Blob` -> object URL | `Uint8Array` -> `writeFileSync` | `Uint8Array` -> `Blob` -> object URL |
| SVG output | Set `innerHTML` directly | Write to file or respond via HTTP | Set `innerHTML` directly |

### Webpack / Vite Integration

Webpack 5.114 and Vite 8.4 build the package without configuration. Older versions can need an option or a plugin for WebAssembly modules, such as `experiments.asyncWebAssembly` in Webpack 5.

```javascript
// Dynamic import pattern for lazy loading
const { FopConverter } = await import('@cooljapan/fop');
const fop = new FopConverter();
```

---

## Building from Source

### Prerequisites

```bash
# Install wasm-pack (the crate needs Rust 1.89 or later)
cargo install wasm-pack

# Install the wasm32-unknown-unknown target
rustup target add wasm32-unknown-unknown
```

### Build commands

```bash
# Browser (ES module)
wasm-pack build crates/fop-wasm --target web --out-dir pkg

# Node.js (CommonJS)
wasm-pack build crates/fop-wasm --target nodejs --out-dir pkg-nodejs

# Bundler (for Webpack/Vite), as published on npm
wasm-pack build crates/fop-wasm --target bundler --out-dir pkg-bundler
```

After building, the output directory contains:
- `fop_wasm_bg.wasm` -- the compiled WebAssembly binary
- `fop_wasm.js` -- JavaScript glue code
- `fop_wasm.d.ts` -- TypeScript declarations
- `package.json` -- npm package metadata

### Running WASM tests

```bash
# Run tests in a headless browser (requires wasm-pack)
wasm-pack test crates/fop-wasm --headless --chrome

# Run native (non-WASM) unit tests
cargo test -p fop-wasm
```

---

## Feature Flags

| Feature | Default | Description |
|---|---|---|
| *(none)* | -- | The crate has no optional Cargo features. All output formats (PDF, SVG, text) are always available. The `fop-render` dependency is included with `default-features = false` to minimize WASM binary size. |

---

## Crate Architecture

`fop-wasm` is a thin wasm-bindgen adapter layer over the core FOP pipeline:

```
JavaScript / TypeScript
        |
   wasm-bindgen
        |
   fop-wasm (this crate)
        |
   +-----------+----------+----------+
   |           |          |          |
fop-core   fop-layout  fop-render  fop-types
(parse)    (layout)    (PDF/SVG)   (types/errors)
```

The conversion pipeline in each method follows three deterministic steps:

1. **Parse** -- `FoTreeBuilder::new().parse(cursor)` produces an arena-allocated FO tree
2. **Layout** -- `LayoutEngine::new().layout(&arena)` produces an area tree
3. **Render** -- `PdfRenderer` / `SvgRenderer` / `TextRenderer` serializes the area tree to the target format

Because `FoArena` carries a lifetime parameter for property inheritance, the entire parse-layout-render pipeline executes within a single function call, keeping lifetimes on the stack.

---

## Related Crates

| Crate | Description |
|---|---|
| [`fop-types`](https://crates.io/crates/fop-types) | Shared types: `Length`, `Color`, `Rect`, `FopError` |
| [`fop-core`](https://crates.io/crates/fop-core) | XSL-FO document parsing and property system |
| [`fop-layout`](https://crates.io/crates/fop-layout) | Layout engine: block, inline, table, list |
| [`fop-render`](https://crates.io/crates/fop-render) | Rendering backends: PDF, SVG, text |
| [`fop-cli`](https://crates.io/crates/fop-cli) | Command-line interface |
| [`fop-python`](https://pypi.org/project/fop2/) | Python bindings (PyPI package `fop2`) |

---

## Author

COOLJAPAN OU (Team KitaSan)

## Repository

<https://github.com/cool-japan/fop>

## License

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)

Licensed under the Apache License, Version 2.0. See [LICENSE](https://github.com/cool-japan/fop/blob/master/LICENSE) for details.

```
Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

    http://www.apache.org/licenses/LICENSE-2.0

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.
```
