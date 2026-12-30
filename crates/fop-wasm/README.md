# @cooljapan/fop: XSL-FO in WebAssembly

[![npm](https://img.shields.io/npm/v/@cooljapan/fop.svg)](https://www.npmjs.com/package/@cooljapan/fop)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](https://github.com/cool-japan/fop/blob/master/LICENSE)

Converts XSL-FO documents, or XML documents with an XSLT stylesheet, to PDF, PostScript,
SVG, PNG, JPEG and plain text in JavaScript.

These are the WebAssembly bindings of [COOLJAPAN FOP](https://github.com/cool-japan/fop),
an independent XSL-FO processor in Rust. It is not a product of the Apache
Software Foundation.

**Version 0.2.0 is in development; check the output before you use it.** What does
not work yet is in [LIMITATIONS.md](https://github.com/cool-japan/fop/blob/master/docs/LIMITATIONS.md).

## Usage

The npm package is built with `wasm-pack --target bundler`. It is for bundlers
that load WebAssembly modules, such as webpack 5 with `asyncWebAssembly`, and has
no `init` function:

```javascript
import { FopProcessor } from '@cooljapan/fop';

const processor = new FopProcessor();
try {
  const pdf = processor.convert(xslFo, { title: 'Report', pdfVersion: '1.7' });
  const url = URL.createObjectURL(new Blob([pdf], { type: 'application/pdf' }));
  window.open(url);
} catch (error) {
  console.error(error.kind, error.line, error.message);
}
```

For a page without a bundler or for Node.js, build the package yourself:

```bash
wasm-pack build crates/fop-wasm --release --target web      # needs `await init()` first
wasm-pack build crates/fop-wasm --release --target nodejs   # CommonJS, for require()
```

A conversion occupies the thread that calls it, so a page stays usable only if a worker
does the work. A `FopProcessor` can be used for any number of documents, and reads its fonts
once. `processor.free()` gives back its memory.

## Fonts, pictures and stylesheets

WebAssembly cannot read files and FOP loads nothing from the network, so the program
hands over everything that a document needs, as bytes with a name:

```javascript
const load = async (url) => new Uint8Array(await (await fetch(url)).arrayBuffer());

const processor = new FopProcessor();
processor.addFont(await load('fonts/NotoSansJP-Regular.ttf'));    // ["Noto Sans JP"]
processor.addResource('logo.png', await load('img/logo.png'));    // src="logo.png"
processor.addResource('invoice.xsl', await load('invoice.xsl'));
processor.setLimits({ strict: true, maxPages: 100 });
processor.setTimeout(10000);

const { files, pages, events } = processor.process(xml, {
  stylesheet: 'invoice.xsl',
  parameters: { currency: 'JPY' },
  format: 'png',
  resolution: 150,
});
```

Without `addFont` there are the 14 standard fonts of PDF only. They show no Japanese, for
example, and they are not in the module: PDF/A, PDF/UA, PNG and JPEG need a font from
`addFont` for text, and the error names the font that is missing. There are no fonts of the
system.

An XML document for a stylesheet can bring in only resources as external entities. One that
was not added is an error with the name of the entity. A document type definition that was not
added is left out, with the event `xslt.dtd-not-read`. The same holds for a text that the
stylesheet gives to `parse-xml()`.

| Method of `FopProcessor` | Meaning |
|---|---|
| `convert(document, options)` | returns one `Uint8Array`; SVG has the pages below each other, and PNG and JPEG are possible for one page |
| `process(document, options)` | returns an object with `files` (one for each page of SVG, PNG and JPEG, otherwise one), `pages`, `events`, `format` and `mimeType` |
| `check(document, options)` | reads the document, applies the stylesheet, converts nothing, and returns the events, also those about references to page masters, regions and ids that do not exist |
| `addFont(bytes)` | adds a TrueType, OpenType, WOFF or WOFF2 font or a collection, and returns the names for `font-family` |
| `addResource(uri, bytes)` | adds a file for documents, stylesheets and the configuration. The URI can be relative to the base URI |
| `setBaseUri(uri)` | the absolute URI that references are relative to, for example that of the document. Without it, equal relative references match |
| `setConfiguration(file)` | a configuration file of Apache FOP (`fop.xconf`): the name of a resource, or the content. The fonts in it are resources too |
| `addHyphenation(language, uri)` | a resource with patterns for hyphenation, in the format of Apache FOP or TeX |
| `setLimits(limits)` | an object, see below. It replaces all earlier limits |
| `setTimeout(milliseconds)` | the greatest time for one conversion |
| `onEvent(callback)` | a function that gets an object for each problem, see below |
| `setSeverities(severities)` | an object with names of events, or their beginnings such as `fonts`, and severities |
| `setAbortOn(severity)` | the severity of events that stop the conversion; `"fatal"` by default |
| `setStrictValidation(on)` | refuses wrong nesting, unknown elements and properties, required properties that are missing, repeated ids, and references to page masters, regions and ids that do not exist |

The document is a string, or a `Uint8Array` in the encoding that it declares. Wherever bytes
are possible, an `ArrayBuffer` and other views of one are too. A resource cannot be a string;
`new TextEncoder().encode(text)` makes bytes of it.

`convert` returns only the file. Its events are lost without a function of `onEvent`, so use
`process` to see them. `check` looks at the options for the output, but not whether the
document can become PDF/A, for example.

### Options

The options are the name of a format, or a plain object (no `Map` and no instance of a class). An option that does not exist, or that
is not for the format, is an error.

| Option | Meaning |
|---|---|
| `format` | `"pdf"` (default), `"ps"`, `"svg"`, `"png"`, `"jpeg"` or `"text"` |
| `stylesheet` | XSLT that makes the XSL-FO document: the name of a resource, or the content, which begins with `<` if it is a string |
| `parameters` | an object with the parameters of the stylesheet |
| `name` | the name of the document for messages |
| `resolution` | of PNG and JPEG in dots per inch, 96 by default |
| `quality` | of JPEG, from 1 to 100, 85 by default |
| `title`, `author`, `subject`, `keywords` | information about a PDF file, unless the document has its own |
| `creationDate` | the time of the conversion, a `Date` or milliseconds; now by default. With the same one, a PDF file without encryption is the same each time |
| `pdfVersion` | `"1.4"` to `"1.7"` |
| `pdfa` | a profile such as `"2b"` or `"PDF/A-3a"` |
| `pdfUa` | `true` for PDF/UA-1 |
| `tagged` | `true` for tagged PDF |
| `transparentImages` | in PDF/A-1: `"refuse"` (default) or `"flatten"` |
| `ownerPassword`, `userPassword` | encrypt the PDF file |
| `encryption` | `"aes256"` (default), `"aes128"` or `"rc4"` |
| `forbid` | an array of `"print"`, `"print-high-quality"`, `"copy"`, `"modify"`, `"annotate"`, `"fill-forms"`, `"accessibility"`, `"assemble"` |
| `compress` | `false` leaves the PDF file uncompressed |

The random numbers for encryption come from `crypto.getRandomValues`.

### Limits

The limits are `maxInputBytes`, `maxNodes`, `maxDepth`, `maxPages`, `maxAreas`,
`maxImagePixels`, `maxResourceBytes`, `maxOutputBytes`, `maxStylesheetMemory`. The last one is
in bytes, for the strings and sequences of a stylesheet; the module can need about four times
as much for a moment, and its memory ends at 4 GB. The depth can be 200 at most, and `null`
removes another limit. `strict: true` starts from low limits, for documents of
strangers. The values of both sets are in the
[guide of the command](https://github.com/cool-japan/fop/blob/master/crates/fop-cli/USAGE.md).
A picture with too many pixels or bytes is left out, with an event. Beyond any other
limit, and after the time, the conversion ends with an error.

### Events

An event has `id`, such as `"resources.not-found"`, `severity` (`"info"`, `"warning"`,
`"error"` or `"fatal"`), `message`, `params`, and `file`, `line` and `column`, which are
`null` if the place is not known. `file` is also `null` if the place is in the document.
`process` returns all events, and the function of `onEvent` gets each when it happens. The
conversion stops if the function returns `false` or throws; what it throws reaches the
caller of `convert`.

### Errors

Every other failure of a call is an `Error` with the `name` `"FopError"` and these
properties:

| Property | Meaning |
|---|---|
| `kind` | `"options"`, `"io"` (a file was not added), `"document"`, `"stylesheet"`, `"conformance"` (PDF/A, PDF/UA), `"conversion"`, `"limit"`, `"timeout"`, `"event"` or `"internal"` |
| `code` | the code of an XSLT error such as `"XTSE0010"`, `"font-missing"` (PNG or JPEG needs a font), the id of the event that has stopped the conversion, the name of the limit, or `null` |
| `file`, `line`, `column` | the place, as in events |

`"internal"` is a defect of FOP, or a lack of memory or of stack. The module and the
processor work after a defect, but the memory of the call is lost; after a lack of memory,
load the module again. After a lack of stack, all work is refused until you do so.
Conversions in the function of `onEvent` have a limit of four inside of each other.

What wasm-bindgen refuses is an `Error` without these properties: a method that changes the
processor, or `free`, in the function of `onEvent` during a conversion of that processor, and
the use of a processor after `free`.

wasm-pack adds type declarations for TypeScript: `FopOptions`, `FopResult`, `FopEvent`,
`FopError`, `FopLimits`, `FopFormat` and `FopSeverity`.

## Functions without options

The interface of 0.1 is still there. Its errors are `FopError` objects too, not strings.

| Function | Result |
|---|---|
| `convertFoToPdf(fo)` | `Uint8Array` |
| `convertFoToSvg(fo)` | string; the pages of a longer document are below each other |
| `supportedFormats()` | the names for `format` |

| Method of `FopConverter` | Result |
|---|---|
| `convertToPdf(fo)`, `convertToSvg(fo)` | as above |
| `convertToText(fo)` | string |
| `validate(fo)` | JSON text, `{"valid": true, "nodes": 7}` or `{"valid": false, "error": "..."}`; tells whether the document can be read, not whether it follows the Recommendation. |
| `setVerbose(on)` | writes problems with the document to the console |
| `version()` | string |

## Size

The module has 12.4 MB, and 4.9 MB with gzip, after `wasm-opt -Oz`, which `wasm-pack build
--release` runs. Without default features it has 7.3 MB, and 3.0 MB with gzip; that has PDF
with all its options, PostScript, SVG and text. The features add:

| Feature | On by default | MB | MB with gzip | What it adds |
|---|---|---|---|---|
| `xslt` | yes | 3.75 | 1.34 | the option `stylesheet` |
| `raster` | yes | 0.80 | 0.32 | PNG and JPEG |
| `woff` | yes | 0.24 | 0.11 | fonts in WOFF and WOFF2 |
| `tiff` | yes | 0.17 | 0.07 | TIFF pictures |
| `config` | yes | 0.05 | 0.02 | `setConfiguration` |
| `gif` | yes | 0.02 | 0.01 | GIF pictures |
| `hyphenation` | no | 0.56 | 0.41 | patterns for 34 languages; `addHyphenation` works without it |
| `segment-icu` | no | 0.36 | 0.32 | the words of Thai, Lao, Khmer and Burmese, and finer rules for line breaking |

For a smaller module, build one with the features that you need:

```bash
wasm-pack build crates/fop-wasm --release --target web --no-default-features --features woff
```

## Tests

```bash
cargo test -p fop-wasm                                         # native
wasm-pack test --release --headless --firefox crates/fop-wasm  # in a browser
```

`tests/package.rs` tests a finished package in Bun or Node.js, if there is one, and compares
its files with those of the library:

```bash
wasm-pack build crates/fop-wasm --release --target nodejs --out-dir pkg-node
cargo test -p fop-wasm --test package -- --nocapture
```

## License

Apache License, Version 2.0; see [LICENSE](https://github.com/cool-japan/fop/blob/master/LICENSE) and [NOTICE](https://github.com/cool-japan/fop/blob/master/crates/fop-wasm/NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
