//! Allocation-free canonical walks for shared package records.
use super::{
    Digest, InputError, Instance, InstanceDependency, MAX_DIRECT_EDGES, MAX_MANIFEST_BYTES,
    ModuleId, ModuleOwner, SemanticContext, Version,
};
use crate::canonical::Error;
use sha2::{Digest as _, Sha256};
/// Records write borrowed fields directly; the same walk measures and encodes.
pub trait Record {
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
impl Record for bool {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.bytes(if *self { b"true" } else { b"false" })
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

pub struct Writer<'a> {
    output: Option<&'a mut Vec<u8>>,
    hash: Option<Sha256>,
    length: usize,
    maximum: usize,
}
impl Writer<'_> {
    pub fn bytes(&mut self, bytes: &[u8]) -> Result<(), Error> {
        self.length = self
            .length
            .checked_add(bytes.len())
            .filter(|length| *length <= self.maximum)
            .ok_or(Error::Limit)?;
        if let Some(hash) = self.hash.as_mut() {
            hash.update(bytes);
        }
        if let Some(output) = self.output.as_mut() {
            // canonical() admitted and fallibly reserved this exact document.
            if bytes.len() > output.capacity() - output.len() {
                return Err(Error::Limit);
            }
            output.extend_from_slice(bytes);
        }
        Ok(())
    }
    pub fn string(&mut self, text: &str) -> Result<(), Error> {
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
    pub fn object(&mut self, fields: &[(&str, &dyn Record)]) -> Result<(), Error> {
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
    pub fn array<T: Record>(&mut self, values: impl IntoIterator<Item = T>) -> Result<(), Error> {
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

impl Record for SemanticContext {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("language_profile", &self.language_profile.as_str()),
            (
                "standard_bundle_digest",
                &self.standard_bundle_digest.as_ref().map(Digest::as_str),
            ),
        ])
    }
}
struct VersionRecord<'a>(&'a Version);
impl Record for VersionRecord<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        struct Text<'a, 'b>(&'a mut Writer<'b>);
        impl std::fmt::Write for Text<'_, '_> {
            fn write_str(&mut self, value: &str) -> std::fmt::Result {
                self.0.bytes(value.as_bytes()).map_err(|_| std::fmt::Error)
            }
        }
        writer.bytes(b"\"")?;
        std::fmt::write(&mut Text(writer), format_args!("{}", self.0)).map_err(|_| Error::Limit)?;
        writer.bytes(b"\"")
    }
}
impl Record for super::PackageId {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("package_key", &self.package_key.as_str()),
            ("source_id", &self.source_id.as_str()),
        ])
    }
}
impl Record for super::ReleaseId {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("content_digest", &self.content_digest.as_str()),
            ("package", &self.package),
            ("version", &VersionRecord(&self.version)),
        ])
    }
}
impl Record for InstanceDependency {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[
            ("alias", &self.alias.as_str()),
            ("instance", &self.instance.as_str()),
        ])
    }
}
struct OrderedInstance<'a> {
    instance: &'a Instance,
    dependencies: &'a [Option<&'a InstanceDependency>],
}
impl Record for OrderedInstance<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self.instance {
            Instance::Local {
                local_content_digest,
                semantic_context,
                ..
            } => writer.object(&[
                ("dependencies", &self.dependencies),
                ("kind", &"local"),
                ("local_content_digest", &local_content_digest.as_str()),
                ("semantic_context", semantic_context),
            ]),
            Instance::Published {
                release,
                semantic_context,
                ..
            } => writer.object(&[
                ("dependencies", &self.dependencies),
                ("kind", &"published"),
                ("release", release),
                ("semantic_context", semantic_context),
            ]),
        }
    }
}
impl Record for ModuleId {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        writer.object(&[("domain", &self.domain.as_str()), ("owner", &self.owner)])
    }
}
impl Record for ModuleOwner {
    fn write(&self, writer: &mut Writer<'_>) -> Result<(), Error> {
        match self {
            Self::Local { instance } => {
                writer.object(&[("instance", &instance.as_str()), ("kind", &"local")])
            }
            Self::Published { instance } => {
                writer.object(&[("instance", &instance.as_str()), ("kind", &"published")])
            }
            Self::Standard { bundle_digest } => writer.object(&[
                ("bundle_digest", &bundle_digest.as_str()),
                ("kind", &"standard"),
            ]),
        }
    }
}
fn ordered<'a>(
    instance: &'a Instance,
    output: &mut [Option<&'a InstanceDependency>; MAX_DIRECT_EDGES],
) -> Result<usize, InputError> {
    let context = instance.semantic_context();
    if context.language_profile.is_empty() || context.language_profile.len() > 4096 {
        return Err(InputError("invalid language profile"));
    }
    let dependencies = instance.dependencies();
    if dependencies.len() > MAX_DIRECT_EDGES {
        return Err(InputError("too many instance dependencies"));
    }
    for (index, value) in dependencies.iter().enumerate() {
        if dependencies[..index].iter().any(|other| {
            other
                .alias
                .as_str()
                .eq_ignore_ascii_case(value.alias.as_str())
        }) {
            return Err(InputError("colliding instance dependency aliases"));
        }
        output[index] = Some(value);
    }
    output[..dependencies.len()].sort_unstable_by(|a, b| a.unwrap().alias.cmp(&b.unwrap().alias));
    Ok(dependencies.len())
}
pub fn measured_len(record: &impl Record, maximum: usize) -> Result<usize, InputError> {
    let mut writer = Writer {
        output: None,
        hash: None,
        length: 0,
        maximum,
    };
    record
        .write(&mut writer)
        .and_then(|()| writer.bytes(b"\n"))
        .map_err(|_| InputError("canonical package record exceeds its bound or shape"))?;
    Ok(writer.length)
}
pub(crate) fn bytes(record: &impl Record, maximum: usize) -> Result<Vec<u8>, InputError> {
    let size = measured_len(record, maximum)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(size)
        .map_err(|_| InputError("cannot allocate canonical package bytes"))?;
    let mut writer = Writer {
        output: Some(&mut output),
        hash: None,
        length: 0,
        maximum: size,
    };
    record
        .write(&mut writer)
        .and_then(|()| writer.bytes(b"\n"))
        .map_err(|_| InputError("canonical package record changed during encoding"))?;
    Ok(output)
}
pub(crate) fn hexadecimal(value: impl AsRef<[u8]>) -> [u8; 64] {
    hexadecimal_hash(&Sha256::digest(value.as_ref()))
}
fn hexadecimal_hash(digest: &[u8]) -> [u8; 64] {
    let mut result = [0u8; 64];
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for (index, byte) in digest.iter().copied().enumerate() {
        result[index * 2] = HEX[(byte >> 4) as usize];
        result[index * 2 + 1] = HEX[(byte & 15) as usize];
    }
    result
}
pub(crate) fn instance_hash(instance: &Instance) -> Result<[u8; 64], InputError> {
    let mut dependencies = [None; MAX_DIRECT_EDGES];
    let length = ordered(instance, &mut dependencies)?;
    let envelope = Envelope::new(
        "rava.package-instance",
        OrderedInstance {
            instance,
            dependencies: &dependencies[..length],
        },
    );
    let length = measured_len(&envelope, MAX_MANIFEST_BYTES)?;
    let mut writer = Writer {
        output: None,
        hash: Some(Sha256::new()),
        length: 0,
        maximum: length,
    };
    envelope
        .write(&mut writer)
        .and_then(|()| writer.bytes(b"\n"))
        .map_err(|_| InputError("canonical instance cannot be hashed"))?;
    Ok(hexadecimal_hash(&writer.hash.unwrap().finalize()))
}

