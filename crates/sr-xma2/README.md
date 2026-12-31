# sr-xma2

Pure Rust, bounds-checked XMA1/XMA2 packet framing and PCM `i16` output for the
Saints Row audio path. The crate has no runtime dependencies beyond `thiserror`.

## API

`XmaDecoder::new(channels, sample_rate)` creates a stateful decoder.
`decode_stream(&[u8])` accepts a whole XMA stream and returns interleaved PCM16;
`decode_stream_version` selects XMA1 or XMA2 framing explicitly. `decode_packet`
accepts one 2048-byte transport packet and preserves decoder overlap state.

## Evidence and status

Verified against the project research and existing parser: XMA packets are
2048 bytes, XMA2 has a 32-bit header with frame count/first-frame offset/skip,
frames use a 15-bit length, XMA2 streams are packet-chain interleaved, and a
decoded frame represents 512 samples with 128-sample subframes. All reads are
checked and malformed input returns `XmaError`.

The packet router, MSB-first reader, stateful overlap path, scale-band data,
and compact canonical Huffman tables are implemented here. The WMA-Pro tables
and frame syntax are not yet validated against a reference decoder; the frame
coefficient path is therefore a provisional decoder and must be compared with
FFmpeg/vgmstream before adoption. In particular, channel decorrelation,
encoder-specific tile modes, exact XMA padding, and loop warm-up still need
reference vectors. The README intentionally records this open issue rather
than claiming bit-exact output.

## Testing

The unit tests are synthetic and only check error safety. A real-data test
should be added by the adopting agent once the reference XMA codebook tables
are ported: open `real_foley_memory.vpp_xbox2` through `sr_formats::vpp::Archive`,
read an `.xwb` entry, decode it, and write a RIFF/WAVE file under `stilwater/out`.
The crate itself does not perform filesystem I/O during decoding.
