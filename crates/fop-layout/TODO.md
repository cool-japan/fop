# fop-layout

The plan is in [TODO.md](../../TODO.md) of the repository; the layout core is
replaced in its stages 4 and 5. Open until then:

- [ ] Line breaking with the widths of the font that is painted
- [ ] Content that is lost: `fo:wrapper`, `fo:character`, `fo:inline-container`,
  `fo:table-and-caption`, floats in blocks, regions with names of their own
- [ ] Inline elements in the line of the surrounding text
- [ ] Margins, padding, `space-after`, position of the baseline
- [ ] Block containers, columns on `fo:region-body`, numbering of pages
- [ ] Tables: row heights, blocks in cells, cell padding, page breaks, spans
- [ ] Room for footnotes
- [ ] Images
- [ ] Hyphenation, justification, white space, right-to-left text
- [ ] The streaming engine: page masters, headers, memory
