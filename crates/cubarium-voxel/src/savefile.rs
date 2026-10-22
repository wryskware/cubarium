//! Disk envelopes for voxel saves. Layer encoders stay raw for in-memory snapshots;
//! disk writers compress once, and layer decoders accept both new and earlier saves.

use std::borrow::Cow;
use std::io::{Read, Write};

use anyhow::{Context, Result, ensure};

/// Save compression level, measured on `save_bench`'s wide-world output.
pub const LEVEL: i32 = 1;
/// Maximum expanded file size, including concatenated frames (8 GiB).
pub const MAX_DECOMPRESSED_BYTES: u64 = 8 * 1024 * 1024 * 1024;
const MAGIC: &[u8] = &[0x28, 0xb5, 0x2f, 0xfd];

/// Compress one layer for disk. A checksum detects damaged payloads on load.
pub fn compress(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = zstd::stream::write::Encoder::new(Vec::new(), LEVEL)
        .expect("zstd save encoder initializes");
    encoder
        .include_checksum(true)
        .expect("zstd supports checksums");
    encoder
        .set_pledged_src_size(Some(bytes.len() as u64))
        .expect("save length fits zstd");
    encoder.write_all(bytes).expect("zstd encodes save bytes");
    encoder.finish().expect("zstd finishes save frame")
}

/// Expand a zstd save, or borrow a raw save without copying it. Both the declared
/// size and the actual output are bounded; unknown sizes never cause eager allocation.
pub fn decompress(bytes: &[u8]) -> Result<Cow<'_, [u8]>> {
    decompress_with_limit(bytes, MAX_DECOMPRESSED_BYTES)
}

fn decompress_with_limit(bytes: &[u8], limit: u64) -> Result<Cow<'_, [u8]>> {
    if !bytes.starts_with(MAGIC) {
        return Ok(Cow::Borrowed(bytes));
    }
    let declared = zstd::zstd_safe::get_frame_content_size(bytes)
        .map_err(|e| anyhow::anyhow!("invalid zstd save header: {e:?}"))?;
    if let Some(size) = declared {
        ensure!(
            size <= limit,
            "zstd save declares {size} bytes, exceeding limit {limit}"
        );
    }
    let mut decoder =
        zstd::stream::read::Decoder::with_buffer(bytes).context("opening zstd save")?;
    // Bound the decoder's own allocation as well as its output. Our save levels
    // need a much smaller window; 128 MiB also accommodates ordinary external zstd.
    decoder
        .window_log_max(27)
        .context("bounding zstd save window")?;
    // The writer pledges the frame's size: reserve it once rather than growing by chunks.
    let mut out = Vec::new();
    if let Some(size) = declared {
        out.try_reserve_exact(size as usize).context("allocating expanded save")?;
    }
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let remaining = limit - out.len() as u64;
        let request = (remaining.saturating_add(1)).min(chunk.len() as u64) as usize;
        let n = decoder
            .read(&mut chunk[..request])
            .context("decoding zstd save")?;
        if n == 0 {
            return Ok(Cow::Owned(out));
        }
        ensure!(
            n as u64 <= remaining,
            "zstd save output exceeds limit {limit}"
        );
        out.try_reserve(n).context("allocating expanded save")?;
        out.extend_from_slice(&chunk[..n]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compressed_bytes_round_trip_deterministically() {
        let raw = b"a saved habitat with repeated repeated repeated state";
        let compressed = compress(raw);
        assert!(compressed.starts_with(MAGIC));
        assert_eq!(compressed, compress(raw));
        assert_eq!(decompress(&compressed).unwrap().as_ref(), raw);
    }

    #[test]
    fn earlier_raw_bytes_are_borrowed() {
        for raw in [b"".as_slice(), b"raw save state", &MAGIC[..3]] {
            assert!(matches!(decompress(raw).unwrap(), Cow::Borrowed(b) if b == raw));
        }
    }

    #[test]
    fn damaged_frames_return_errors() {
        let frame = compress(b"a habitat's state");
        for len in MAGIC.len()..frame.len() {
            assert!(decompress(&frame[..len]).is_err(), "truncated at {len}");
        }
        let mut corrupt = frame;
        *corrupt.last_mut().unwrap() ^= 1;
        assert!(decompress(&corrupt).is_err());
    }

    #[test]
    fn oversized_declared_size_is_refused_before_allocation() {
        let mut frame = MAGIC.to_vec();
        frame.push(0xe0); // Single segment, eight-byte content size.
        frame.extend_from_slice(&(MAX_DECOMPRESSED_BYTES + 1).to_le_bytes());
        let err = decompress(&frame).unwrap_err();
        assert!(err.to_string().contains("declares"), "{err:#}");
    }

    #[test]
    fn unknown_sizes_and_concatenated_frames_share_the_output_limit() {
        let raw = [42; 100];
        // No pledged length: this stream has no declared output size.
        let frame = zstd::stream::encode_all(raw.as_slice(), LEVEL).unwrap();
        assert_eq!(
            zstd::zstd_safe::get_frame_content_size(&frame).unwrap(),
            None
        );
        assert!(decompress_with_limit(&frame, 99).is_err());
        assert_eq!(decompress_with_limit(&frame, 100).unwrap().as_ref(), raw);
        let frames = [compress(&raw), compress(&raw)].concat();
        assert!(decompress_with_limit(&frames, 150).is_err());
        assert_eq!(decompress_with_limit(&frames, 200).unwrap().len(), 200);
    }
}
