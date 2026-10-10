//! Borrowed canonical records with admission before allocation.
use super::inputs::{CapturedLocalFile, LocalMetadataBudget, canonical_string_bytes};
use crate::package::{diagnostics as d, external::Digest};
use rava_source::{Diagnostic, SourceSnapshot, Span, canonical::Error};
use sha2::{Digest as _, Sha256};
use std::mem::size_of;

/// Count A's borrowed accounting records. Their container headers are admitted
/// separately by the capture owner; this walk allocates no JSON projection.
pub(super) fn serialized_len<T: serde::Serialize>(
    record: &T,
    maximum: usize,
    origin: Option<Span>,
) -> Result<usize, Diagnostic> {
    use std::io::{self, Write};
    struct Ascii;
    impl serde_json::ser::Formatter for Ascii {
        fn write_string_fragment<W: ?Sized + Write>(
            &mut self,
            writer: &mut W,
            fragment: &str,
        ) -> io::Result<()> {
            for c in fragment.chars() {
                if c.is_ascii() {
                    writer.write_all(&[c as u8])?;
                } else {
                    for _ in 0..c.len_utf16() {
                        writer.write_all(b"\\u0000")?;
                    }
                }
            }
            Ok(())
        }
    }
    struct Count {
        length: usize,
        maximum: usize,
    }
    impl Write for Count {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            self.length = self.length.saturating_add(bytes.len());
            if self.length > self.maximum {
                return Err(io::Error::other("local metadata allowance exceeded"));
            }
            Ok(bytes.len())
        }
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
        }
    }
    let mut count = Count { length: 0, maximum };
    if record
        .serialize(&mut serde_json::Serializer::with_formatter(
            &mut count, Ascii,
        ))
        .is_err()
        || count.write_all(b"\n").is_err()
    {
        return Err(d::limit(
            "local canonical metadata bytes",
            maximum as u64,
            maximum.saturating_add(1) as u64,
            origin,
        ));
    }
    Ok(count.length)
}

/// Records write borrowed fields directly; the same walk measures and encodes.
pub(crate) trait Record {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error>;
}
impl<T: Record + ?Sized> Record for &T {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        T::write(*self, writer)
    }
}
impl Record for str {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.string(self)
    }
}
impl Record for String {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.string(self)
    }
}
impl<T: Record> Record for Option<T> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self {
            Some(value) => value.write(writer),
            None => writer.bytes(b"null"),
        }
    }
}
impl<T: Record> Record for [T] {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.array(self)
    }
}
impl<T: Record> Record for Vec<T> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        self.as_slice().write(writer)
    }
}
impl Record for bool {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.bytes(if *self { b"true" } else { b"false" })
    }
}
impl Record for u64 {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        let mut digits = [0u8; 20];
        let mut start = digits.len();
        let mut value = *self;
        loop {
            start -= 1;
            digits[start] = b'0' + (value % 10) as u8;
            value /= 10;
            if value == 0 {
                break;
            }
        }
        writer.bytes(&digits[start..])
    }
}

pub(crate) struct Envelope<'a, T> {
    schema: &'a str,
    value: T,
}
impl<'a, T> Envelope<'a, T> {
    pub(crate) fn new(schema: &'a str, value: T) -> Self {
        Self { schema, value }
    }
}
impl<T: Record> Record for Envelope<'_, T> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("schema", &self.schema),
            ("value", &self.value),
            ("version", &1u64),
        ])
    }
}

pub(crate) struct Writer<'a> {
    output: Option<&'a mut Vec<u8>>,
    length: usize,
    maximum: usize,
}
impl Writer<'_> {
    pub(crate) fn bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.length = self
            .length
            .checked_add(bytes.len())
            .filter(|length| *length <= self.maximum)
            .ok_or(Error::Limit)?;
        if let Some(output) = self.output.as_mut() {
            // canonical() admitted and fallibly reserved this exact document.
            if bytes.len() > output.capacity() - output.len() {
                return Err(Error::Limit);
            }
            output.extend_from_slice(bytes);
        }
        Ok(())
    }
    pub(crate) fn string(&mut self, text: &str) -> Result<(), Error> {
        self.bytes(b"\"")?;
        for character in text.chars() {
            match character {
                '"' => self.bytes(b"\\\"")?,
                '\\' => self.bytes(b"\\\\")?,
                '\u{8}' => self.bytes(b"\\b")?,
                '\u{c}' => self.bytes(b"\\f")?,
                '\n' => self.bytes(b"\\n")?,
                '\r' => self.bytes(b"\\r")?,
                '\t' => self.bytes(b"\\t")?,
                ' '..='\u{7f}' => self.bytes(&[character as u8])?,
                _ => {
                    for unit in character.encode_utf16(&mut [0; 2]) {
                        const HEX: &[u8; 16] = b"0123456789abcdef";
                        self.bytes(&[
                            b'\\',
                            b'u',
                            HEX[(*unit >> 12) as usize],
                            HEX[(*unit >> 8 & 15) as usize],
                            HEX[(*unit >> 4 & 15) as usize],
                            HEX[(*unit & 15) as usize],
                        ])?;
                    }
                }
            }
        }
        self.bytes(b"\"")
    }
    pub(crate) fn object(&mut self, fields: &[(&str, &dyn Record)]) -> Result<(), Error> {
        self.bytes(b"{")?;
        let mut previous = None;
        for (key, value) in fields {
            if !key.is_ascii() || previous.is_some_and(|last: &str| last >= *key) {
                return Err(Error::Key);
            }
            if previous.is_some() {
                self.bytes(b",")?;
            }
            self.string(key)?;
            self.bytes(b":")?;
            value.write(self)?;
            previous = Some(*key);
        }
        self.bytes(b"}")
    }
    pub(crate) fn array<T: Record>(
        &mut self,
        values: impl IntoIterator<Item = T>,
    ) -> Result<(), Error> {
        self.bytes(b"[")?;
        for (index, value) in values.into_iter().enumerate() {
            if index != 0 {
                self.bytes(b",")?;
            }
            value.write(self)?;
        }
        self.bytes(b"]")
    }
}

