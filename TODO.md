# Plan

Version 0.2.0 makes COOLJAPAN FOP typeset real business documents correctly
(invoices, letters, DocBook books, DITA output) and report whatever it cannot
do. Earlier lists here marked features as done because code for them existed.
From now on, an item is done when a test of the final output proves it.

What does not work today is in [docs/LIMITATIONS.md](docs/LIMITATIONS.md). If a check of
`tests/corpus` fails because of a known defect, it has the mark `known_failure` with the id of
the finding; there is none at present.

## Stages of 0.2.0

- [x] **0. Tests and foundation**: acceptance corpus, fuzz targets, corrected
  documentation, licences, dependency policy
- [x] **1. Severe defects outside the layout engine**: lost text, rejected
  documents, PDF colours and standard fonts, encryption, PostScript, SVG and
  raster output, crashes
- [x] **2. Styles**: one computed style per element, with inheritance,
  expressions, all units and compound properties
- [x] **3. Fonts and resources**: font search, real metrics, fallback per
  character, embedding; loading and decoding of images, with `oxiarc-png` and
  `oxiarc-jpeg`; limits, deadlines and events of a job
- [x] **4. Layout core**: inline content in lines, spaces, page breaks. The engine of
  0.1.x and its area tree are removed
- [x] **5. Compound layout**: tables that break, lists, footnotes, floats,
  columns
- [x] **6. Painting**: one common layer below all output formats; SVG images
- [ ] **7. Streaming**: the same engine page by page. All formats are written so;
  pages that cite later ones still wait, except in PDF
- [x] **8. Languages**: hyphenation, the words of Thai, line breaking and
  bidirectional text
- [ ] **9. Conformance and operation**: a check of PDF/A and PDF/UA by an
  independent validator. Limits, signals, XSLT in Rust, the configuration file,
  bookmarks, PDF/A, tagged PDF, PDF/UA, the library `fop`, the bindings for Python
  and WebAssembly, and the guides for people from Apache FOP and for services are done

## Not in 0.2.0

Full vertical text, AFP, PCL, RTF, PDF/X, digital signatures, PDF forms, aural
properties and index elements. They are to give a warning or an error.

## Open questions for the owner

- `Cargo.lock` is ignored by git, although the repository ships a program, a
  wheel and an npm package. Without it, a release cannot be rebuilt exactly, and
  the cache key of the npm workflow does not follow the dependencies.
- The origin of the documents in `tests/integration/fixtures` is not recorded, and
  neither is that of the widths in `crates/fop-pdf-renderer/src/font/standard14.rs`.
- How much of the code named in `NOTICE` is derived from Apache FOP in the legal
  sense needs the judgement of a lawyer.
- `NOTICE` has the licence texts that dependencies ask for; a new dependency can
  need an entry.
- Both workflows publish when a tag `v*` is pushed. Neither tests a wheel or package or
  compares the tag with the version before.
- `--validate-only` could look up page masters, regions and ids. Proposal: yes, as warnings,
  and errors with `strict-validation`; none of it needs layout.
- What a missing required property does (see `docs/LIMITATIONS.md`). Proposal: a message with
  the place, and the document goes on without the object, as for a picture that is missing.
- `xml:id` as a target of references. Proposal: a warning, because XSL-FO only defines `id`.
- The kind, code, file, line and column of a fatal error as fields of the JSON report, as in
  Python. Proposal: yes; it only adds fields.
- Times of the steps in `Report` and in `Result` of Python. Proposal: yes, later.
- `[workspace.lints]` with `unsafe_code = "forbid"` and `clippy::unwrap_used`. Proposal: yes.
- An address for reports of weaknesses (`SECURITY.md`), and a README for `fop-xslt` before it
  is published. Proposal: both before the release.
- The PDF reader does not draw CFF fonts, form XObjects and soft masks, which the program
  writes itself; `--render-verify` says so. Proposal: these three first, before what only files
  of other programs have.
