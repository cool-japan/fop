# fop2: XSL-FO for Python

[![PyPI](https://img.shields.io/pypi/v/fop2.svg)](https://pypi.org/project/fop2/)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](https://github.com/cool-japan/fop/blob/master/LICENSE)

Converts XSL-FO documents to PDF, SVG and plain text. The package is called
`fop2` on PyPI, and the module is called `fop`.

These are the Python bindings of [COOLJAPAN FOP](https://github.com/cool-japan/fop),
an independent XSL-FO processor in Rust. It is not a product of the Apache
Software Foundation.

**Version 0.2.0 is in development and not ready for real documents.** What does
not work yet is in [LIMITATIONS.md](https://github.com/cool-japan/fop/blob/master/docs/LIMITATIONS.md). In addition, these
bindings write no bookmarks, document language or XMP metadata, and have no way
to pass fonts, images, a title or other options. The `fop` command can do more.

## Installation

```bash
pip install fop2                 # the published version
```

or from the source, with Rust 1.89, Python 3.8 or later and
[maturin](https://www.maturin.rs/), in a virtual environment:

```bash
cd crates/fop-python
maturin develop --release
```

## Usage

```python
import fop

fo = """<?xml version="1.0"?>
<fo:root xmlns:fo="http://www.w3.org/1999/XSL/Format">
  <fo:layout-master-set>
    <fo:simple-page-master master-name="A4" page-width="210mm" page-height="297mm"
                           margin="20mm">
      <fo:region-body/>
    </fo:simple-page-master>
  </fo:layout-master-set>
  <fo:page-sequence master-reference="A4">
    <fo:flow flow-name="xsl-region-body">
      <fo:block font-size="18pt">Hello</fo:block>
    </fo:flow>
  </fo:page-sequence>
</fo:root>"""

try:
    pdf = fop.convert_to_pdf(fo)
except RuntimeError as error:
    print("not converted:", error)
else:
    with open("output.pdf", "wb") as file:
        file.write(pdf)
```

| Function | Result |
|---|---|
| `convert_to_pdf(fo)` | `bytes` |
| `convert_to_svg(fo)` | `str`; the pages of a longer document are drawn over each other |
| `version()` | `str` |

`FopConverter()` has the same methods, and:

| Method | Result |
|---|---|
| `convert_to_text(fo)` | `str` |
| `convert_file(input, output)` | writes a file; the extension `.svg` or `.txt` selects the format, and anything else is PDF |
| `validate(fo)` | `(valid, nodes, error)`; tells whether the document can be read, not whether it follows the Recommendation |

A document that cannot be converted raises `RuntimeError`, and a file that cannot
be read or written `IOError`. The property `verbose` has no effect yet.

`convert_file` reads UTF-8 only.

## License

Apache License, Version 2.0; see [LICENSE](https://github.com/cool-japan/fop/blob/master/LICENSE) and [NOTICE](https://github.com/cool-japan/fop/blob/master/crates/fop-python/NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
