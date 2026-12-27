# Tests of fop-wasm

- `integration_tests.rs` tests the functions behind the bindings natively:
  `cargo test -p fop-wasm`
- `web.rs` tests the bindings in WebAssembly:
  `wasm-pack test --headless --firefox crates/fop-wasm`, or `--chrome`

Most of these tests check only that a conversion succeeds or fails and that the
output is not empty. The content of the output is checked by the acceptance
corpus in `tests/corpus`, which does not go through the bindings. No workflow
runs the tests.
