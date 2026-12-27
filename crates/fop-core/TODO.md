# fop-core

The plan is in [TODO.md](../../TODO.md) of the repository. Open here:

- [ ] `size="landscape"`
- [ ] The fonts of the system: `font="caption"`, `system-font()`
- [ ] Store `active-state`, `switch-to`, `case-name` and the properties of
  `fo:retrieve-table-marker`
- [ ] Speed: documents in which most elements have styles of their own take 2 to 4
  times as long to parse as before the styles were computed. Most of that time
  is spent in `oxixml-fo`
