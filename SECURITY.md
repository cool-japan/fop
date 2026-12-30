# Security policy

## Supported versions

| Version | Fixes for weaknesses |
|---|---|
| the newest 0.2.x | yes, as a new 0.2.x |
| older 0.2.x | no; update to the newest one |
| 0.1.x | no |

0.2.0 is in development. Until it is published, fixes go into its development branch.

## Reporting a weakness

Please do not open a public issue. Use the private form of GitHub: open the
[repository](https://github.com/cool-japan/fop), then *Security*, *Report a vulnerability*. Only
the maintainers see the report.

Say which version or commit it is about, which program or library (`fop` command, Rust, Python or
WebAssembly), the options, and what happens. A small document that shows the problem helps most.
Leave out documents with data of other people.

There is no fixed time for an answer and no reward. When a fix is published, the change log and
an advisory on GitHub say what it was about, and name you if you want that.

## What the program promises for documents of strangers

These hold with the settings that [FOP as a service](docs/README.md#documents-of-strangers)
describes: `--strict-limits`, `--timeout` and `--allow` for the command, and the limits, the time
limit and the access policy of a job in the libraries. A way around one of them is a weakness:

- A document reads only the files that the access policy allows, and symbolic links do not lead
  out of its directories. External entities of an XML document (`-xml`) are read only if `--allow`,
  the policy of the program or a catalog allows it, and are an error otherwise, whatever the other
  options are. The same holds for a text that a stylesheet parses with `parse-xml()` or runs with
  `transform()`. Those of an XSL-FO document are never read.
- Nothing is loaded from a network, and no other program is started.
- No input makes the program write to another place than the output that was asked for.
- No input crashes it, and it stops at its limits and at the end of its time, with the exceptions
  below. It has no unsafe code of its own.
- A failed or stopped run leaves no output file under the name that was asked for.

## What it does not promise

- **It is no sandbox.** Run it for strangers as a user with few rights, and with a limit of the
  operating system for its memory.
- **Stylesheets are programs.** The limits for their nodes and for their memory
  (`stylesheet-memory`) are estimates: the process can need about four times as much memory for a
  moment. The files that a stylesheet loads, and the document, are limited by their size only, and
  XML takes many times its size in memory. A stylesheet that calls `document()` with an address out
  of the data lets the data choose among all files that `--allow` allows.
- The time limit is not looked at while a document is parsed. The limit for the size of the input
  holds there.
- Messages and JSON reports contain paths and parts of the document.
- Restrictions in a PDF file, such as `--noprint`, are requests to the program that shows it.
  Passwords on the command line can be seen by other users of the computer.
- A document can say something false. The PDF shows what the document says, also in its links and
  attached files.
- Weaknesses of other programs that open the output are not those of FOP.

The known gaps are in [docs/LIMITATIONS.md](docs/LIMITATIONS.md). Defects without a consequence
for security belong into the [issues](https://github.com/cool-japan/fop/issues).
