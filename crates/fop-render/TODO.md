# fop-render

The plan is in [TODO.md](../../TODO.md) of the repository; the output formats get
a common layer in its stage 6. Open until then:

- [ ] PDF: object streams; state, colour and style of bookmarks; Helvetica is
  written even when no page uses it
- [ ] PDF/A: check of the widths in CFF fonts, and of the output with veraPDF
- [ ] Tagged PDF
- [ ] Fonts in PostScript and SVG, and configured fonts for PNG and JPEG
- [ ] Images: GIF, TIFF, BMP, WebP and SVG files
- [ ] `StreamingPdfRenderer` has a page walker of its own
