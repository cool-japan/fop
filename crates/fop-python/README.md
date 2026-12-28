# fop2: XSL-FO for Python

[![PyPI](https://img.shields.io/pypi/v/fop2.svg)](https://pypi.org/project/fop2/)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](https://github.com/cool-japan/fop/blob/master/LICENSE)

Converts XSL-FO documents to PDF, SVG and plain text. The package is called
`fop2` on PyPI, and the module is called `fop`.

These are the Python bindings of [COOLJAPAN FOP](https://github.com/cool-japan/fop),
an independent XSL-FO processor in Rust. It is not a product of the Apache
Software Foundation.

**Version 0.2.0 is in development and not ready for real documents.** What does
not work yet is in [LIMITATIONS.md](https://github.com/cool-japan/fop/blob/master/docs/LIMITATIONS.md). In particular,
pictures are loaded and checked, but not shown. These bindings have no options for
PNG, JPEG and PostScript output, encryption, PDF/A or a title; the `fop` command has.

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
| `convert_to_svg(fo)` | `str`; the pages of a longer document are below each other |
| `version()` | `str` |

These functions use the fonts of the system, and a document cannot load files.
`FopConverter()` has the same methods, and:

| Method | Result |
|---|---|
| `convert_to_text(fo)` | `str` |
| `convert_file(input, output)` | writes a file; the extension `.svg` or `.txt` selects the format, and anything else is PDF |
| `validate(fo)` | `(valid, nodes, error)`; tells whether the document can be read, not whether it follows the Recommendation |

A document that cannot be converted raises `RuntimeError`, and a file that cannot
be read or written `IOError`. With `converter.verbose = True`, problems with the
document are written to `sys.stderr`.

### Fonts, pictures and limits

`Engine` has options. It reads the fonts once, so use one engine for many documents;
several threads can use it at once.

```python
engine = fop.Engine(
    fonts=["Boxes.ttf"],                # or bytes
    allow=["pictures"],
    limits={"strict": True, "max_pages": 100},
    timeout=30,
    on_event=lambda event: print(event["line"], event["message"]),
)
pdf = engine.convert(fo, base_url="pictures")
svg = engine.convert(fo, "svg").decode()
```

| Option | Meaning |
|---|---|
| `fonts=[...]` | paths of TrueType or OpenType files and collections, or their `bytes`. One that cannot be used raises `ValueError` |
| `font_dirs=[...]` | directories with fonts, searched recursively |
| `system_fonts=True` | whether to use the installed fonts. Those of the two options above come first |
| `base_url=None` | what relative references in documents are relative to: a URI, a file or a directory |
| `allow=[...]` | files, and directories below which documents may read files. Without it, a document can use `data:` URIs only |
| `resolver=None` | a function that gets a URI and `"image"`, and returns `bytes`, or `None` if it does not have the resource; then `allow` decides. For pictures in a database or on a server, which FOP itself never contacts |
| `limits=None` | a dictionary, see below |
| `timeout=None` | seconds for one conversion |
| `on_event=None` | a function that gets a dictionary for each problem, see below |

| Method | Result |
|---|---|
| `convert(fo, format="pdf", *, base_url=None)` | `bytes`; the format is `"pdf"`, `"svg"` or `"text"`, and the last two are in UTF-8. `fo` is a `str`, or `bytes` in the encoding that the document declares |
| `convert_file(input, output)` | as above; references are relative to the input file, but `allow` is still necessary |
| `font_families()` | the names of all fonts, except the standard ones |

The limits are `max_input_bytes`, `max_nodes`, `max_depth` (200 at most), `max_pages`,
`max_areas`, `max_image_pixels`, `max_resource_bytes` and `max_output_bytes`. `None`
removes one. `"strict": True` starts from low limits, for documents of strangers. The
values of both sets are in the
[guide of the command](https://github.com/cool-japan/fop/blob/master/crates/fop-cli/USAGE.md).
A limit or the time that is exceeded raises `RuntimeError`, except `max_image_pixels`
and `max_resource_bytes`: a picture beyond them is left out, with an event.

An event has `id`, such as `"resources.not-found"`, `severity` (`"info"`, `"warning"`,
`"error"` or `"fatal"`), `message`, `params`, and `line` and `column`, which are `None`
if the place is not known. If the function returns `False`, the conversion stops with
`RuntimeError`. An exception in one of your functions stops it too, and reaches you.

## License

Apache License, Version 2.0; see [LICENSE](https://github.com/cool-japan/fop/blob/master/LICENSE) and [NOTICE](https://github.com/cool-japan/fop/blob/master/crates/fop-python/NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
