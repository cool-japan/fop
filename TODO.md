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

- The 17 documents in `tests/integration/fixtures` came with the first commit of the
  repository, version 0.1.0 of February 2026, made by the project. The history shows no other
  source, and no file of another project is named in it. Whoever wrote them can confirm that.
- The metrics of the standard fonts in `fop-types` and `fop-pdf-renderer` are those of the
  Core 14 AFM files of Adobe, whose terms are in `NOTICE`. In December 2026 all of them were
  compared with the files and with those of the URW base 35 fonts; none differed.
- How much of the code named in `NOTICE` is derived from Apache FOP in the legal
  sense needs the judgement of a lawyer. The file that followed Apache FOP is gone since
  0.2.0, and the one in its place is written anew after CSS 2.1. If nothing in it counts as
  derived, that section of `NOTICE` can go.
- `NOTICE` has the licence texts that dependencies ask for; a new dependency can
  need an entry.
- `npm-publish.yml` publishes when a tag `v*` is pushed, and also from a manual run. It does
  not test the package or compare the tag with the version before. `pypi-publish.yml` does
  both; its ten tests of the wheel, on Linux, macOS and Windows with CPython 3.9 and 3.14,
  passed on 30 December 2026. Proposal: put the same checks into the other one.
- The packages for crates.io contain tests that use files of the repository beside the crate, so
  that they build only in the repository. Proposal: leave it so, because docs.rs and programs
  that use the crates do not build them.
- The npm package has no `NOTICE`, because wasm-pack copies only `LICENSE`. Its README has a
  link to it. Proposal: `npm-publish.yml` copies it, and adds it to `files` in `package.json`.
- A file that a stylesheet loads does not count for `stylesheet-memory`, and neither does the XML
  document: a dense one takes up to about 350 times its size in memory, so that a limit that
  counts it would refuse files of 1 or 2 MB. Proposal: count them when the trees of `oxixml` are
  smaller.
- Times of the steps in `Report` and in `Result` of Python. Proposal: yes, later.
- The form for private reports, which `SECURITY.md` names, has to be switched on in the settings
  of the repository on GitHub (Settings, Advanced Security, Private vulnerability reporting).
- The PDF reader takes the colours of ICC profiles as device colours, which `--render-verify`
  reports. It is the only gap that is known for the files of the program. Proposal: profiles with
  a matrix and curves, such as sRGB, first.
