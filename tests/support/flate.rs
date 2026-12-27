//! FlateDecode for the harness.

/// Decode a zlib stream (ISO 32000-1, 7.4.4).
///
/// Decompression has to go through `oxiarc-deflate`, and the root package does
/// not list that crate as a dev-dependency yet. Until it does, a compressed
/// stream is reported instead of being skipped, so no check can pass on content
/// that was never read. With the dependency in place the body becomes
/// `oxiarc_deflate::zlib_decompress(data).map_err(|e| e.to_string())`.
pub fn inflate_zlib(data: &[u8]) -> Result<Vec<u8>, String> {
    Err(format!(
        "FlateDecode stream of {} bytes: add `oxiarc-deflate` to the dev-dependencies of the \
         root package and enable it in tests/support/flate.rs",
        data.len()
    ))
}
