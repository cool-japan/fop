# fop-render

The plan is in [TODO.md](../../TODO.md) of the repository; the output formats get
a common layer in its stage 6. Open until then:

- [ ] PDF: text colour, standard fonts, compression, links, targets of
  bookmarks
- [ ] Embedded fonts: `PdfRenderer` writes wrong glyphs, and the widths are wrong
- [ ] Encryption of strings and all streams, AES-256
- [ ] PDF/A and tagged PDF
- [ ] SVG: one file per page or a layout for several pages
- [ ] PostScript: orientation, characters outside ASCII
- [ ] PNG and JPEG: text
- [ ] `PdfValidator` gives false warnings
