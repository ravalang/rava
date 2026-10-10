CommonMark 0.31.2 examples by John MacFarlane, CC BY-SA 4.0.
Source: https://spec.commonmark.org/0.31.2/spec.json
Retrieved 20 September 2026. Size 140487 bytes.
SHA256 d431b29d97b6f73e69d547109cf5081578fac931e72afe95639ebe766c1b2a20.

`support/commonmark_html.rs` is the HTML renderer from the cached primary
pulldown-cmark0.13.4 crate (`src/html.rs`). Its MIT notice is retained in the file.
Only import paths are adapted to the test module. `support/escape.rs` provides the
small writer/escaping adapter because optional pulldown-cmark-escape is not cached.
This harness exercises the primary parser and renderer separately from Rava's
safety classifications. No dependency download was needed.
