# fop-cli - the `fop` command

[![Crates.io](https://img.shields.io/crates/v/fop-cli.svg)](https://crates.io/crates/fop-cli)
[![Documentation](https://docs.rs/fop-cli/badge.svg)](https://docs.rs/fop-cli)
[![License](https://img.shields.io/crates/l/fop-cli.svg)](LICENSE)

Converts XSL-FO documents to PDF, PostScript, SVG, PNG, JPEG and plain text.

Part of [COOLJAPAN FOP](https://github.com/cool-japan/fop), an independent
implementation in Rust that accepts the command lines of Apache FOP. It is not a
product of the Apache Software Foundation. What the formatter itself cannot do
yet is listed in [LIMITATIONS.md](../../docs/LIMITATIONS.md).

## Installation

```bash
brew install cool-japan/tap/fop   # macOS and Linux
cargo install fop-cli             # everywhere, compiled on your computer
```

Without the full name, `brew install fop` installs Apache FOP. Homebrew takes the program from the
[release page](https://github.com/cool-japan/fop/releases), where you can download it yourself,
too. The one for Linux is static: it runs on every distribution, whatever its C library is.

## Usage

The format follows the file name:

```bash
fop input.fo output.pdf
fop input.fo output.svg
fop input.fo output.png --dpi 300
```

The syntax of Apache FOP works as well:

```bash
fop -fo input.fo -pdf output.pdf
fop -xml data.xml -xsl style.xsl -param name value -pdf output.pdf
fop -c fop.xconf -fo input.fo -pdf output.pdf
```

The XSLT transformation is built in (feature `xslt`, on by default). Of the
configuration file, everything without an effect is reported.

`-` stands for stdin and stdout. Nothing but the document is written to stdout;
all messages go to stderr:

```bash
fop - - < input.fo > output.pdf
fop -q -fo input.fo -ps - > output.ps
```

Metadata, encryption and checks for PDF:

```bash
fop input.fo output.pdf --title "Annual Report" --author "Jane Doe" --pdf-version 1.7
fop input.fo output.pdf -o owner-secret -u user-secret --noprint --nocopy
fop input.fo output.pdf --validate --render-verify
```

Fonts, files that the document names, and limits:

```bash
fop input.fo output.pdf --font-dir fonts --no-system-fonts
fop input.fo output.pdf --allow pictures --strict-limits --timeout 60
fop --xml book.xml --xsl style.xsl --allow . output.pdf    # a document in several files
```

Options that are not implemented are rejected with an error; none is ignored
silently.

[USAGE.md](USAGE.md) describes all options, the exit codes and what happens to
output files when a conversion fails.

## License

Apache License, Version 2.0; see [LICENSE](LICENSE) and [NOTICE](NOTICE).

Copyright 2024-2026 COOLJAPAN OU (Team KitaSan)
