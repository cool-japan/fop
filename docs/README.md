# Documentation

- [LIMITATIONS.md](LIMITATIONS.md): what does not work yet, the results of the acceptance
  corpus, and what every formatting object and property does
- [I18N_CAPABILITIES.md](I18N_CAPABILITIES.md): languages, scripts and fonts
- [USAGE.md](../crates/fop-cli/USAGE.md): the `fop` command
- [README.md](../README.md): overview, with the list of crates and examples
- [Acceptance corpus](../tests/corpus/README.md): how output is tested
- [CHANGELOG.md](../CHANGELOG.md) and [TODO.md](../TODO.md)
- on this page: [Moving from Apache FOP](#moving-from-apache-fop) and
  [FOP as a service](#fop-as-a-service)

`cargo doc --workspace --no-deps --open` builds the documentation of the
programming interface.

Every statement here about a capability must be backed by a test or by a
conversion with the `fop` command. If a change removes a limit, change
LIMITATIONS.md in the same commit.

## Moving from Apache FOP

What this guide says about Apache FOP comes from its documentation and its source code, as
of version 2.11. **Apache FOP was not run for it**, so no statement about a difference in the
output is the result of a comparison. What it says about this program was tried.

1. Convert your documents with both programs, with the same fonts. Name the fonts in
   `fop.xconf`, or give them with `--font-dir`, because the choice of fonts makes the
   greatest difference.
2. Read all warnings. `--abort-on warning` makes a failure of each, and
   `strict-configuration` does that for the configuration file.
3. Look at the pages. If they are not alike, the [table below](#differences-of-the-output)
   may say why.

```bash
fop -c fop.xconf -fo input.fo -pdf output.pdf
fop input.fo output.pdf --font-dir fonts --no-system-fonts --abort-on warning
```

### Command

| Option of Apache FOP | Here |
|---|---|
| `-fo`, `-xml`, `-xsl`, `-param`, `-foout` | the same. Apache FOP gives each stylesheet the parameters `fop-output-format` and `fop-version`; here they have to be given: `-param fop-output-format application/pdf` |
| `-pdf`, `-ps`, `-svg`, `-png`, `-txt` | the same |
| `-out MIME FILE` | the same, for PDF, PostScript, SVG, PNG, JPEG and text; `-out list` is not available |
| `-pdfa1b FILE` | the same |
| `-pdfprofile PROFILE` | `PDF/A-1a` to `PDF/A-3u` and `PDF/UA-1`; no PDF/X and PDF/VT |
| `-c FILE`, `-r`, `-dpi N`, `-a`, `-q` | the same |
| `-d` | more messages; no longer has an effect in Apache FOP |
| `-v` | alone the version, otherwise more messages |
| `-version` | the same |
| `-xml FILE`, `-xsl FILE`, `-param NAME VALUE` | the same, except that external entities of the XML document are read only with `--allow` or a catalog, see [below](#documents-in-several-files) |
| `-catalog` | the same, with the variable `XML_CATALOG_FILES`; `--catalog=FILE` names a file |
| `-o`, `-u`, `-noprint`, `-nocopy`, `-noedit`, `-noannotations`, `-nofillinforms`, `-noaccesscontent`, `-noassembledoc`, `-noprinthq` | the same. The method is AES-256, unless `encryption-length` in the configuration file or `--encryption` asks for another one |
| `-afp`, `-pcl`, `-tiff`, `-rtf`, `-mif` | not available. For printers, PostScript or PDF; for TIFF, convert the PNG files |
| `-awt`, `-print`, `-copies` | not available: write a PDF file and print that |
| `-at`, `-atin`, `-if`, `-ifin`, `-s` | not available: there are no intermediate files. `--stats --output-format json` has the number of pages |
| `-imagein` | not available: put the picture into a document |
| `-cache`, `-flush`, `-conserve` | not available and not needed: there is no font cache, and pages are written as they are finished |
| `-x`, `--dump-config` | not available: `-c` reports what has no effect |
| `-l LANG`, `-nocs` | not available: messages are in English, and complex scripts are always set |

What is not available ends the program with exit code 2 and is never ignored. Other
differences: if a run fails, an older output file stays as it was, and a missing picture
gives the exit code 0 unless there is `--abort-on error`. The
[guide to the command](../crates/fop-cli/USAGE.md) has the details, the exit codes and the
options that Apache FOP does not have.

### Configuration file

`-c fop.xconf` reads the same file. Each entry that has no effect gives a message with its
line, `config.no-effect` or `config.unknown`.

| Element | Here |
|---|---|
| `base`, `font-base`, `hyphenation-base` | the same |
| `hyphenation-pattern` | the same for `.xml` and TeX files; not the compiled `.hyp` files |
| `source-resolution`, `target-resolution` | the same; the default of the second is 96 for images, and does not matter for other formats |
| `strict-configuration`, `strict-validation` | the same, but **off** by default |
| `default-page-settings` | the same. Without it, a page has the size of A4 |
| `break-indent-inheritance`, `complex-scripts`, `prefer-renderer`, `table-border-overpaint`, `simple-line-breaking`, `skip-page-position-only-allowed` and the `legacy-` elements, `use-parent-ipd-image-scaling`, `base14-kerning`, `locale` | no effect; the document is set as the Recommendation says |
| `use-cache`, `cache-file`, `image-cache`, `image-loading` | no effect |
| `accessibility` | the same; `keep-empty-tags` and `static-region-per-page` have no effect |
| `fonts` / `substitutions` | families only, no style and weight |
| `fonts` / `referenced-fonts` | no effect: all fonts are embedded, except the 14 standard ones |
| `renderer` / `fonts` / `font` | `embed-url`, `sub-font`, `font-triplet`. TrueType, OpenType and collections; **no Type 1 fonts** (`.pfb`). `metrics-url`, `kerning`, `advanced`, `simulate-style`, `embedding-mode`, `encoding-mode`, `embed-as-type1` and `svg` have no effect |
| `renderer` / `fonts` / `directory`, `auto-detect` | the same |
| PDF: `filterList` | `flate` or `null` |
| PDF: `version`, `pdf-a-mode`, `pdf-ua-mode` | 1.4 to 1.7; the profiles of `-pdfprofile` |
| PDF: `encryption-params` | the same, with an `encryption-length` of 128 or 256 (a shorter one becomes 128); the metadata is always encrypted |
| PDF: `output-profile`, `disable-srgb-colorspace`, `use-object-streams`, `linearization`, `merge-fonts`, `merge-form-fields`, `form-xobject`, `pdf-x-mode`, `pdf-vt-mode`, `force-uri-basic-link`, `sign-params` | no effect; files are not signed |
| PostScript: `auto-rotate-landscape`, `language-level`, `optimize-resources`, `safe-set-page-device`, `dsc-compliant`, `rendering`, `jpeg-compression`, `compress-streams`, `acrobat-downsample` | no effect: always level 3, with the comments of the document structure |
| Images: `transparent-page-background`, `background-color`, `anti-aliasing`, `color-mode`, `rendering` | no effect: RGB on white, with smooth edges |

### Programs

The library `fop` is for programs in Rust, and there are packages for
[Python](../crates/fop-python/README.md) and [WebAssembly](../crates/fop-wasm/README.md); all
three have the options of the command for converting, except that WebAssembly has no XML catalogs.
For Java there is nothing but the command.
The example [embedding](../examples/embedding.rs) has the Rust side as one program.

| Java | Rust | Python | WebAssembly |
|---|---|---|---|
| `FopFactory`, one for the program | `Context`, whose clones share its fonts | `Engine` | `FopProcessor` |
| `FopFactoryBuilder.setConfiguration`, `fop.xconf` | `Context::with_configuration_file` | `config` | `setConfiguration` |
| fonts of the configuration | the same, or `with_font_file`, `with_font_directory`, `with_system_fonts` | the same, or `fonts`, `font_dirs`, `system_fonts` | the same with `addResource`, or `addFont` |
| `ResourceResolver` for `FopFactory` | `with_access`, or `with_resolver` with a `ResourceResolver`; `fop-resources` has some | `allow`, `resolver` | `addResource` |
| base URI | `Context::with_base`, `Input::with_base` | `base_url` | `setBaseUri` |
| `FOUserAgent`, one for each document | options of the `Output`, and a clone of the `Context` | arguments of `convert` | options of `convert` |
| `getEventBroadcaster().addEventListener` | `with_event_receiver`, or `events` of the `Report` | `on_event`, or `events` of the `Result` | `onEvent`, or `events` of `process` |
| a listener that changes the severity of an event | `with_severity`, `with_abort_on` | `severities`, `abort_on` | `setSeverities`, `setAbortOn` |
| `setTitle`, `setAuthor`, `setSubject`, `setKeywords` | `PdfOptions::information` | `title`, `author`, `subject`, `keywords` | the same |
| `setCreationDate` | `PdfOptions::produced_at` | `SOURCE_DATE_EPOCH` | `creationDate` |
| `setCreator`, `setProducer` | in the document (`pdf:info` or XMP) | in the document | in the document |
| `setAccessibility`, `setPdfUAEnabled` | `PdfOptions::is_tagged`, `is_ua` | `tagged`, `pdf_ua` | `tagged`, `pdfUa` |
| `getRendererOptions`: encryption, PDF/A | `PdfOptions::encryption`, `pdfa` | `owner_password`, `user_password`, `encryption`, `forbid`, `pdfa` | `ownerPassword`, `userPassword`, `encryption`, `forbid`, `pdfa` |
| `setTargetResolution` | `PngOptions`, `JpegOptions` | `resolution` | `resolution` |
| `setConserveMemoryPolicy` | not needed | not needed | not needed |
| `newFop(MIME, agent, stream)` and `getDefaultHandler` | `process`, or the steps of a `Job` | `convert`, `convert_pages`, `write` | `convert`, `process` |
| `Transformer` with a `SAXResult` | `Input::with_stylesheet` | `stylesheet`, `parameters` | `stylesheet`, `parameters` |
| `Fop.getResults` with the number of pages | `Report::pages` | `pages` of the `Result` of `write` | `pages` of `process` |
| limits and stopping a job (Java has none) | `with_limits`, `with_timeout`, `with_cancel_token` | `limits`, `timeout`, `cancel` | `setLimits`, `setTimeout`; a function of `onEvent` that returns `false` |

A `Context`, or an `Engine` in Python, can be used by several threads at once, unlike the
objects for one document. The names of the events are others; `fop_context::apache_key` gives
the key of Apache FOP for those that have a counterpart. Extensions in Java (element mappings,
renderers, image loaders, `FOEventHandler`) have none: in Rust, a `PageSink` of `fop-layout`
gets the finished pages.

What programs do most, XML with a stylesheet to a PDF file, is this in Python:

```python
from pathlib import Path

import fop

engine = fop.Engine(config="fop.xconf", allow=["."], timeout=30)  # one for the program
try:
    result = engine.write(
        Path("data.xml"), Path("output.pdf"), stylesheet=Path("style.xsl"), title="Invoice"
    )
except fop.FopError as error:
    print("not converted:", error.kind, error.file, error.line, error)
else:
    print(result.pages, "page(s)")
```

and in JavaScript, where the program loads the files:

```javascript
const processor = new FopProcessor();
processor.addResource('style.xsl', styleXsl);
const { files, pages, events } = processor.process(dataXml, {
  stylesheet: 'style.xsl',
  title: 'Invoice',
});
```

### Extensions

| Element or attribute | Here |
|---|---|
| `fox:destination`, `fox:alt-text`, `fox:abbreviation`, `fox:header` | the same |
| `fox:border-radius`, `fox:border-before-start-radius` and so on | the same, if the borders at the corner are alike; the older names such as `fox:border-before-radius-start` are not known |
| `fox:external-document` | not available: join the files with another program |
| `fox:orphan-content-limit`, `fox:widow-content-limit` | not available: `keep-together`, or `keep-with-next` on the first rows |
| `fox:transform` | not available: `reference-orientation` for right angles |
| `fox:scale`, `fox:bleed`, `fox:crop-offset`, `fox:crop-box` | not available |
| `fox:layer`, `fox:auto-toggle`, `fox:internal-destination` | not available |
| `fox:block-progression-unit`, `fox:disable-column-balancing`, `fox:background-image-width`, `fox:background-image-height`, `fox:rule-style` | not available |
| `fox:outline`, `fox:label` | not available: `fo:bookmark-tree` |
| `pdf:embedded-file`, `pdf:info`, `pdf:catalog` | the same, with the entries that [USAGE.md](../crates/fop-cli/USAGE.md#what-a-document-can-say-about-its-pdf-file) names |
| `pdf:page`, `pdf:javascript`, actions, layers | not available |
| `ps:` and `afp:` elements | not available |
| `x:xmpmeta` or `rdf:RDF` in `fo:declarations` | the metadata of the PDF file; the title and the like are its document information too. Metadata with another root element are left out (warning `render.metadata-left-out`), except for the title, author, subject, keywords and language in them |

What is not available gives a warning (`fo.unsupported-extension-attribute` or
`fo.unsupported-extension-element`), and the rest of the document is converted.

### Differences of the output

| Difference | Reason | Coming closer |
|---|---|---|
| Other letters, or letters in place of `#` | A word with characters that its font does not have is set in another one, of the same kind (with or without serifs, or typewriter) if there is one. The fonts of the system are used without `auto-detect` | `--no-system-fonts`, or a `fonts` element in `fop.xconf`; PNG and JPEG then need a font file for all text |
| Lines end at other words | Both programs choose the breaks for a whole paragraph, but may weigh them differently | the same font files; a fixed break where it matters |
| Words are divided, or in other places | Patterns for 34 languages are a part of this program; Apache FOP needs a file with patterns | `hyphenate="false"`, or the same patterns with `hyphenation-pattern` |
| A long word goes on in the next line | It is broken with the warning `layout.word-broken` and not set beyond the margin | `hyphenate="true"`, a soft hyphen (U+00AD) or a zero-width space (U+200B) |
| Columns of tables have other widths | `table-layout="auto"`, the initial value, is implemented here and depends on the content; Apache FOP does not support it | `table-layout="fixed"` and `column-width` |
| The columns of the last page are not balanced | Only those before a block with `span="all"` are | an empty block with `span="all"` at the end |
| `text-align="left"` is at the right in `rl-tb` | `left` is `start`, and `right` is `end` (XSL-FO 1.1, 7.16.9) | `end` |
| Pages break in other places | It follows from the lines. Spaces, keeps, widows and orphans follow the Recommendation | `break-before`, stronger keeps |
| Warnings where there was an error | `strict-validation` is off | turn it on in `fop.xconf` |
| A page without a size is a little different | 210 mm by 297 mm, not 8.26 in by 11 in | `default-page-settings` |
| Text from PostScript looks coarser on printers with a low resolution | Fonts of files are written as outlines (type 3) without hints | print the PDF file |

A line is 1.2 times as high as its font size with `line-height="normal"`, as in Apache FOP.

### Documents in several files

A DocBook book is often one file that names its chapters as external entities:

```xml
<!DOCTYPE book PUBLIC "-//OASIS//DTD DocBook XML V4.5//EN"
  "http://www.oasis-open.org/docbook/xml/4.5/docbookx.dtd" [
  <!ENTITY chapter1 SYSTEM "chapters/one.xml">
]>
<book>&chapter1;</book>
```

Apache FOP reads every file that a document names in this way. Here that needs a permission,
because such a document can bring any file of the computer into the output:

```bash
fop -xml book.xml -xsl style.xsl -pdf book.pdf --allow chapters
```

- An entity that may not be read is an **error** with its name and its place (exit code 1), and there is no
  output: a book without a chapter is worse than none.
- A document type definition that may not be read is a **warning** (`xslt.dtd-not-read`), and the
  document is converted without it. Attributes with default values are then missing, and an
  entity that it declares, such as `&nbsp;`, is an error. `--catalog=FILE`
  or `-catalog` leads to a copy of the definition, and needs no `--allow`.
- `--allow` counts for everything that is read then, also for pictures and for the files that the
  stylesheet imports, so name their directories as well. The document, the stylesheet and the
  catalogs of the command line need none.
- Entities whose text is in the document itself always work.
- A text that the stylesheet parses with `parse-xml()`, or runs with `transform()`, can name files in
  the same way, and needs the same permission.
- `xi:include` has no effect, and the warning `xslt.xinclude-not-read` says so. Resolve it
  before, for example with `xmllint --xinclude`.

### What is missing

Whoever needs one of these should stay with Apache FOP for now: AFP, PCL, RTF and TIFF
output; the intermediate format and the area tree; printing; Type 1 fonts; PDF/X and PDF/VT; signatures;
pictures in EPS, WMF, EMF and PDF; pages of other PDF files; the extensions that are marked above;
extensions in Java; and loading over the network. [LIMITATIONS.md](LIMITATIONS.md) has the
rest, with vertical text, several flows and change bars.

## FOP as a service

A service starts the `fop` command for each document, or has a `Context` of the library (an
`Engine` in Python) in its own process.
A process for each document costs little (see the [figures](#memory-and-time)), and limits of
the operating system can hold it, which matters for stylesheets of strangers.

### Documents of strangers

```bash
fop input.fo output.pdf --strict-limits --timeout 30 --allow pictures --no-system-fonts --font-dir fonts
```

- **Files**: without `--allow`, a document can show every picture that the process can read.
  With it, it reads only what is below the directories named; symbolic links cannot leave
  them. External entities in an XSL-FO document are never read. Those of an XML
  document (`-xml`) are an error, unless `--allow` or a catalog lets them be read: do not allow
  a directory with files that the author of the document must not see. In the libraries nothing
  may be read unless the program allows it.
- **Stylesheets that load what the data says**: `document()`, `doc()` and `unparsed-text()` belong
  to the stylesheet. If yours calls them with an address out of the data, such as
  `document(@href)`, the author of the data chooses the file, and without `--allow` it can be each
  one that the process can read. Always use `--allow` with such stylesheets, and with those of
  strangers.
- **Network**: nothing is ever loaded from it.
- **Limits**: `--strict-limits` sets the [strict values](../crates/fop-cli/USAGE.md#limits) for the size of the
  document, nodes, pages, areas, pictures and output; `--limit` changes single ones. Beyond a
  limit the run stops with exit code 1 and leaves no output file.
- **Time**: `--timeout` includes the transformation. It is looked at in all steps except while the
  document is parsed, whose size `--strict-limits` limits. It counts real time, so that a loaded computer
  needs a longer one.
- **Stylesheets** of strangers are programs. Files, time, nodes, depth and the memory for strings,
  sequences and parsed texts are limited. The last one is `stylesheet-memory`: 400 MB, or 100 MB
  with `--strict-limits`; the stylesheets of DocBook need 35 MB. It is an **estimate**: for a moment,
  the process can need about four times as much, and the documents that are loaded come on top. So give the
  process a limit of its own as well. A manager of services or containers can set one, and so can a
  shell on Linux (macOS has no such limit), where the program then ends with signal 6 (exit code 134):

  ```bash
  (ulimit -v 2000000; fop -xml data.xml -xsl style.xsl --allow . --strict-limits --timeout 30 -pdf output.pdf)
  ```

- **Messages** contain paths and parts of the document. Do not show them to strangers.
- The program has no unsafe code of its own, and fuzz tests cover the layout, the parsers and
  the PDF reader. That does not make it a sandbox: run it as a user with few rights.

### Memory and time

Measured on a computer with 16 threads and 14 GB (Linux, release build, December 2026), as the
greatest memory and the time of the whole process, the middle of three runs (PNG: one run):

| Document | Output | Memory | Time |
|---|---|--:|--:|
| 2 pages | PDF | 15 MB | 0.02 s |
| 2 pages | PNG, 96 dpi | 19 MB | 0.1 s |
| 1385 pages of justified text, 5.9 MB of XSL-FO | PDF | 30 MB | 2.0 s |
| | PostScript | 31 MB | 2.4 s |
| | SVG, one file per page | 31 MB | 2.4 s, or 15 s on an SSD, because each file is written through to the disk |
| | PNG, 96 dpi | 31 MB | 92 s |
| the same with "page 3 of 1385" on each page | PDF | 39 MB | 2.1 s |
| | PostScript, SVG or text | 240 MB | 1.5 to 2.5 s |

Measure your own documents in this way:

```sh
/usr/bin/time -f '%e s, %M KB' fop -q input.fo output.pdf
```

The memory depends on the size of the document and its pictures more than on the pages, which
are forgotten when they are written. A page that cites the number of a later one waits for
it, except in PDF. Many fonts cost little, because they are read only when they are used.

### Several jobs at once

Runs share nothing, so as many can go at the same time as there are processors: 8 runs of the
long document above at once took 5 s in place of 20 s one after the other. Several runs may
even write to the same directory. `--jobs 2` lets one run use a second thread for writing PDF.
In one process, one `Context` or `Engine` serves all threads, and each job has its own limits,
time and events; a job that fails or is stopped does not touch the others.

### Containers without fonts

A small container has no fonts. Text in the characters of the standard fonts (western European)
then still works in PDF and PostScript, whose reader has these fonts. PNG, JPEG, PDF/A and PDF/UA need
fonts such as Liberation in their place, and all other scripts need theirs. (Windows and macOS have
Arial, Times New Roman and Courier New, which are used if there is no free one.)

```bash
fop input.fo output.pdf --font-dir fonts --no-system-fonts
```

With both options, the result does not depend on the computer: no font of the system is used
for anything. If the directory has none that can stand in for a standard font, text in it is an
error in PNG and JPEG, as in PDF/A, which names the font and one with the same widths. The same
holds for text under a filter of an SVG picture in all formats but plain text. A character without a font is
printed as a box, with the warning `fonts.glyph-missing`; `--severity fonts.glyph-missing=error
--abort-on error` makes a failure of it. The program needs no other files, no home directory, no
environment variables and no writable directory other than that of the output, and none at all
if it writes to stdout.

### The same output each time

With the same version, fonts, options and document, all formats except PDF are the same byte for
byte. A PDF file has the time of its conversion in it, unless `SOURCE_DATE_EPOCH` sets it:

```bash
SOURCE_DATE_EPOCH=0 fop -q input.fo first.pdf && SOURCE_DATE_EPOCH=0 fop -q input.fo second.pdf
cmp first.pdf second.pdf
```

The number of `--jobs` changes nothing. Encrypted files always differ: their keys are random.

### Exit codes, messages and signals

- The [exit code](../crates/fop-cli/USAGE.md#exit-codes) says whether to try again: 1 is about the
  document or a limit, 2 about the command, 4 about files, and 70 is a defect of FOP. **A
  document with a missing picture has the exit code 0**; `--abort-on error` changes that.
- `-q` leaves only warnings and errors, on stderr, one on each line. `--output-format json` writes
  one JSON object to stdout with the status, after a failure its kind and place, the events with
  their names, lines and columns, and
  with `--stats` pages, times and sizes. Programs should look at names such as
  `resources.not-found`, not at the texts.
- SIGTERM, SIGINT and, on Linux, SIGHUP stop a run without leaving files, with the exit codes 143, 130
  and 129.
  A manager of processes should wait some seconds before SIGKILL, which leaves a temporary file
  `.fop-NUMBER-0.tmp` in the directory of the output.
- The libraries leave signals to the program, which can cancel its jobs with a token. In Python,
  Ctrl+C works by itself, and this makes the same of SIGTERM; `convert` and `write` then raise
  `CancelledError` after they have removed their files:

  ```python
  import signal

  import fop

  token = fop.CancelToken()  # for `cancel=token` of each conversion
  signal.signal(signal.SIGTERM, lambda number, frame: token.cancel())
  ```

- The output file gets its name when it is complete. Who sees it can read it.

```bash
fop -q input.fo output.pdf --stats --output-format json --abort-on error > report.json
```