pub(crate) fn measured_len(
    record: &impl Record,
    maximum: usize,
    origin: Option<Span>,
) -> Result<usize, Diagnostic> {
    let mut writer = Writer {
        output: None,
        length: 0,
        maximum,
    };
    match record.write(&mut writer).and_then(|()| writer.bytes(b"\n")) {
        Ok(()) => Ok(writer.length),
        Err(Error::Limit) => Err(d::limit(
            "local canonical metadata bytes",
            maximum as u64,
            maximum.saturating_add(1) as u64,
            origin,
        )),
        Err(_) => Err(invalid(
            "The local identity record cannot be encoded canonically.",
            origin,
        )),
    }
}

pub(crate) fn canonical(
    record: &impl Record,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<Vec<u8>, Diagnostic> {
    let length = measured_len(record, budget.remaining(), origin)?;
    let mut bytes = vector::<u8>(length, budget, origin)?;
    let mut writer = Writer {
        output: Some(&mut bytes),
        length: 0,
        maximum: length,
    };
    record
        .write(&mut writer)
        .and_then(|()| writer.bytes(b"\n"))
        .map_err(|_| {
            invalid(
                "The local identity record cannot be encoded canonically.",
                origin,
            )
        })?;
    if bytes.len() != length {
        return Err(invalid(
            "The local identity record changed while encoding.",
            origin,
        ));
    }
    Ok(bytes)
}

pub(crate) fn storage<T>(capacity: usize) -> usize {
    size_of::<Vec<T>>().saturating_add(capacity.saturating_mul(size_of::<T>()))
}
pub(crate) fn vector<T>(
    capacity: usize,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<Vec<T>, Diagnostic> {
    budget.reserve(storage::<T>(capacity), origin)?;
    let mut values = Vec::new();
    values
        .try_reserve_exact(capacity)
        .map_err(|_| allocation(origin))?;
    budget.reserve(
        values
            .capacity()
            .saturating_sub(capacity)
            .saturating_mul(size_of::<T>()),
        origin,
    )?;
    Ok(values)
}
pub(super) fn push<T>(
    values: &mut Vec<T>,
    value: T,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<(), Diagnostic> {
    reserve_next(values, budget, origin)?;
    values.push(value);
    Ok(())
}
pub(super) fn reserve_next<T>(
    values: &mut Vec<T>,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<(), Diagnostic> {
    if values.len() == values.capacity() {
        let old = values.capacity().saturating_mul(size_of::<T>());
        // Admit a new allocation while the old vector may still coexist with it.
        budget.reserve(old.saturating_add(size_of::<T>()), origin)?;
        values
            .try_reserve_exact(1)
            .map_err(|_| allocation(origin))?;
        budget.release(old);
    }
    Ok(())
}
/// Check a complete borrowed record before its independently charged fields are
/// copied. The builder then transfers each field into the retained usage ledger.
pub(super) fn preflight(
    bytes: usize,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<(), Diagnostic> {
    budget.reserve(bytes, origin)?;
    budget.release(bytes);
    Ok(())
}
pub(crate) fn copy_string(
    text: &str,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<String, Diagnostic> {
    budget.reserve(canonical_string_bytes(text), origin)?;
    let mut value = String::new();
    value
        .try_reserve_exact(text.len())
        .map_err(|_| allocation(origin))?;
    value.push_str(text);
    Ok(value)
}
pub(super) fn copy_digest(
    digest: &Digest,
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<Digest, Diagnostic> {
    Digest::try_from(copy_string(digest.as_str(), budget, origin)?)
        .map_err(|_| invalid("The retained digest must be valid SHA-256.", origin))
}
fn hexadecimal(bytes: &[u8]) -> [u8; 64] {
    let digest = Sha256::digest(bytes);
    let mut output = [0; 64];
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (index, byte) in digest.iter().copied().enumerate() {
        output[index * 2] = HEX[(byte >> 4) as usize];
        output[index * 2 + 1] = HEX[(byte & 15) as usize];
    }
    output
}
#[cfg(test)]
pub(super) fn hash(bytes: &[u8]) -> Digest {
    Digest::parse(std::str::from_utf8(&hexadecimal(bytes)).expect("hexadecimal is ASCII"))
        .expect("SHA-256 emits 64 lowercase hexadecimal characters")
}
pub(crate) fn admitted_hash(
    bytes: &[u8],
    budget: &mut LocalMetadataBudget,
    origin: Option<Span>,
) -> Result<Digest, Diagnostic> {
    budget.reserve(66, origin)?;
    hash_into_reserved(bytes, origin)
}
pub(super) fn hash_into_reserved(bytes: &[u8], origin: Option<Span>) -> Result<Digest, Diagnostic> {
    let hex = hexadecimal(bytes);
    let mut text = String::new();
    text.try_reserve_exact(hex.len())
        .map_err(|_| allocation(origin))?;
    text.push_str(std::str::from_utf8(&hex).expect("hexadecimal is ASCII"));
    Digest::try_from(text)
        .map_err(|_| invalid("The computed digest must be valid SHA-256.", origin))
}

pub(super) struct FileRow<'a>(&'a CapturedLocalFile);
impl<'a> From<&'a CapturedLocalFile> for FileRow<'a> {
    fn from(file: &'a CapturedLocalFile) -> Self {
        Self(file)
    }
}
impl Record for FileRow<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("digest", &self.0.digest().as_str()),
            ("length", &self.0.length()),
            ("path", &self.0.path().as_str()),
        ])
    }
}
pub(crate) struct Files<'a>(pub &'a [CapturedLocalFile]);
impl Record for Files<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.array(self.0.iter().map(FileRow::from))
    }
}

