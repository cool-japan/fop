# fop-layout

The plan is in [TODO.md](../../TODO.md) of the repository; the layout core is
replaced in its stages 4 and 5. Open until then:

- [ ] Line breaking with the widths of embedded fonts and with `letter-spacing`
- [ ] Content that is lost: `fo:character`, `fo:inline-container`,
  `fo:table-and-caption`, floats in blocks, regions with names of their own
- [ ] Inline elements in the line of the surrounding text
- [ ] Vertical margins, padding, `space-after`
- [ ] An `id` on `fo:inline`, `fo:wrapper`, `fo:table-row` and `fo:table-cell`
- [ ] Block containers, numbering of pages
- [ ] Tables: row heights, blocks in cells, cell padding, page breaks
- [ ] Speed of blocks with thousands of inlines: the time grows with the square of
  their number (`AreaTree::append_child`)
- [ ] Room for footnotes
- [ ] Images
- [ ] Hyphenation, `text-align-last`, white space, right-to-left text
- [ ] The streaming engine: page masters, headers, memory
