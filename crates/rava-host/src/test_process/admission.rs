//! Shared worker storage and borrowed protocol envelopes.
use super::*;
use rava_source::configuration::{ConfigurationLimit, MAX_CONFIGURATION_BYTES};
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use std::{fmt, mem::size_of};

pub(super) struct Budget {
    maximum: usize,
    used: usize,
    peak: usize,
    pub(super) limit: Option<ConfigurationLimit>,
    pub(super) spawned: bool,
}
impl Budget {
    pub(super) fn new(maximum: usize) -> Result<Self, WorkerError> {
        let mut value = Self {
            maximum: maximum.min(MAX_CONFIGURATION_BYTES),
            used: 0,
            peak: 0,
            limit: None,
            spawned: false,
        };
        value
            .reserve(size_of::<WorkerReport>())
            .map_err(|_| WorkerError::Limit(value.limit.take().unwrap()))?;
        Ok(value)
    }
    pub(super) fn reserve(&mut self, bytes: usize) -> io::Result<()> {
        let observed = self.used.saturating_add(bytes);
        if observed > self.maximum {
            self.limit.get_or_insert(ConfigurationLimit {
                resource: "test worker metadata bytes",
                maximum: self.maximum,
                observed,
            });
            return Err(io::Error::from(io::ErrorKind::OutOfMemory));
        }
        self.used = observed;
        self.peak = self.peak.max(observed);
        Ok(())
    }
    pub(super) fn remaining(&self) -> usize {
        self.maximum - self.used
    }
    pub(super) fn used(&self) -> usize {
        self.used
    }
    pub(super) fn release(&mut self, bytes: usize) {
        self.used = self
            .used
            .checked_sub(bytes)
            .expect("admitted worker allocation");
    }
    pub(super) fn buffers(&mut self, base: usize, report: &ProcessReport, decoder: &Decoder) {
        self.used = base + captures(report) + decoder.body.capacity();
        debug_assert!(self.used <= self.maximum);
    }
    pub(super) fn vector(&mut self, value: &mut Vec<u8>, length: usize) -> io::Result<()> {
        if length <= value.capacity() {
            return Ok(());
        }
        let old = value.capacity();
        // Reserve the new backing beside the old buffer during reallocation.
        self.reserve(length)?;
        value
            .try_reserve_exact(length - value.len())
            .map_err(|_| io::Error::from(io::ErrorKind::OutOfMemory))?;
        self.reserve(value.capacity().saturating_sub(length))?;
        self.release(old);
        Ok(())
    }
    pub(super) fn shape(&mut self, bytes: &[u8], identity: &ControlIdentity, shape: Shape) -> bool {
        let scratch = 3 * bytes.len().max(8);
        if self.limit.is_some() || self.reserve(scratch).is_err() {
            return false;
        }
        let valid = check(bytes, identity, shape);
        self.release(scratch);
        valid
    }
    pub(super) fn validation(&mut self, error: WorkerValidationError) -> &'static str {
        match error {
            WorkerValidationError::Invalid(message) => message,
            WorkerValidationError::Limit(limit) => {
                self.limit.get_or_insert(limit);
                "test validation exceeded its metadata allowance"
            }
        }
    }
    pub(super) fn finish(self, process: ProcessReport) -> WorkerReport {
        let metadata_bytes = size_of::<WorkerReport>() + captures(&process);
        WorkerReport {
            process,
            spawned: self.spawned,
            metadata_limit: self.limit,
            metadata_bytes,
            peak_metadata_bytes: self.peak,
        }
    }
}
fn captures(report: &ProcessReport) -> usize {
    report.stdout.prefix.capacity()
        + report.stderr.prefix.capacity()
        + report.result.as_ref().map_or(0, Vec::capacity)
        + report.preparation_failure.as_ref().map_or(0, Vec::capacity)
}
#[derive(Clone, Copy)]
pub(super) enum Shape {
    Ready,
    Preparation,
    Result,
}
const FIELDS: &[&str] = &[
    "schema",
    "version",
    "phase",
    "prepared_digest",
    "export_digest",
    "identity_profile",
    "snapshot",
    "test",
    "assertion",
    "diagnostics",
];
struct Field;
impl<'de> DeserializeSeed<'de> for Field {
    type Value = usize;
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<usize, D::Error> {
        d.deserialize_identifier(self)
    }
}
impl Visitor<'_> for Field {
    type Value = usize;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a worker envelope field")
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<usize, E> {
        FIELDS
            .iter()
            .position(|name| *name == value)
            .ok_or_else(|| E::custom("unknown worker field"))
    }
}
#[derive(Clone, Copy)]
enum Text<'a> {
    Equals(&'a str),
    Digest,
    Assertion,
    Any,
}
impl<'de> DeserializeSeed<'de> for Text<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_str(self)
    }
}
impl Visitor<'_> for Text<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("worker text")
    }
    fn visit_str<E: de::Error>(self, value: &str) -> Result<(), E> {
        let valid = match self {
            Self::Equals(expected) => value == expected,
            Self::Digest => rava_source::identity::valid_digest(value),
            Self::Assertion => matches!(value, "passed" | "failed" | "not_observed"),
            Self::Any => true,
        };
        if valid {
            Ok(())
        } else {
            Err(E::custom("worker text differs"))
        }
    }
}
struct Skip;
impl<'de> DeserializeSeed<'de> for Skip {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Skip {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_bool<E: de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_f64<E: de::Error>(self, _: f64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E: de::Error>(self, _: &str) -> Result<(), E> {
        Ok(())
    }
    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_none<E: de::Error>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<(), A::Error> {
        while sequence.next_element_seed(Skip)?.is_some() {}
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<(), A::Error> {
        while object.next_key_seed(Text::Any)?.is_some() {
            object.next_value_seed(Skip)?;
        }
        Ok(())
    }
}
struct Array;
impl<'de> DeserializeSeed<'de> for Array {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_seq(Skip)
    }
}
struct Envelope<'a> {
    identity: &'a ControlIdentity,
    shape: Shape,
}
impl<'de> Visitor<'de> for Envelope<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a closed worker envelope")
    }
    fn visit_map<A: MapAccess<'de>>(self, mut object: A) -> Result<(), A::Error> {
        let mut seen = 0u16;
        let mut version = 0u32;
        while let Some(field) = object.next_key_seed(Field)? {
            if seen & (1 << field) != 0 {
                return Err(de::Error::custom("duplicate worker field"));
            }
            seen |= 1 << field;
            match field {
                0 => object.next_value_seed(Text::Equals(match self.shape {
                    Shape::Ready => "rava.test-control",
                    Shape::Preparation => "rava.test-preparation",
                    Shape::Result => "rava.test-result",
                }))?,
                1 => version = object.next_value()?,
                2 => object.next_value_seed(Text::Equals("ready"))?,
                3 => object.next_value_seed(Text::Equals(&self.identity.prepared_digest))?,
                4 => object.next_value_seed(Text::Equals(&self.identity.export_digest))?,
                5 => object.next_value_seed(Text::Equals("resolved-v2"))?,
                6 => object.next_value_seed(Text::Digest)?,
                7 => object.next_value_seed(Skip)?,
                8 => object.next_value_seed(Text::Assertion)?,
                9 => object.next_value_seed(Array)?,
                _ => unreachable!(),
            }
        }
        let mut expected = match self.shape {
            Shape::Ready => 0b0000011111,
            Shape::Preparation => 0b1000011011,
            Shape::Result => 0b1110010011,
        };
        let valid_version = match self.shape {
            Shape::Ready => version == 1,
            _ if version == 2 => {
                expected |= (1 << 5) | (1 << 6);
                true
            }
            _ => version == 1,
        };
        if valid_version && seen == expected {
            Ok(())
        } else {
            Err(de::Error::custom("worker envelope shape differs"))
        }
    }
}
pub(super) fn check(bytes: &[u8], identity: &ControlIdentity, shape: Shape) -> bool {
    if bytes.is_empty()
        || bytes.len()
            > if matches!(shape, Shape::Ready) {
                CONTROL_LIMIT
            } else {
                STATE_LIMIT
            }
    {
        return false;
    }
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    de::Deserializer::deserialize_map(&mut reader, Envelope { identity, shape }).is_ok()
        && reader.end().is_ok()
}

pub(super) struct ControlBytes {
    bytes: [u8; CONTROL_LIMIT],
    length: usize,
}
impl fmt::Write for ControlBytes {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        let end = self
            .length
            .checked_add(text.len())
            .filter(|end| *end <= self.bytes.len())
            .ok_or(fmt::Error)?;
        self.bytes[self.length..end].copy_from_slice(text.as_bytes());
        self.length = end;
        Ok(())
    }
}
impl ControlBytes {
    pub(super) fn start(identity: &ControlIdentity) -> io::Result<Self> {
        use fmt::Write;
        if !identity_valid(identity) {
            return Err(invalid("invalid control identity"));
        }
        let mut value = Self {
            bytes: [0; CONTROL_LIMIT],
            length: 0,
        };
        writeln!(&mut value, "{{\"export_digest\":\"{}\",\"phase\":\"start\",\"prepared_digest\":\"{}\",\"schema\":\"rava.test-control\",\"version\":1}}", identity.export_digest, identity.prepared_digest).map_err(|_| invalid("control storage"))?;
        Ok(value)
    }
    pub(super) fn bytes(&self) -> &[u8] {
        &self.bytes[..self.length]
    }
}
