# Using `fop`

`fop --help` prints a summary of this page. The commands in the `bash` blocks
of this file are run by the test suite.

## Input

| Option | Meaning |
|---|---|
| `INPUT` (first argument) | XSL-FO document |
| `--fo FILE`, `-fo FILE` | the same as an option |
| `--xml FILE --xsl FILE` | XML document and the XSLT stylesheet that turns it into XSL-FO |
| `--param NAME VALUE` | parameter for the stylesheet, a string, which is converted to the type that the stylesheet declares; can be repeated. A name in a namespace is written `{uri}name`. A parameter that the stylesheet does not declare has no effect, and gives a warning |
| `--foout FILE` | saves the XSL-FO document that the stylesheet makes, as XML. It can be the only output, or there can be another one |
| `--catalog=FILE` | XML catalog (OASIS XML Catalogs) for the files that the stylesheet and the XML document name; can be repeated. `--catalog` alone uses those in the environment variable `XML_CATALOG_FILES`, separated by spaces |

`-` reads from stdin.

```bash
fop input.fo output.pdf
fop - output.pdf < input.fo
fop --xml data.xml --xsl style.xsl --param title "Hello World" --pdf output.pdf
fop --xml data.xml --xsl style.xsl --foout output.fo
fop --xml data.xml --xsl style.xsl --catalog=catalog.xml output.pdf
```

### XSLT

The transformation is a part of the program; no other program is started. It
understands XSLT 1.0 and the essentials of 2.0 and 3.0, with the EXSLT functions
such as `exsl:node-set`.

