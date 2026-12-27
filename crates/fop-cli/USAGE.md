# Using `fop`

`fop --help` prints a summary of this page. The commands in the `bash` blocks
of this file are run by the test suite.

## Input

| Option | Meaning |
|---|---|
| `INPUT` (first argument) | XSL-FO document |
| `--fo FILE`, `-fo FILE` | the same as an option |
| `--xml FILE --xsl FILE` | XML document and the XSLT stylesheet that turns it into XSL-FO |
| `--param NAME VALUE` | parameter for the stylesheet; can be repeated |

`-` reads from stdin. XSLT needs the program `xsltproc` (libxslt).

```bash
fop input.fo output.pdf
fop - output.pdf < input.fo
fop --xml data.xml --xsl style.xsl --param title "Hello World" --pdf output.pdf
```

## Output

There is one output file per run. Its format follows the extension (`.pdf`,
`.ps`, `.svg`, `.png`, `.jpg`, `.jpeg`, `.txt`, in upper or lower case), unless
an option states it. Files with other extensions are written as PDF.

| Option | Format |
|---|---|
| `OUTPUT` (last argument) | from the extension |
| `--pdf FILE` | PDF |
| `--ps FILE` | PostScript |
| `--svg FILE` | SVG |
| `--png FILE`, `--jpeg FILE` | images, one per page |
| `--txt FILE` | plain text |
| `--out MIME FILE` | `application/pdf`, `application/postscript`, `image/svg+xml`, `image/png`, `image/jpeg` or `text/plain` (`--at` is an older name of this option) |

`--dpi N` (default 96) and `--jpeg-quality N` (1 to 100, default 85) apply to
images. The first page gets the requested name; further pages of `output.png`
are `output-page2.png`, `output-page3.png` and so on.

```bash
fop input.fo output.svg
fop input.fo --png output.png --dpi 300
fop input.fo output.jpg --jpeg-quality 75
fop input.fo --out text/plain output.dat
```

`-` writes to stdout, in every format. stdout then contains nothing but the
document. Images can be written to stdout only if the document has one page.

```bash
fop -q input.fo - > output.pdf
fop input.fo --svg - > output.svg
```

## PDF options

| Option | Meaning |
|---|---|
| `--title`, `--author`, `--subject` | metadata; a value in the XMP metadata of the document (`fo:declarations`) takes precedence, with a warning |
| `--pdf-version V` | version in the file header: 1.4 (default), 1.5, 1.6 or 1.7 |
| `--pdfa` | writes PDF/A-1b. If the document cannot conform, the conversion fails and lists all reasons. For now, text in the standard fonts is such a reason, because they are not embedded |
| `-j N`, `--jobs N` | threads for rendering pages; 0 means one per processor. For now, every number except 1 (the default) starts one thread per page |
| `--validate` | check the structure of the PDF; `--strict` turns its warnings into failures. For now, the check gives false warnings for every PDF, so `--strict` always fails |
| `--render-verify` | read the PDF back and rasterize it |

```bash
fop input.fo output.pdf --title "Technical Manual" --author "Jane Doe" --subject "Version 2"
fop input.fo output.pdf --pdf-version 1.7 --jobs 4
fop drawing.fo output.pdf --pdfa --validate
```

### Encryption

| Option | Meaning |
|---|---|
| `-o PASSWORD`, `--owner-password` | password for full access; required |
| `-u PASSWORD`, `--user-password` | password for opening the file |
| `--noprint`, `--nocopy`, `--noedit`, `--noannotations`, `--nofillinforms`, `--noaccesscontent`, `--noassembledoc`, `--noprinthq` | restrictions for people who do not have the owner password |

```bash
fop input.fo output.pdf -o owner-secret -u user-secret --noprint --nocopy
```

