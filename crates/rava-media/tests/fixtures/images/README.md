# Image validation fixtures

These fixtures contain a 4 × 4 red square and no user content. PNG, JPEG and GIF use FFmpeg's
`color=c=red:s=4x4:r=1` input and one frame with the `png`, `mjpeg` and `gif` encoders.
WebP uses `cwebp -lossless square.png -o square.webp`.

The test suite derives truncated prefixes, trailing data and invalid fields from these files.
The encoder commands are fixture preparation tools; runtime validation uses the admitted Rust
codecs and never starts an external process.

Additional codec regressions: `lossy.webp` uses cwebp quality 80 on square.png.
`alpha.webp` uses cwebp quality 80 on a generated 4x4 RGBA image with pixels
(0, 0, 255, 128). `animated.webp` combines square.png and that RGBA image using
img2webp lossless, with 500ms frames. `progressive.jpg` is jpegtran's progressive
rewrite of square.jpg. These fixtures contain no user images.
