# fop2: XSL-FO for Python

[![PyPI](https://img.shields.io/pypi/v/fop2.svg)](https://pypi.org/project/fop2/)
[![License](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](https://github.com/cool-japan/fop/blob/master/LICENSE)

Converts XSL-FO documents, or XML with an XSLT stylesheet, to PDF, PostScript, SVG,
PNG, JPEG and plain text. The package is called `fop2` on PyPI, and the module is
called `fop`.

These are the Python bindings of [COOLJAPAN FOP](https://github.com/cool-japan/fop),
an independent XSL-FO processor in Rust. It is not a product of the Apache
Software Foundation.

**Version 0.2.0 is in development; check the output before you use it.** What does
not work yet is in [LIMITATIONS.md](https://github.com/cool-japan/fop/blob/master/docs/LIMITATIONS.md).

## Installation

```bash
pip install fop2                 # the published version
```

or from the source, with Rust 1.89, Python 3.9 or later and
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
except fop.FopError as error:
    print("not converted:", error.line, error)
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

With `converter.verbose = True`, problems with the document are written to
`sys.stderr`.

### Engine: all formats and options

`Engine` has options for fonts, pictures and limits, and its methods those of the output.
It reads the fonts once, so use one engine for many documents; several threads can use it
at once.

```python
engine = fop.Engine(
    fonts=["Boxes.ttf"],                # or bytes
    allow=["pictures"],
    limits={"strict": True, "max_pages": 100},
    timeout=30,
    on_event=lambda event: print(event.line, event.message),
)
pdf = engine.convert(fo, base_url="pictures")
svg = engine.convert(fo, "svg").decode()
```

| Option of `Engine` | Meaning |
|---|---|
| `fonts=[...]` | paths of TrueType or OpenType files and collections, or their `bytes`. One that cannot be used raises `OptionError` |
| `font_dirs=[...]` | directories with fonts, searched recursively |
| `system_fonts=True` | whether to use the installed fonts. Those of the two options above come first. With `False`, PNG and JPEG need a font for all text, and raise a `FopError` with the code `"font-missing"` if there is none. If the configuration file has a section for fonts, that has to ask for them too, with `<auto-detect/>` |
| `config=None` | a [configuration file](https://github.com/cool-japan/fop/blob/master/crates/fop-cli/USAGE.md) of Apache FOP. Options in Python are stronger |
| `base_url=None` | what relative references in documents are relative to: a URI, a file or a directory |
| `allow=[...]` | files, and directories below which documents and stylesheets may read files. Without it, they can use `data:` URIs only. External entities of an XML document need it too: a `DocumentError` with the code `"external-entity"` names one that may not be read. So do those of a text that a stylesheet gives to `parse-xml()` |
| `resolver=None` | a function that gets a URI and a kind such as `"image"`, `"stylesheet"` or `"input-entity"` (a file that the XML document of a stylesheet brings in as an external entity or a DTD), and returns `bytes`, or `None` if it does not have the resource; then `allow` decides. For pictures in a database or on a server, which FOP itself never contacts |
| `catalogs=[...]` | XML catalogs for stylesheets and XML documents. The entities to which they lead are read by the same rules as what the stylesheet names |
| `hyphenation=None` | a dictionary of languages, such as `"de"`, and files with patterns. These files are read without `allow` |
| `limits=None` | a dictionary, see below |
| `timeout=None` | seconds for one conversion |
| `on_event=None` | a function that gets an `Event` for each problem, see below |
| `severities=None` | a dictionary of names of events, or their beginnings, and `"info"`, `"warning"`, `"error"` or `"fatal"` |
| `abort_on="fatal"` | events of this severity or above stop the conversion |
| `strict_validation=None` | whether to refuse documents with wrong nesting, unknown elements and properties, required properties that are missing, repeated ids, and references to page masters, regions and ids that do not exist |

| Method | Result |
|---|---|
| `convert(source, format="pdf", **options)` | `bytes`; SVG and text are in UTF-8. PNG and JPEG are possible for a document of one page |
| `convert_pages(source, format="png", **options)` | a list with the `bytes` of each page, for `"svg"`, `"png"` and `"jpeg"` |
| `write(source, output, format=None, **options)` | writes to a path, to an object with `write()`, or to a function that gets the number and the `bytes` of each page. Returns a `Result` |
| `convert_file(input, output, format=None, **options)` | `write()` with two paths. References are relative to the input file, but `allow` is still necessary |
| `check(source, **options)` | converts nothing and returns a list of events: what is ignored or wrong, also references to page masters, regions and ids that do not exist. A picture that does not exist is found only by a conversion |
| `font_families()` | the names of all fonts, except the standard ones |

The formats are `"pdf"`, `"ps"`, `"svg"`, `"png"`, `"jpeg"` and `"text"`. A source is a
`str`, `bytes` or another buffer with the document itself, a `pathlib.Path`, or a file object; a `str`
is never taken for a path, except by `convert_file`. A `Result` has `pages`, `bytes` (the
size), `files` and `events`. SVG, PNG and JPEG have a file for each page: `out.png`,
`out-page2.png` and so on. If the conversion fails, no file is written or changed.

```python
from pathlib import Path

result = engine.write(
    Path("invoice.xml"),
    Path("invoice.pdf"),
    stylesheet=Path("invoice.xsl"),
    parameters={"currency": " EUR"},
    title="Invoice",
    owner_password="secret",
    forbid=["modify", "copy"],
)
print(result.pages, "pages")
pictures = engine.convert_pages(fo, "png", resolution=150)
```

| Option of a conversion | Meaning |
|---|---|
| `base_url=None` | like that of `Engine`, for this document |
| `stylesheet=None` | an XSLT stylesheet, given like a source; the source is then any XML document |
| `parameters=None` | a dictionary with parameters of the stylesheet; values are `str`, `int` or `float` |
| `timeout=None` | like that of `Engine`, for this document |
| `cancel=None` | a `CancelToken` |
| `name=None` | the name of the document in messages |
| `resolution=None` | dots per inch of PNG and JPEG, 96 by default |
| `quality=None` | quality of JPEG from 1 to 100, 85 by default |
| `pdf_version=None` | `"1.4"`, `"1.5"`, `"1.6"` or `"1.7"` |
| `pdfa=None` | a profile, such as `"PDF/A-2b"` or `"2b"`: 1a, 1b, 2a, 2b, 2u, 3a, 3b, 3u |
| `pdf_ua=None` | `True` for PDF/UA-1 |
| `tagged=None` | `True` for tagged PDF |
| `transparent_images=None` | for PDF/A-1: `"refuse"`, or `"flatten"` onto white |
| `title=None` | title of the PDF. If the document has one in its own metadata, that wins, with an event; the same holds for the next three |
| `author=None` | author |
| `subject=None` | subject |
| `keywords=None` | keywords |
| `owner_password=None` | password that allows everything |
| `user_password=None` | password that is necessary to open the file |
| `encryption=None` | `"aes256"` (the default), `"aes128"` or `"rc4"` |
| `forbid=None` | what a reader without the owner password may not do: `"print"`, `"print-high-quality"`, `"copy"`, `"modify"`, `"annotate"`, `"fill-forms"`, `"accessibility"`, `"assemble"` |
| `compress=None` | `False` for PDF without compression |
| `threads=None` | 2 writes the pages in a second thread while the layout goes on, and more are the same; 0 does so if there are several processors |

A name that does not exist and a value of a wrong type raise `TypeError`. A value that is
not possible, or an option for another format, raises `OptionError`. `None` is the same as
no option.

### Limits

The limits are `max_input_bytes`, `max_nodes`, `max_depth` (200 at most), `max_pages`,
`max_areas`, `max_image_pixels`, `max_resource_bytes`, `max_output_bytes` and
`max_stylesheet_memory` (bytes for the strings and sequences of a stylesheet; the process can
need about four times as much for a moment). `None` removes one. `"strict": True` starts from low limits, for documents of strangers. The
values of both sets are in the
[guide of the command](https://github.com/cool-japan/fop/blob/master/crates/fop-cli/USAGE.md).
A limit that is exceeded raises `LimitError`, except `max_image_pixels` and
`max_resource_bytes`: a picture beyond them is left out, with an event.

### Events

An `Event` has `id`, such as `"resources.not-found"`, `severity`, `message`, `params`,
and `line` and `column`, which are `None` if the place is not known. They are in the
document, or in the stylesheet or configuration file that `file` names. If `on_event` returns
`False`, the conversion stops with `StoppedError`. An exception in one of your functions
stops it too, and reaches you.

Without `on_event`, events go to the logger `"fop"` of the module `logging`, which writes
warnings and errors to `sys.stderr` unless the program says otherwise. The record has the
object as `record.event`. It is not the module `warnings`, because that shows a message
once for each line of the *program*, so that the problems of a second document would
be lost.

```python
import logging

logging.getLogger("fop").setLevel(logging.ERROR)
```

### Errors

| Exception | Also a | When |
|---|---|---|
| `FopError` | `RuntimeError` | the base of all others; a document that cannot be laid out |
| `DocumentError` | | the document is not well-formed or not XSL-FO |
| `StylesheetError` | | the stylesheet has an error, or has ended the transformation |
| `ConformanceError` | | the document cannot conform to PDF/A or PDF/UA |
| `StoppedError` | | an event has stopped the conversion, also one of `strict_validation` |
| `LimitError` | `StoppedError` | a limit is exceeded |
| `TimeoutExceeded` | `StoppedError`, `TimeoutError` | the time is over |
| `CancelledError` | `StoppedError` | somebody has called `CancelToken.cancel()` |
| `OptionError` | `ValueError` | an option or the configuration file has a wrong value |
| `FileError` | `OSError` | a file cannot be read or written |

All have `kind`, `file`, `line`, `column` and `code`, which are `None` if there is nothing
to say. `code` is the name of an XSLT error, such as `"XTSE0010"`, the `id` of the event
that has stopped the conversion, or the name of the limit.

### Threads and cancelling

Python does not wait for a conversion: other threads run in the meantime. `on_event`,
`resolver` and streams are called in the thread that has started the conversion. Ctrl+C
ends it with `KeyboardInterrupt`, and any thread can end it with a token:

```python
import threading

token = fop.CancelToken()
timer = threading.Timer(60, token.cancel)
timer.start()
try:
    pdf = engine.convert(fo, cancel=token)
except fop.CancelledError:
    print("cancelled")
finally:
    timer.cancel()
```

## License

Apache License, Version 2.0; see [LICENSE](https://github.com/cool-japan/fop/blob/master/LICENSE) and [NOTICE](https://github.com/cool-japan/fop/blob/master/crates/fop-python/NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