pub(crate) fn instance_scratch_bytes() -> usize {
    std::mem::size_of::<[Option<&InstanceDependency>; MAX_DIRECT_EDGES]>()
        + std::mem::size_of::<Writer<'_>>()
        + std::mem::size_of::<Envelope<'_, OrderedInstance<'_>>>()
        + 64
}

/// Stream a bounded canonical record into SHA-256, including its final LF.
pub fn record_hash(record: &impl Record, maximum: usize) -> Result<[u8; 64], InputError> {
    let length = measured_len(record, maximum)?;
    let mut writer = Writer {
        output: None,
        hash: Some(Sha256::new()),
        length: 0,
        maximum: length,
    };
    record
        .write(&mut writer)
        .and_then(|()| writer.bytes(b"\n"))
        .map_err(|_| InputError("canonical record changed during hashing"))?;
    if writer.length != length {
        return Err(InputError("canonical record changed during hashing"));
    }
    Ok(hexadecimal_hash(&writer.hash.unwrap().finalize()))
}

/// Reserve all returned capacity in the caller's live ledger before emission.
pub fn encode_with_reservation(
    record: &impl Record,
    maximum: usize,
    mut reserve: impl FnMut(usize) -> Result<(), InputError>,
) -> Result<Vec<u8>, InputError> {
    let length = measured_len(record, maximum)?;
    reserve(length)?;
    let mut output = Vec::new();
    output
        .try_reserve_exact(length)
        .map_err(|_| InputError("cannot allocate canonical record bytes"))?;
    reserve(output.capacity().saturating_sub(length))?;
    let mut writer = Writer {
        output: Some(&mut output),
        hash: None,
        length: 0,
        maximum: length,
    };
    record
        .write(&mut writer)
        .and_then(|()| writer.bytes(b"\n"))
        .map_err(|_| InputError("canonical record changed during encoding"))?;
    if writer.length != length {
        return Err(InputError("canonical record changed during encoding"));
    }
    Ok(output)
}