The algorithm is RC4 with 128 bits, which is no longer considered secure. For
now, the following is refused, because the file would be unreadable or not
protected at all: `--encryption aes256`, a user password or restrictions without
an owner password, passwords with non-ASCII characters, and documents with bookmarks, links, images or XMP metadata.

## Messages and reports

Banner, progress, statistics, warnings and errors go to stderr.

| Option | Meaning |
|---|---|
| `-q`, `--quiet` | warnings and errors only |
| `--no-progress` | no progress lines |
| `-v`, `-d` | more messages, debugging messages |
| `--stats` | times and sizes |
| `--output-format json` | a report for programs |

The JSON report is a single object with `status` and `exit_code`; `message` and
`causes` after a failure; `validation` with `--validate` or `--validate-only`;
and `parsing`, `layout`, `rendering` and `total` with `--stats`. It is written to
stdout, even with `--quiet`, or to stderr if the document is written to stdout.
Mistakes on the command line are reported as text only.

```bash
fop input.fo output.pdf --stats
fop input.fo output.pdf --stats --output-format json > stats.json
fop input.fo --validate-only
```

`--validate-only` parses the document and writes no output. Problems that do not
stop the conversion, such as an invalid property value, are reported as warnings.
The exit code is 0 then, and the JSON `validation` has the status `warning`.

The environment variable `RUST_LOG` selects log messages in detail, for example
`RUST_LOG=fop_layout=debug`.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | success |
| 1 | the document could not be converted |
| 2 | wrong usage, or an option that is not supported |
| 3 | the document or the PDF is not valid (`--validate-only`, `--validate`, `--render-verify`) |
| 4 | a file, stdin or stdout could not be read or written, or the reader of stdout stopped reading |
| 70 | internal error |

## Output files and failures

The document is written to a temporary file in the target directory and renamed
when it is complete, so the output file is never incomplete. This needs write
permission for the directory.

**An existing output file is deleted before the conversion starts.** If the run
fails, for whatever reason, there is no output file, and a script cannot mistake
the result of an earlier run for a new one. Apache FOP deletes the file as well.
A mistake on the command line (exit code 2) changes nothing, and neither does a
write-protected output file. Of several images, only the file with the requested
name is deleted in advance.

## Command lines of Apache FOP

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
fop -fo input.fo -pdf output.pdf -o owner -u user -noprint -nocopy -noedit -noannotations
fop -fo drawing.fo -pdfa1b output.pdf
fop -version
```

| Option | Handling |
|---|---|
| `-fo`, `-xml`, `-xsl`, `-param`, `-pdf`, `-ps`, `-svg`, `-png`, `-txt`, `-out`, `-dpi`, `-q`, `-d`, `-version`, `-o`, `-u`, `-noprint` and the other restrictions, `-pdfa1b`, `-pdfprofile PDF/A-1b` | supported |
| `-v` | alone: prints the version; otherwise shows more messages |
| `-at` | an error: in Apache FOP it writes the area tree as XML, which is not supported. Use `-out` to choose a format by MIME type |
| `-if`, `-ifin`, `-atin`, `-foout`, `-imagein`, `-pcl`, `-tiff`, `-rtf`, `-afp`, `-mif`, `-awt`, `-print`, `-x`, `-s`, `-l`, `-nocs` | an error |
| `-c`, `-r`, `-a`, `-cache`, `-flush`, `-conserve`, `-catalog` | an error, see below |

## Not supported yet

These options end the program with exit code 2: `-c`/`--config`, `--noconfig`,
`-r`/`--relaxed`, `-a`/`--accessibility`, `--pdfua`, `--catalog`, `--cache`,
`--flush`, `--conserve`, `--max-memory`, `--fail-fast` (a run always stops at the
first error), `--font-dir`, `--images-dir` (image paths are relative to the
working directory), `--compress`, `--keywords`, `--pcl`, `--pdf-version 2.0` and
`--encryption aes256`.

An option that has no effect on the chosen format, such as `--dpi` for PDF,
gives a warning.
