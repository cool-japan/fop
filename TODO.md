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
- [ ] **1. Severe defects outside the layout engine**: lost text, rejected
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
- [ ] **8. Languages**: hyphenation and the words of Thai. Line breaking and
  bidirectional text are done
- [ ] **9. Conformance and operation**: tagged PDF, limits, bindings, migration
  guide. XSLT in Rust, the configuration file, bookmarks and PDF/A (levels B and U)
  are done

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
  need an entry. The wheel contains it. The npm package does not: `wasm-pack` copies
  `LICENSE` only, so the workflow has to add `NOTICE` to the package and to `files`
  in its `package.json`.
- Both workflows publish when a tag `v*` is pushed.
- The package `fop` has no library, so `cargo add fop` is of no use. It could
  become the common entry point.
