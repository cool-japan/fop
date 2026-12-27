# fop-layout

The plan is in [TODO.md](../../TODO.md) of the repository; the layout core is
replaced in its stages 4 and 5. Open until then:

- [ ] Line breaking with the widths of embedded fonts and with `letter-spacing`; bold and
  italic by name
- [ ] Content that is lost: `fo:wrapper`, `fo:character`, `fo:inline-container`,
  `fo:table-and-caption`, floats in blocks, regions with names of their own
- [ ] Inline elements in the line of the surrounding text
- [ ] Margins, padding, `space-after`
- [ ] Block containers, columns on `fo:region-body`, numbering of pages
- [ ] Tables: row heights, blocks in cells, cell padding, page breaks, spans
- [ ] Room for footnotes
- [ ] Images
- [ ] Hyphenation, `text-align-last`, white space, right-to-left text
- [ ] The streaming engine: page masters, headers, memory
