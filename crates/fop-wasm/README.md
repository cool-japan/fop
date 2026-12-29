# @cooljapan/fop: XSL-FO in WebAssembly

[![npm](https://img.shields.io/npm/v/@cooljapan/fop.svg)](https://www.npmjs.com/package/@cooljapan/fop)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](https://github.com/cool-japan/fop/blob/master/LICENSE)

Converts XSL-FO documents to PDF, SVG and plain text in JavaScript.

These are the WebAssembly bindings of [COOLJAPAN FOP](https://github.com/cool-japan/fop),
an independent XSL-FO processor in Rust. It is not a product of the Apache
Software Foundation.

**Version 0.2.0 is in development; check the output before you use it.** What does
not work yet is in [LIMITATIONS.md](https://github.com/cool-japan/fop/blob/master/docs/LIMITATIONS.md). These bindings have no options for
PNG, JPEG and PostScript output, encryption, PDF/A or a title; the `fop` command has.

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
| `convertFoToSvg(fo)` | string; the pages of a longer document are below each other |
| `supportedFormats()` | `["pdf", "svg", "text"]` |

| Method of `FopConverter` | Result |
|---|---|
| `convertToPdf(fo)`, `convertToSvg(fo)` | as above |
| `convertToText(fo)` | string |
| `validate(fo)` | JSON text, `{"valid": true, "nodes": 7}` or `{"valid": false, "error": "..."}`; tells whether the document can be read, not whether it follows the Recommendation. |
| `setVerbose(on)` | writes problems with the document to the console |
| `version()` | string |

These have the 14 standard fonts of PDF only, so they show no Japanese, for example.

### Fonts, pictures and limits

WebAssembly cannot read files and FOP loads nothing from the network, so the program
hands over everything that a document needs:

```javascript
import { FopProcessor } from '@cooljapan/fop';

const load = async (url) => new Uint8Array(await (await fetch(url)).arrayBuffer());

const processor = new FopProcessor();
processor.addFont(await load('fonts/NotoSansJP-Regular.ttf'));  // ["Noto Sans JP"]
processor.addResource('logo.png', await load('img/logo.png'));  // src="logo.png"
processor.setLimits({ strict: true, maxPages: 100 });
processor.setTimeout(10000);
processor.onEvent((event) => console.warn(event.line, event.message));
const pdf = processor.convert(xslFo, 'pdf');
```

| Method of `FopProcessor` | Meaning |
|---|---|
| `addFont(bytes)` | adds a TrueType or OpenType font or collection, and returns the names for `font-family` |
| `addResource(uri, bytes)` | adds a file for documents. The URI can be relative to the base URI |
| `setBaseUri(uri)` | the absolute URI that references are relative to, for example that of the document. Without it, equal relative references match |
| `setLimits(limits)` | an object, see below. It replaces all earlier limits |
| `setTimeout(milliseconds)` | the greatest time for one conversion |
| `onEvent(callback)` | a function that gets an object for each problem, see below |
| `convert(fo, format)` | `Uint8Array`. The format is `"pdf"`, which is the default, `"svg"` or `"text"`, and the last two are in UTF-8 |

The limits are `maxInputBytes`, `maxNodes`, `maxDepth`, `maxPages`, `maxAreas`,
`maxImagePixels`, `maxResourceBytes`, `maxOutputBytes`. The depth can be 200 at most, and
`null` removes another limit. `strict: true` starts from low limits, for documents of
strangers. The values of both sets are in the
[guide of the command](https://github.com/cool-japan/fop/blob/master/crates/fop-cli/USAGE.md).
A picture with too many pixels or bytes is left out, with an event. Beyond any other
limit, and after the time, `convert` throws a string.

An event has `id`, such as `"resources.not-found"`, `severity` (`"info"`, `"warning"`,
`"error"` or `"fatal"`), `message`, `params`, and `line` and `column`, which are `null` if
the place is not known. The conversion stops if the function returns `false` or throws;
what it throws reaches the caller of `convert`.

wasm-pack adds type declarations for TypeScript.

## Tests

```bash
cargo test -p fop-wasm                                         # native
wasm-pack test --release --headless --firefox crates/fop-wasm  # in a browser
```

The module of 0.2.0 has about 7.2 MB after `wasm-opt -Oz`, and 2.9 MB with gzip.

Two features that the other packages have are off by default, because of their size:

| Feature | Purpose | Adds, with gzip |
|---|---|--:|
| `hyphenation` | patterns for `hyphenate="true"` in 34 languages; without them, only soft hyphens work, and a warning says so | 0.4 MB |
| `segment-icu` | words of Thai, Lao, Khmer and Burmese | 0.3 MB |

```bash
wasm-pack build --release crates/fop-wasm -- --features hyphenation
```

## License

Apache License, Version 2.0; see [LICENSE](https://github.com/cool-japan/fop/blob/master/LICENSE) and [NOTICE](https://github.com/cool-japan/fop/blob/master/crates/fop-wasm/NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
