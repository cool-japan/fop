# FOP CLI - Apache FOP Command-Line Interface

[![Crates.io](https://img.shields.io/crates/v/fop-cli.svg)](https://crates.io/crates/fop-cli)
[![Documentation](https://docs.rs/fop-cli/badge.svg)](https://docs.rs/fop-cli)
[![License](https://img.shields.io/crates/l/fop-cli.svg)](../../LICENSE)

A high-performance command-line tool for converting XSL-FO documents to multiple output formats including PDF, SVG, PostScript, PNG, JPEG, and plain text.

Part of the [COOLJAPAN FOP](https://github.com/cool-japan/fop) ecosystem — a pure-Rust XSL-FO processor modelled on Apache FOP.

New in 0.1.3: AES-256 files open in other PDF readers, and encryption covers all strings and streams of the file; bookmarks, the document language, and XMP metadata are written to the PDF. Files that an earlier version encrypted should be encrypted again.

## Features

- **Fast conversion** — Rust-based implementation for optimal performance
- **Multiple output formats** — PDF, SVG, PostScript, PNG, JPEG, and plain text
- **Progress reporting** — One line with the time for each processing step
- **Statistics** — Detailed processing metrics and timing (text or JSON)
- **Validation** — Validate XSL-FO documents without generating output
- **PDF encryption** — RC4-128 or AES-256 with owner/user passwords and permission control
- **XSLT input** — `--xml` with `--xsl`; needs the program `xsltproc`
- **Option names from Apache FOP** — Long options take two dashes: `fop --fo in.fo --pdf out.pdf`. Some options are [accepted without effect](#options-without-effect)

## Installation

### From crates.io

```bash
cargo install fop-cli
```

### From Source

```bash
cargo install --path crates/fop-cli
```

### From Workspace

```bash
cargo build --release --package fop-cli
cp target/release/fop /usr/local/bin/
```

## Usage

### Basic Conversion

```bash
fop input.fo output.pdf
```

### Output to Different Formats

```bash
# PDF (default)
fop input.fo output.pdf

# SVG
fop input.fo output.svg

# PostScript
fop input.fo output.ps

# PNG
fop input.fo output.png

# JPEG
fop input.fo output.jpg

# Plain text
fop input.fo output.txt
```

### With Progress and Statistics

```bash
fop input.fo output.pdf --stats
```

### Validation Only

```bash
fop input.fo --validate-only
```

### Verbose Output

```bash
fop input.fo output.pdf --verbose
```

### Images and Fonts

PNG and JPEG images are supported; transparent parts of a PNG are drawn on white. The path in `fo:external-graphic` is relative to the current directory, not to the XSL-FO file. An image that is missing or has another format is left out with a warning, and takes only the room that the document gives it.

The PDF text is set in Helvetica; other characters than those of Western European languages are printed as `?`. Fonts can only be embedded through the Rust API.

### PDF Metadata

Title, author, and subject come from an XMP packet in the document, after `fo:layout-master-set`. The `x:xmpmeta` element is required:

```xml
<fo:declarations>
  <x:xmpmeta xmlns:x="adobe:ns:meta/">
    <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
      <rdf:Description rdf:about="" xmlns:dc="http://purl.org/dc/elements/1.1/">
        <dc:title>My Document</dc:title>
        <dc:creator>John Doe</dc:creator>
        <dc:description>Technical Report</dc:description>
      </rdf:Description>
    </rdf:RDF>
  </x:xmpmeta>
</fo:declarations>
```

### PDF Encryption

```bash
# Set owner and user passwords, encrypt with AES-256
fop input.fo output.pdf \
    --encryption aes256 \
    -o "owner-secret" \
    -u "user-secret"

# Restrict permissions
fop input.fo output.pdf \
    -o "owner-secret" \
    --noprint \
    --nocopy \
    --noedit \
    --noannotations
```

A password or a permission option turns encryption on. The default is RC4-128, for old readers; it does not protect against an attacker. Without `-o` the owner password is random.

### Advanced Options

```bash
# Render the pages in threads, then read the PDF back and render its pages
fop input.fo output.pdf \
    --jobs 4 \
    --render-verify
```

## Command-Line Options

### Input/Output

- `<INPUT>` — Input XSL-FO file, or `-` for standard input
- `[OUTPUT]` — Output file (optional with `--validate-only`); the extension selects the format, any other extension gives a PDF
- `-f, --fo <FILE>` — Input XSL-FO file, instead of `<INPUT>`
- `--xml <FILE>`, `--xsl <FILE>` — XML input and the XSLT stylesheet that turns it into XSL-FO
- `--param <NAME> <VALUE>` — XSLT parameter
- `--pdf`, `--svg`, `--ps`, `--png`, `--jpeg`, `--txt` `<FILE>` — Output file in this format
- `--dpi <DPI>` — Resolution of PNG and JPEG output [default: 96]
- `--jpeg-quality <QUALITY>` — JPEG quality [default: 85]

SVG output draws all pages on top of each other, so it suits documents with one page. PNG and JPEG show backgrounds, borders, and images, but no text. A document with several pages gives `output-page1.png`, `output-page2.png`, … and the first page as `output.png`.

With `-` as `[OUTPUT]` the PDF goes to standard output, and the status lines go to standard error.

### Processing Options

- `-v, --verbose` — Enable debug log lines
- `--stats` — Show detailed statistics after conversion
- `--validate-only` — Only check that the XSL-FO document can be parsed
- `-q, --quiet`, `--no-progress` — Print plain status lines, on standard error, without the banner and the summary

### PDF Options

- `--pdfa` — Write the PDF/A-1b identification and an sRGB output intent; not together with encryption. The text font is not embedded, which PDF/A requires
- `--pdfua` — Not implemented; returns an error

### Encryption Options

- `--encryption <ALGORITHM>` — `rc4` or `aes256` [default: rc4]
- `-o, --owner-password <PASSWORD>` — Set PDF owner password (full access)
- `-u, --user-password <PASSWORD>` — Set PDF user password (restricted access)
- `--noprint` — Disallow printing
- `--nocopy` — Disallow copying content
- `--noedit` — Disallow editing
- `--noannotations` — Disallow adding annotations

### Performance

- `-j, --jobs <N>` — With 2 or more, render each page of a PDF in its own thread

### Validation

- `--render-verify` — Read the PDF back with `fop-pdf-renderer` and render its pages; exit code 1 if that fails
- `--validate` — Check the structure of the PDF
- `--strict` — With `--validate`: treat warnings as errors

### Output Format

- `--output-format <FORMAT>` — Format of `--stats` and `--validate` results (text, json) [default: text]

### Options Without Effect

These options are accepted, some for compatibility with Apache FOP, but do not change the result: `--title`, `--author`, `--subject`, `--keywords`, `--compress`, `--pdf-version`, `--images-dir`, `--font-dir`, `--max-memory`, `--fail-fast`, `-c/--config`, `--noconfig`, `-r/--relaxed`, `--catalog`, `-a/--accessibility`, `--cache`, `--flush`, `--conserve`.

`--at <MIME>` and `--pcl <FILE>` always write a PDF.

## Examples

### Basic Document Conversion

```bash
# Simple conversion
fop document.fo document.pdf

# With progress and stats
fop document.fo document.pdf --stats
```

### Large Document Processing

```bash
# Show statistics
fop large-report.fo large-report.pdf --stats

# Render the pages in threads
fop large-report.fo large-report.pdf -j 8
```

### Validation Workflow

```bash
# Check that the document can be parsed
fop document.fo --validate-only

# If valid, generate PDF
fop document.fo document.pdf
```

### Scripting Integration

```bash
# JSON statistics; with --quiet nothing else is on standard output
fop document.fo document.pdf --quiet --stats --output-format json > stats.json

# Exit code indicates success (0) or failure (non-zero)
if fop document.fo document.pdf --quiet; then
    echo "Success"
else
    echo "Failed"
fi
```

### Production Deployment

```bash
# Encrypted PDF that is checked before its encryption
fop report.fo report.pdf \
    --render-verify \
    --encryption aes256 \
    -o "owner-secret" \
    -u "reader-pass" \
    --noprint --nocopy
```

### Multi-Format Output

```bash
# Generate multiple formats from the same source
fop document.fo document.pdf
fop document.fo document.svg
fop document.fo document.ps
fop document.fo document.txt
```

## Output

### Progress Output

```
Apache FOP
Rust Implementation

✓ Read input file: document.fo (5ms)
✓ Parsed FO tree (1243 nodes) (245ms)
✓ Layout complete (3456 areas) (1.2s)
✓ PDF rendered (42 pages) (890ms)
✓ Saved to document.pdf (15ms)

✓ Success!

  Input:   document.fo
  Output:  document.pdf
  Size:    234.5 KB → 1.2 MB
  Pages:   42
  Time:    2.35s
```

### Statistics Output (Text)

```
Processing Statistics:

  ⚙️ Parsing:      245ms
  ⚙️ Layout:       1.20s
  ⚙️ Rendering:    890ms
  ✨Total:        2.35s

  •FO Nodes:     1243
  •Areas:        3456
  📄Pages:        42

  Input size:    234.5 KB
  Output size:   1.2 MB
  Size ratio:    5.12x

  Throughput:    17.87 pages/sec
```

### Statistics Output (JSON)

```json
{
  "parsing": {
    "duration_ms": 245,
    "nodes": 1243
  },
  "layout": {
    "duration_ms": 1200,
    "areas": 3456
  },
  "rendering": {
    "duration_ms": 890,
    "pages": 42
  },
  "total": {
    "duration_ms": 2350,
    "input_bytes": 240128,
    "output_bytes": 1258291,
    "warnings": 0,
    "errors": 0
  }
}
```

## Performance Tips

### For Large Documents

1. **Use threads**: `-j 2` or more renders each page in its own thread
2. **Less output**: `--quiet`

### For Batch Processing

```bash
#!/bin/bash
for fo_file in *.fo; do
    pdf_file="${fo_file%.fo}.pdf"
    fop "$fo_file" "$pdf_file" --quiet
done
```

### For CI/CD Pipelines

```yaml
# Example GitHub Actions workflow
- name: Generate PDF
  run: |
    fop document.fo document.pdf \
      --quiet \
      --stats \
      --output-format json | sed -n '/^{/,$p' > stats.json
```

## Error Handling

The CLI returns different exit codes:

- `0` — Success
- `1` — Error (parsing, layout, rendering, or I/O)
- `2` — Unknown or incomplete command-line option

Errors are printed to stderr with detailed context:

```
[ERROR fop] Error: Failed to parse XSL-FO document

Caused by:
  0: Invalid element: Unknown FO element: invalid-element
```

## Logging

Set `RUST_LOG` environment variable for fine-grained control:

```bash
# Debug all FOP modules
RUST_LOG=debug fop document.fo document.pdf

# Only show errors
RUST_LOG=error fop document.fo document.pdf

# Module-specific logging
RUST_LOG=fop_core=debug,fop_layout=info fop document.fo document.pdf
```

## Building

```bash
# Debug build
cargo build --package fop-cli

# Release build (optimized)
cargo build --release --package fop-cli

# Run tests
cargo test --package fop-cli

# Run clippy
cargo clippy --package fop-cli -- -D warnings
```

## Dependencies

| Crate | Version | Purpose |
|-------|---------|---------|
| `fop-core` | workspace | FO tree parsing and processing |
| `fop-layout` | workspace | Page layout engine |
| `fop-render` | workspace | Multi-format rendering |
| `fop-types` | workspace | Shared types and data structures |
| `fop-pdf-renderer` | workspace | PDF reader for `--render-verify` |
| `clap` | 4.6 | Command-line argument parsing |
| `anyhow` | 1.0 | Error handling |
| `thiserror` | 2.0 | Error types |
| `indicatif` | 0.18 | Progress display |
| `console` | 0.16 | Terminal styling |
| `humantime` | 2.4 | Human-readable durations |
| `bytesize` | 2.9 | Human-readable byte sizes |
| `serde_json` | 1.0 | JSON statistics output |
| `env_logger` | 0.11 | Logging backend |
| `log` | 0.4 | Logging facade |

## Related Crates

| Crate | Description |
|-------|-------------|
| [`fop-core`](https://crates.io/crates/fop-core) | XSL-FO tree parsing |
| [`fop-layout`](https://crates.io/crates/fop-layout) | Page layout and area tree generation |
| [`fop-render`](https://crates.io/crates/fop-render) | Multi-format rendering (PDF, SVG, PS, PNG, JPEG, Text) |
| [`fop-types`](https://crates.io/crates/fop-types) | Core types (lengths, colors, geometry, font metrics) |
| [`fop-pdf-renderer`](https://crates.io/crates/fop-pdf-renderer) | PDF reader: page images and text extraction |
| [`fop-wasm`](https://www.npmjs.com/package/@cooljapan/fop) | WebAssembly bindings (npm package `@cooljapan/fop`) |
| [`fop-python`](https://pypi.org/project/fop2/) | Python bindings (PyPI package `fop2`) |

## See Also

- [FOP Repository](https://github.com/cool-japan/fop) — Main project repository
- [FOP Core](../fop-core/README.md) — FO tree parsing
- [FOP Layout](../fop-layout/README.md) — Layout engine
- [FOP Render](../fop-render/README.md) — Multi-format rendering
- [FOP Types](../fop-types/README.md) — Shared types
- [FOP PDF Renderer](../fop-pdf-renderer/README.md) — PDF reader and rasterizer
- [CLI Usage Guide](USAGE.md) — Detailed usage documentation

## License

Apache License 2.0

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)

Licensed under the Apache License, Version 2.0 (the "License");
you may not use this file except in compliance with the License.
You may obtain a copy of the License at

<http://www.apache.org/licenses/LICENSE-2.0>

Unless required by applicable law or agreed to in writing, software
distributed under the License is distributed on an "AS IS" BASIS,
WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
See the License for the specific language governing permissions and
limitations under the License.