/// One path/length/digest row of a package's identity files.
pub(crate) struct IdentityRow<'a> {
    pub path: &'a str,
    pub length: u64,
    pub digest: &'a Digest,
}
impl Record for IdentityRow<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("digest", &self.digest.as_str()),
            ("length", &self.length),
            ("path", &self.path),
        ])
    }
}
/// The sorted union of mapped modules and native inputs (Design 61 section 2).
/// Without native inputs it is exactly the module rows.
pub(crate) fn identity_rows<'a>(
    modules: &'a [CapturedLocalFile],
    native: &'a [super::inputs::CapturedNativeFile],
) -> Vec<IdentityRow<'a>> {
    let mut rows: Vec<IdentityRow<'a>> = modules
        .iter()
        .map(|file| IdentityRow {
            path: file.path().as_str(),
            length: file.length(),
            digest: file.digest(),
        })
        .chain(native.iter().map(|file| IdentityRow {
            path: file.path().as_str(),
            length: file.length(),
            digest: file.digest(),
        }))
        .collect();
    rows.sort_unstable_by(|left, right| left.path.cmp(right.path));
    rows
}
pub(crate) struct IdentityFiles<'a> {
    pub modules: &'a [CapturedLocalFile],
    pub native: &'a [super::inputs::CapturedNativeFile],
}
impl Record for IdentityFiles<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.array(identity_rows(self.modules, self.native))
    }
}

pub(super) fn original_input(
    manifest: &SourceSnapshot,
    files: &[CapturedLocalFile],
    native: &[super::inputs::CapturedNativeFile],
    budget: &mut LocalMetadataBudget,
) -> Result<Digest, Diagnostic> {
    struct OriginalManifest<'a> {
        length: u64,
        digest: &'a str,
    }
    impl Record for OriginalManifest<'_> {
        fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
            writer.object(&[("digest", &self.digest), ("length", &self.length)])
        }
    }
    struct Input<'a> {
        manifest: OriginalManifest<'a>,
        files: IdentityFiles<'a>,
    }
    impl Record for Input<'_> {
        fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
            writer.object(&[("files", &self.files), ("manifest", &self.manifest)])
        }
    }
    let origin = manifest.span(0..0).ok();
    let digest = hexadecimal(manifest.text().as_bytes());
    let bytes = canonical(
        &Envelope::new(
            "rava.local-input",
            Input {
                manifest: OriginalManifest {
                    length: manifest.text().len() as u64,
                    digest: std::str::from_utf8(&digest).expect("hexadecimal is ASCII"),
                },
                files: IdentityFiles {
                    modules: files,
                    native,
                },
            },
        ),
        budget,
        origin,
    )?;
    // A already admitted the retained node digest before calling this helper.
    let digest = hash_into_reserved(&bytes, origin)?;
    let bytes_storage = storage::<u8>(bytes.capacity());
    drop(bytes);
    budget.release(bytes_storage);
    Ok(digest)
}

pub(super) fn allocation(origin: Option<Span>) -> Diagnostic {
    invalid(
        "The host could not reserve storage for the local identity graph.",
        origin,
    )
}
pub(super) fn invalid(message: &str, origin: Option<Span>) -> Diagnostic {
    super::diagnostics::input(
        None,
        origin,
        "identify the retained local package graph",
        message,
    )
}
