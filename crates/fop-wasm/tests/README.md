# Tests of fop-wasm

- `integration_tests.rs` tests the functions of `FopConverter` natively, and
  `processor.rs` those of `FopProcessor`, with the content of the output:
  `cargo test -p fop-wasm`
- `web.rs` tests the bindings in a browser:
  `wasm-pack test --headless --firefox crates/fop-wasm`, or `--chrome`
- `package.rs` runs `package/check.mjs` in Bun or Node.js with a finished package, and
  compares its PDF files with those of the library byte by byte. Without a package in
  `pkg-node` (or in the directory that `FOP_WASM_PACKAGE` names), or without Bun and
  Node.js, it does nothing but say so. `package/check.mjs` needs nothing of Node.js, so a
  page can import it too.

`integration_tests.rs` checks only that a conversion succeeds or fails and that the
output is not empty. The layout is checked by the acceptance corpus in `tests/corpus`,
which does not go through the bindings. No workflow runs the tests.
