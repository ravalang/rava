//! Small test-only writer adapter for the cached primary CommonMark renderer.
pub trait StrWrite {
    type Error;
    fn write_str(&mut self, s: &str) -> Result<(), Self::Error>;
    fn write_fmt(&mut self, args: std::fmt::Arguments<'_>) -> Result<(), Self::Error> {
        self.write_str(&args.to_string())
    }
    fn write_char(&mut self, c: char) -> Result<(), Self::Error> {
        self.write_str(c.encode_utf8(&mut [0; 4]))
    }
}
pub struct FmtWriter<W>(pub W);
impl<W: std::fmt::Write> StrWrite for FmtWriter<W> {
    type Error = std::fmt::Error;
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0.write_str(s)
    }
}
pub struct IoWriter<W>(pub W);
impl<W: std::io::Write> StrWrite for IoWriter<W> {
    type Error = std::io::Error;
    fn write_str(&mut self, s: &str) -> std::io::Result<()> {
        self.0.write_all(s.as_bytes())
    }
}
pub fn escape_html<W: StrWrite>(out: &mut W, text: &str) -> Result<(), W::Error> {
    for c in text.chars() {
        match c {
            '&' => out.write_str("&amp;")?,
            '<' => out.write_str("&lt;")?,
            '>' => out.write_str("&gt;")?,
            '"' => out.write_str("&quot;")?,
            _ => out.write_char(c)?,
        }
    }
    Ok(())
}
pub fn escape_html_body_text<W: StrWrite>(out: &mut W, text: &str) -> Result<(), W::Error> {
    escape_html(out, text)
}
pub fn escape_href<W: StrWrite>(out: &mut W, text: &str) -> Result<(), W::Error> {
    for b in text.bytes() {
        if b == b'&' {
            out.write_str("&amp;")?;
        } else if b == b'\'' {
            out.write_str("&#x27;")?;
        } else if b.is_ascii_alphanumeric() || b"!#$%()*+,-./:;=?@_~".contains(&b) {
            out.write_char(b as char)?;
        } else {
            out.write_str(&format!("%{b:02X}"))?;
        }
    }
    Ok(())
}
