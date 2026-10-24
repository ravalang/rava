# Strict entropy consumption

- `src/bitstream.rs`: track synthetic lookahead bits, distinguish failed byte reads,
  and refuse strict-mode block success after consuming synthetic data. Physical
  bytes remain available for short final Huffman codes. Saturating bit accounting
  keeps malformed input from wrapping the remaining-bit count. The commented
  development example uses a relative fixture path.
- `src/mcu.rs`, `src/mcu_prog.rs`: inherit the decoder strict-mode option and
  require every scan row before accepting its ending marker.
- `Benches.md`: describe the unbundled benchmark image as a path rather than a broken image link.

Regression coverage lives in `crates/rava-media/tests/images.rs`, including early
EOI, complete baseline/progressive JPEGs and every truncated fixture prefix.