- Everything that `xsl:import`, `xsl:include`, `document()` and the like read is subject
  to [`--allow`](#files-that-the-document-names); without it, they can read every file. A
  file that cannot be read is an error. Nothing is loaded from the
  network; a catalog can lead from `http:` addresses to files. The catalogs themselves
  do not have to be allowed.
- **External entities of the XML document are refused**, unless `--allow` names their file or a
  directory above it, or a catalog leads to it. This is so without any option, because a
  document could otherwise bring each file that you can read into the output. The error has
  the name of the entity and its place, and there is no output (exit code 1, or 3 with
  `--validate-only`). With `--allow`, the files that the stylesheet and the document load
  have to be allowed as well:
  `fop --xml book.xml --xsl style.xsl --allow chapters --allow pictures output.pdf`.
- A document type definition of the XML document needs the same permission. Without it the
  document is converted without the definition, with the warning `xslt.dtd-not-read`; an entity
  that only the definition declares is then an error. Entities inside of the document always
  work.
- `xi:include` (XInclude) in the XML document has no effect, and gives the warning
  `xslt.xinclude-not-read`.
- A text that the stylesheet gives to `parse-xml()`, or to `transform()` as `stylesheet-text`,
  needs the same permission for its external entities.
- An address that the stylesheet takes from the data, as in `document(@href)`, is a wish of the
  stylesheet: without `--allow`, the data can choose any file in this way.
- `xsl:message` is shown, except with `--quiet`. With `terminate="yes"` it ends the run
  with exit code 1.
- `xsl:result-document` writes no files, and gives a warning.
- `--timeout`, `--limit` and `--strict-limits` include the transformation. The limit for
  `nodes` also limits the steps that it can take, and what is in its result and its
  variables at once: four nodes, attributes included, and 40 bytes of text for each node of
  the limit. Without a limit, that of 10000000 nodes counts for this. The limit for
  `stylesheet-memory` is for the rest that it keeps: strings, sequences, its compiled form and
  the texts that it parses. It is an estimate, and the process can need about four times as much
  for a moment. The stylesheets of DocBook need 35000000. In each document
  that is read, 10000 elements can be open at once.
- Messages about the XSL-FO document have the place in the stylesheet that has made the
  element, and the name of the stylesheet.

A program that was built without the feature `xslt` (`--no-default-features`) refuses
`--xml`.

## Output

There is one output file per run. Its format follows the extension (`.pdf`,
`.ps`, `.svg`, `.png`, `.jpg`, `.jpeg`, `.txt`, in upper or lower case), unless
an option states it. Files with other extensions are written as PDF.

| Option | Format |
|---|---|
| `OUTPUT` (last argument) | from the extension |
| `--pdf FILE` | PDF |
| `--ps FILE` | PostScript |
| `--svg FILE` | SVG, one file per page |
| `--png FILE`, `--jpeg FILE` | images, one per page |
| `--txt FILE` | plain text |
| `--out MIME FILE` | `application/pdf`, `application/postscript`, `image/svg+xml`, `image/png`, `image/jpeg` or `text/plain` (`--at` is an older name of this option) |

`--dpi N` (default 96) and `--jpeg-quality N` (1 to 100, default 85) apply to
images. The first page gets the requested name; further pages of `output.png`
are `output-page2.png`, `output-page3.png` and so on. The same holds for SVG.

```bash
fop input.fo output.svg
fop input.fo --png output.png --dpi 300
fop input.fo output.jpg --jpeg-quality 75
fop input.fo --out text/plain output.dat
```

`-` writes to stdout, in every format. stdout then contains nothing but the
document. Images can be written to stdout only if the document has one page; SVG
for stdout has the pages below each other in one document. PDF, PostScript and text go to
stdout while the document is laid out; if the run fails later, the reader has already got a
part of them, so look at the exit code. With `--validate`, `--render-verify` or `--pdfa`,
stdout gets the PDF only at the end, when it is known to be good.

```bash
fop -q input.fo - > output.pdf
fop input.fo --svg - > output.svg
```

## Configuration file

`--config FILE` (`-c FILE`) reads a configuration file of Apache FOP. No file is read
without the option. Options of the command line win over the file.

```bash
fop -c fop.xconf input.fo output.pdf
```

```xml
<fop version="1.0">
  <base>.</base>
  <font-base>fonts</font-base>
  <target-resolution>300</target-resolution>
  <default-page-settings width="210mm" height="297mm"/>
  <renderers>
    <renderer mime="application/pdf">
      <fonts>
        <font embed-url="corporate-bold.ttf">
          <font-triplet name="Corporate" style="normal" weight="bold"/>
        </font>
        <directory recursive="true">more</directory>
        <auto-detect/>
      </fonts>
    </renderer>
  </renderers>
</fop>
```

| Element | Effect |
|---|---|
| `base` | as `--base-uri`; a name without a slash at the end is a directory too, unless it is that of a file |
| `font-base` | what the names of font files are relative to; the default is `base` |
| `source-resolution` | dots per inch of pictures that have no resolution; the default is 72 |
| `target-resolution` | as `--dpi` |
| `hyphenation-pattern` | a file with patterns for the words of one language, as with [`--hyphenation`](#hyphenation): `lang` and `country` say for which, and the content is the name of the file; `.xml` is added to a name without `.xml` or `.tex`. `extension="hyp"`, the compiled form, cannot be read |
| `hyphenation-base` | the directory of these files; the default is `base`. In a directory that is named here, a file such as `nl.xml` or `de_CH.xml` is found without a `hyphenation-pattern` |
| `default-page-settings` | `width` and `height` of pages whose `page-width` or `page-height` is `auto` or missing. Units are `mm`, `cm`, `in`, `pt` and `pc` |
| `strict-configuration` | with `true`, an entry that has no effect is an error (exit code 2). The default is `false`, other than in Apache FOP |
| `strict-validation` | with `true`, unknown elements and properties, elements and text in the wrong place, required properties that are missing, an `id` or the name of a page master that is used twice, and references to page masters, regions and ids that do not exist stop the run (exit code 1, or 3 with `--validate-only`). The default is `false`, other than in Apache FOP. `--relaxed` (`-r`) turns it off, and `--severity` changes single kinds |
| `fonts` / `substitutions` | uses another family in place of one; style and weight are not looked at |
| `renderer` / `fonts` | the fonts for one format: `font` with `embed-url`, `sub-font` and `font-triplet`, `directory` with `recursive`, `auto-detect` for the fonts of the system. With a `fonts` element, the fonts of the system are used only if `auto-detect` is there |
| `renderer mime="application/pdf"` | `filterList` with `flate` or `null`, `version`, `pdf-a-mode` with the profiles of `--pdfa`, `pdf-ua-mode` with `PDF/UA-1`, `encryption-params` |
| `accessibility` | with `true`, tagged PDF as with `-a`. Its attributes `keep-empty-tags` and `static-region-per-page` have no effect |

Paths and URIs in the file are relative to the file, and those of fonts to `font-base`.
Only the `renderer` for the format of the output counts. `--allow` is not about the
fonts in the file.

Every other element and attribute is reported with its line and column: as unknown, or
as known without having an effect here (`metrics-url`, for example).
Of an element that is there twice, the first counts. The version of `--pdfa` counts more
than a `version` in the file. A value that cannot be read, such as `300pixels` for
`target-resolution`, is an error (exit code 2).
Values that say what the program does anyway are not reported.

## PDF options

| Option | Meaning |
|---|---|
| `--title`, `--author`, `--subject`, `--keywords` | metadata; a value in the XMP metadata of the document (`fo:declarations`) takes precedence, with a warning |
| `--pdf-version V` | version: 1.4 (default), 1.5, 1.6 or 1.7. Encryption with AES raises a lower version |
| `--no-compress` | leaves page contents and fonts uncompressed, for example to look at them; `--compress` is the default |
| `--pdfa`, `--pdfa=PROFILE` | writes PDF/A for archives: `PDF/A-1b` (the default), `PDF/A-1a`, `PDF/A-2a`, `PDF/A-2b`, `PDF/A-2u`, `PDF/A-3a`, `PDF/A-3b` or `PDF/A-3u`, or `2b` and so on for short. If the document cannot conform, the conversion fails and lists the reasons. All text has to be in embedded fonts, see [Fonts](#fonts); the font of the system with the same name takes the place of a standard one (macOS has Helvetica, Times and Courier), or else one with the same widths, such as Liberation Sans for Helvetica, or else Arial on Windows and macOS. Encryption is not possible, and only PDF/A-3 can have embedded files. `2u` and `3u` also say which characters the text has, and level A has that and the structure of `-a`, and needs a language |
| `--pdfa-transparency WAY` | pictures with transparent parts in PDF/A-1, which has no transparency: `refuse` (the default) fails, `flatten` mixes them with white, with a warning. The default never changes what a document looks like: behind a picture there can be something other than white. PDF/A-2 and PDF/A-3 keep such pictures as they are |
| `-a`, `--accessibility` | writes tagged PDF: the headings, paragraphs, lists, tables, links and notes of the document in the order in which they are read. See [Files that can be read aloud](#files-that-can-be-read-aloud) |
| `--pdf-ua` | writes PDF/UA-1, which is tagged PDF with more rules. If the document cannot conform, the conversion fails and lists the reasons. It can be used together with `--pdfa` |
| `-j N`, `--jobs N` | with a number above 1, a second thread writes the pages while the next ones are laid out; more than two threads are never used. 0 means one per processor. The default is 1. The file is the same in any case |
| `--validate` | check the PDF: objects, streams, page tree, page contents, fonts, links and bookmarks; `--strict` turns its warnings into failures. With `--pdfa` it also checks the rules of ISO 19005 for what this program can write, with `--pdf-ua` those of ISO 14289-1, and in a tagged file whether structure and pages agree. That is not an independent validator |
| `--render-verify` | read the PDF back and draw its pages, which finds files that are damaged. What the reader of this program cannot draw as it is, such as the colours of pictures with a colour profile, or text in a standard font if the computer has no font that can stand in for it or `--no-system-fonts` is given (fonts that are named by their own family are in the file and are checked), gives the warning `verify.not-checked` with the first page that has it, and the last line says that the check is incomplete. The exit code is 0 all the same, unless `--strict` is given: then it is 3, and no file is written |

```bash
fop input.fo output.pdf --title "Technical Manual" --author "Jane Doe" --subject "Version 2"
fop input.fo output.pdf --pdf-version 1.7 --jobs 4
fop input.fo output.pdf --keywords "manual, 2026" --validate --strict
fop drawing.fo output.pdf --pdfa --validate
fop input.fo output.pdf --pdfa=PDF/A-2b
fop input.fo output.pdf -a
```

### Files that can be read aloud

With `-a`, a PDF file says what its parts are, so that a screen reader can read it. The
elements come from the formatting objects, as in Apache FOP:

| Object | Element |
|---|---|
| `fo:page-sequence`, `fo:flow` | `Part`, `Sect` |
| `fo:block` | `P` |
| `fo:block-container`, `fo:inline-container`, `fo:float` | `Div` |
| `fo:inline`, page numbers | `Span` |
| `fo:list-block` and what is in it | `L`, `LI`, `Lbl`, `LBody` |
| `fo:table` and what is in it | `Table`, `Caption`, `THead`, `TBody`, `TFoot`, `TR`, `TD`; `TH` for the cells of `fo:table-header` and for those with `fox:header="true"` |
| `fo:basic-link` | `Link` |
| `fo:footnote` | `Reference` for what is in the text, `Note` for the footnote |
| `fo:external-graphic`, `fo:instream-foreign-object` | `Figure` |

The cells of a row are in the order of their columns, and a place of a table for which the
document has no cell gets an empty `TD`, because readers count the cells to find their headers.
A table header is read once, as it is at the beginning of the table, and a footer too. A footer
with `fo:retrieve-table-marker` is read as it is at the end of the table, with the total.
Headers and footers of pages, repeated headers of tables, leaders, borders and backgrounds
are no part of the content. The document can say more:

- `role` gives an object another element. A heading is
  `<fo:block role="H1">`; other blocks are paragraphs, whatever they look like. A name that
  PDF does not have is kept as a name of your own for the usual element. `role="artifact"`
  marks something as a decoration. A cell with `role="TH"` is the head of its row, or of its
  column in an `fo:table-header`; there `role="TD"` is for an empty corner.
- `fox:alt-text` describes a picture. One without it gives the warning
  `render.missing-alternative-text`, unless it is an `fo:instream-foreign-object` with an SVG
  picture that has a `<title>` or `<desc>`. `fox:abbreviation` writes out an abbreviation. The
  prefix `fox` stands for `http://xmlgraphics.apache.org/fop/extensions`.
- `xml:lang` tells the language, on `fo:root` for the whole document, and so do the properties
  `language` and `country`. One that is not a
  language tag such as `en` or `pt-BR` gives the warning `render.language-ignored`.

`--pdf-ua` needs embedded fonts, a title (`--title`, or in the metadata of the document), a
language on `fo:root`, a text for each picture, headings that leave out no level, and roles
that fit into each other: directly in a block with `role="L"`, for example, there can only be
objects with `role="LI"`, and a link cannot have the role of another element. Links in headers
and footers are left out, with a warning.

### What a document can say about its PDF file

These elements of Apache FOP have an effect in PDF only. The namespace of `fox:` is
`http://xmlgraphics.apache.org/fop/extensions`, that of `pdf:` has `/pdf` after it.

| Element | Meaning |
|---|---|
| `fox:destination internal-destination="ID"` in `fo:root` or `fo:declarations` | other documents can refer to the element with this `id`, for example as `file.pdf#ID` |
| `pdf:embedded-file filename="..." src="..."` in `fo:declarations` | puts a file into the PDF file, also with `description`, `mime-type` and `relationship` (`Source`, `Data`, `Alternative`, `Supplement` or `Unspecified`). A link to `embedded-file:NAME` leads to it (a bookmark cannot). What may be read is subject to `--allow`. A file that cannot be read ends the conversion |
| `pdf:catalog` in `fo:declarations` | `PageMode`, `PageLayout`, `Lang` and `ViewerPreferences`, as `pdf:name`, `pdf:string` and `pdf:dictionary` with the attribute `key` |
| `pdf:info` in `fo:declarations` | entries of the document information, such as `Title`, `Trapped` or names of your own |

The numbers that readers show for the pages (page labels) are those of the document with
their format and prefix. `show-destination="new"` works for links to PDF files on the same
computer (`other.pdf#page=3`).

A PDF contains the time of the conversion. The environment variable
`SOURCE_DATE_EPOCH` (seconds since 1970) sets it, so that the same document gives
the same file, byte for byte. Encryption uses random numbers, so encrypted files always
differ.

### Encryption

| Option | Meaning |
|---|---|
| `-o PASSWORD`, `--owner-password` | password for full access |
| `-u PASSWORD`, `--user-password` | password for opening the file |
| `--encryption ALGORITHM` | `aes256` (default, PDF 1.7 with Adobe's extension level 8, the method of PDF 2.0), `aes128` (PDF 1.6) or `rc4` (128 bits, PDF 1.4) |
| `--noprint`, `--nocopy`, `--noedit`, `--noannotations`, `--nofillinforms`, `--noaccesscontent`, `--noassembledoc`, `--noprinthq` | restrictions for people who do not have the owner password |

```bash
fop input.fo output.pdf -o owner-secret -u user-secret --noprint --nocopy
fop input.fo output.pdf -u user-secret --encryption aes128
```

All text, images, fonts and metadata are encrypted. A password or a restriction is
needed. Restrictions without an owner password get a random one that nobody knows;
a user password alone gives full access. Restrictions are only a request to the
software that opens the file.

RC4 is no longer secure and gives a warning; it is there for software that knows
nothing else. Passwords for `rc4` and `aes128` can have only the characters of
PDFDocEncoding (roughly those of western European languages); `aes256` has no such
limit. Only the first 32 characters count, or 127 bytes with `aes256`; a longer
password gives the warning `options.password-shortened`. Restrictions hold for nobody if the
password of the owner is that of the user (`options.useless-restrictions`). Encrypted files cannot be checked with `--render-verify` yet.

## Fonts

| Option | Meaning |
|---|---|
| `--font-file FILE` | uses the fonts in this TrueType or OpenType file, which may be a collection (`.ttc`); can be repeated |
| `--font-dir DIR` | uses the TrueType and OpenType fonts of this directory and those below it; can be repeated |
| `--no-system-fonts` | does not use the fonts that are installed on the computer, for nothing and in no format |

They apply to all formats except plain text. A family in `font-family` is looked for
in the files, then in the directories, then in the 14 standard fonts (Helvetica,
Times, Courier, Symbol and ZapfDingbats), then in the fonts of the system.
Characters that the selected font does not have are taken from any other font that has
them, so Japanese text needs no option where a Japanese font is installed. A character
that no font has is printed as a box, with a warning. In PDF and PostScript this
happens to most emoji too, because fonts have them only as pictures or in layers of
colours. Fonts whose licence forbids embedding are not used for PDF and PostScript.

In a PDF, the standard fonts are not embedded (other than with `--pdfa`), and all others are, with only the glyphs
in use. Without the fonts of the system, the result depends only on the document and
the options. PNG and JPEG draw a standard font with a similar one, such as
Liberation, or else Arial, Times New Roman and Courier New on Windows and macOS, from the files and
directories named or else from the system. If there is none, or
none in the files and `--no-system-fonts` is there, text in that font is an error (exit code 1)
that names the font, as with `--pdfa`. So is text under a filter of an SVG picture, which is
drawn in PDF, SVG and PostScript too.

```bash
fop input.fo output.pdf --font-dir fonts
fop input.fo output.svg --font-dir fonts --no-system-fonts
```

## Hyphenation

Words are divided at the ends of lines in text with `hyphenate="true"` and a `language` (or
`xml:lang`). The program has the patterns for 34 languages, which
[docs/LIMITATIONS.md](../../docs/LIMITATIONS.md#text-and-inline-content) lists. Text in
another language is not hyphenated, with one warning for each language.

| Option | Meaning |
|---|---|
| `--hyphenation LANG=FILE` | uses the patterns in this file for a language, such as `nl`, or for a language in a country, such as `de-CH`, also in place of those of the program; can be repeated. The file is one of TeX (`\patterns`, `\hyphenation`) or an XML file of Apache FOP (`hyphenation-info`), and at most 16 MiB large |

```bash
fop input.fo output.pdf --hyphenation nl=hyph-nl.tex --hyphenation de-CH=swiss.xml
```

The files are read by the same rules as those that the document names: with `--allow`,
their place has to be allowed, too.

## Files that the document names

| Option | Meaning |
|---|---|
| `--base-uri URI` | what relative references, such as `src="logo.png"`, are relative to: a URI, a file, or a directory. The default is the `base` of the [configuration file](#configuration-file), then the input file, or the XML file with `--xml`. With stdin there is none, and relative references are errors |
| `--allow PATH` | lets the document and the stylesheet read only this file, or what is below this directory; can be repeated. Without the option, every file that you can read is allowed, except for the [external entities](#xslt) of the XML document, which always need it |

An `xml:base` in the document counts before `--base-uri`. A symbolic link is followed
only if its target is allowed. Nothing is loaded from the network, and pictures inside
the document (`data:`) are always allowed.

A picture that is missing or not allowed is reported as an error with its place in the
document, and the document is written without it: **the exit code is 0**. With
`--abort-on error` the run stops there, with the exit code 1.

```bash
fop input.fo output.pdf --base-uri pictures
fop input.fo output.pdf --allow pictures --abort-on error
```

## Limits

[FOP as a service](../../docs/README.md#fop-as-a-service) says what else is needed for documents and
stylesheets of strangers.

| Option | Meaning |
|---|---|
| `--timeout SECONDS` | stops the run after this time, for example `2.5`. The clock is looked at between and within the steps, so it can take a little longer. Reading from stdin is not interrupted |
| `--limit NAME=NUMBER` | stops the run beyond a limit; can be repeated. `none` instead of a number removes the limit |
| `--strict-limits` | uses the second column of the table below, for documents from strangers. `--limit` changes single values |

| Name | Limits | Default | Strict |
|---|---|--:|--:|
| `input-bytes` | size of the XSL-FO document, or of the XML document with `--xml` | none | 52428800 |
| `nodes` | objects and texts in the document | none | 2000000 |
| `depth` | elements that are open at once; 200 at most | 200 | 200 |
| `pages` | pages | none | 10000 |
| `areas` | areas made by the layout | none | 10000000 |
| `image-pixels` | width times height of one picture, also of a JPEG that a PDF file takes as it is | 100000000 | 50000000 |
| `resource-bytes` | size of one picture, font or file of a stylesheet | 268435456 | 33554432 |
| `output-bytes` | size of all output files together | none | 536870912 |
| `stylesheet-memory` | bytes for the strings, sequences, parsed texts and the compiled form of an XSLT stylesheet; see [XSLT](#xslt) | 400000000 | 100000000 |

A run that is stopped has the exit code 1 (3 with `--validate-only`), and leaves no
output file. A picture or a font beyond its limit does not stop the run; it is left
out, with a message. Pages, areas and the output are counted while they are made, so that a
run stops at the first one that is too much. The filters of SVG pictures have a limit of their
own, which cannot be changed: beyond about two seconds of work they get fewer pixels, or are
left out, with a warning.

```bash
fop input.fo output.pdf --strict-limits --limit pages=500 --timeout 60
```

## Messages and reports

Banner, progress, statistics, warnings and errors go to stderr.

| Option | Meaning |
|---|---|
| `-q`, `--quiet` | warnings and errors only |
| `--no-progress` | no progress lines |
| `-v`, `--verbose` | more messages |
| `-d`, `--debug` | debugging messages |
| `--abort-on SEVERITY` | stops the run at the first message about the document that is as severe as this or more: `info`, `warning`, `error` or `fatal` (the default) |
| `--severity NAME=SEVERITY` | changes the severity of messages; can be repeated. The name is that of the message or its first part, as in `fonts` for all messages about fonts. Plain text output has no messages about fonts |
| `--stats` | times and sizes |
| `--output-format json` | a report for programs |
| `-V`, `--version`; `-h`, `--help` | print the version or the options, and convert nothing |

A message about the document is shown once, however often its cause occurs, with the
line and the column of the element if they are known, and with its name at the end.
With `--xml` and `--xsl`, this is the place in the stylesheet.

```text
[ERROR fop_context::sink] line 8, column 43: the image logo.png cannot be shown: the resource does not exist (/home/me/logo.png) [resources.not-found]
```

The JSON report is a single object with `status` and `exit_code`; `events`, a list of
the messages about the document, each with `id`, `severity`, `message`, `params`, and
`line` and `column` if they are known; `message` and
`causes` after a failure, with `kind` and, if they are known, `code`, `file`, `line` and `column`;
`validation` with `--validate` or `--validate-only`;
and `parsing`, `layout`, `rendering` and `total` with `--stats`. It is written to
stdout, even with `--quiet`, or to stderr if the document is written to stdout.
Mistakes on the command line and in the configuration file (exit code 2) are reported as text only.

`kind` is one of the names that Python and WebAssembly use as well: `options`, `io`, `document`,
`stylesheet`, `conformance`, `conversion`, `limit`, `timeout`, `cancelled` and `event`; or
`validation`, if `--validate` or `--render-verify` found the problem, or `internal`. `code` is the
name of an XSLT error such as `XPST0003`, of a limit such as `pages`, or of the message that has
stopped the run with `--abort-on`; `external-entity`, if the XML document needs a file that it may
not read; or `font-missing`, if a standard font has to be drawn and there is none for it. `file` is missing if the document came from stdin.

```bash
fop input.fo output.pdf --stats
fop input.fo output.pdf --stats --output-format json > stats.json
fop input.fo --validate-only
fop input.fo output.pdf --severity fonts=info --abort-on error
```

`--validate-only` parses the document, looks up the page masters, regions and ids that it
refers to, and writes no output. Problems that do not
stop the conversion, such as an invalid property value or a link to an id that does not
exist, are reported with the names that they have in a conversion.
The exit code is 0 then, and the JSON `validation` has the status `warning`. With `--strict`, or
`strict-validation` in the configuration file, the first problem of the kinds named there ends the check
with exit code 3; `--relaxed` counts more than both.

The environment variable `RUST_LOG` selects log messages in detail, for example
`RUST_LOG=fop_layout=debug`. The messages of the SVG library are shown only with `-v` or with
`RUST_LOG`; what is wrong with an SVG picture is a message about the document,
`render.svg-simplified`.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | success |
| 1 | the document could not be converted or transformed, or the run was stopped by `--timeout`, `--limit`, `--abort-on` or a message of the stylesheet |
| 2 | wrong usage, a configuration file with mistakes, or an option that is not supported |
| 3 | the document or the PDF is not valid (`--validate-only`, `--validate`, `--render-verify`) |
| 4 | a file, stdin or stdout could not be read or written, or the reader of stdout stopped reading |
| 70 | internal error |
| 129, 130, 143 | the run was stopped by SIGHUP (on Linux), by SIGINT (Ctrl-C) or by SIGTERM |

## Output files and failures

The document is written to a temporary file in the target directory and renamed
when it is complete, so the output file is never incomplete. This needs write
permission for the directory. Several runs may write the same file at the same time: each has a
temporary file of its own, and the last one that ends gives the file its content. (Runs that
write images with one name for each page at the same time can mix their pages.)

Ctrl-C, SIGTERM and, on Linux, a closed terminal stop the run in the same way as a failure: the
temporary files are removed, and an older file with the name of the output is left as it was.
(On macOS, a closed terminal ends the program at once, and a temporary file can stay.)
The exit code is 128 and the number of the signal. A second signal ends the program at once,
without waiting for the step that is being done, but also without temporary files. The first one
does the same while the program reads its input, waits for a reader of a pipe, or checks the file
(`--validate`, `--render-verify`). Signals that
were ignored when the program started, as with `nohup`, stay ignored. **SIGKILL (`kill -9`) and
a loss of power leave no time for that**: temporary files with names like `.fop-1234-0.tmp`, where
the first number is that of the process, stay behind in the target directory and can be deleted
when that process is gone.

If the run fails, for whatever reason, there is no new output file, and **an older file with
the same name is left as it was**. A script has to look at the exit code. (Apache FOP
deletes the older file.) Of several images, either all files appear or none does; files of
an earlier run for pages that the document no longer has are not removed. A device or a
pipe that is named as the output file gets the document at the end.

An output file that is also an input file is refused, with exit code 2, also if a symbolic link
hides it. A full disk, a directory without permission and a pipe that nobody reads any more end
the run with exit code 4. If stdout is closed when the program starts (`>&-`), the document is
lost without an error, because the system puts `/dev/null` in its place.

## Command lines of Apache FOP

The guide [Moving from Apache FOP](../../docs/README.md#moving-from-apache-fop) is also about its
configuration file, its interface for Java, its extensions, and differences of the output.

Single-dash options are translated before anything else. Words that are not
known are errors; they are never read as a group of one-letter options.

```bash
fop -fo input.fo -pdf output.pdf
fop -fo input.fo output.pdf
fop -fo input.fo -svg output.svg
fop -fo input.fo -ps output.ps
fop -fo input.fo -txt output.txt
fop -fo input.fo -out image/png output.png
fop -d -dpi 150 -fo input.fo -png output.png
fop -xml data.xml -xsl style.xsl -param name value -pdf output.pdf
fop -xml data.xml -xsl style.xsl -foout output.fo
fop -c fop.xconf -r -fo input.fo -pdf output.pdf
fop -fo input.fo -pdf output.pdf -o owner -u user -noprint -nocopy -noedit -noannotations
fop -fo drawing.fo -pdfa1b output.pdf
fop -version
```

| Option | Handling |
|---|---|
| `-fo`, `-xml`, `-xsl`, `-param`, `-catalog`, `-foout`, `-c`, `-r`, `-pdf`, `-ps`, `-svg`, `-png`, `-txt`, `-out`, `-dpi`, `-q`, `-d`, `-version`, `-o`, `-u`, `-noprint` and the other restrictions, `-pdfa1b`, `-pdfprofile` with the profiles of `--pdfa`, `-a` | supported |
| `-v` | alone: prints the version; otherwise shows more messages |
| `-at` | an error: in Apache FOP it writes the area tree as XML, which is not supported. Use `-out` to choose a format by MIME type |
| `-if`, `-ifin`, `-atin`, `-imagein`, `-pcl`, `-tiff`, `-rtf`, `-afp`, `-mif`, `-awt`, `-print`, `-copies`, `-x`, `-s`, `-l`, `-nocs` | an error |
| `-cache`, `-flush`, `-conserve` | an error, see below |

## Not supported yet

These options end the program with exit code 2: `--noconfig` (without `--config`, no
file is read), `--cache`, `--flush`, `--conserve`,
`--max-memory`, `--fail-fast` (use `--abort-on error`),
`--images-dir` (use `--base-uri`), `--pcl` and `--pdf-version 2.0`.

An option that has no effect on the chosen format, such as `--dpi` for PDF,
gives a warning.
