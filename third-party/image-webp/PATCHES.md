# Bounded WebP decoding

- `src/decoder.rs`, `src/extended.rs`: propagate the caller's entropy-table
  allowance through image, animation and compressed-alpha lossless decoders.
- `src/lossless.rs`, `src/huffman.rs`: admit all five Huffman trees and group
  storage before construction, including auxiliary streams, and reserve the
  group array exactly. The bound follows the maximum alphabets and table sizes.
- `src/vp8.rs`: compare embedded dimensions before plane allocation, validate
  partition lengths against their enclosing payload before allocating, read the
  final partition directly, and reserve macroblocks exactly.

Rava's container preflight validates every frame and admits simultaneous pixel,
frame, canvas and codec workspace before invoking this backend. Regressions are
in `crates/rava-media/tests/images.rs`.
