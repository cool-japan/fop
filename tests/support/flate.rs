//! FlateDecode for the harness.

/// Decode a zlib stream (ISO 32000-1, 7.4.4).
///
/// A damaged stream is an error, never empty content, so no check can pass on
/// text that was not read.
pub fn inflate_zlib(data: &[u8]) -> Result<Vec<u8>, String> {
    oxiarc_deflate::zlib_decompress(data)
        .map_err(|e| format!("FlateDecode stream of {} bytes: {e}", data.len()))
}
