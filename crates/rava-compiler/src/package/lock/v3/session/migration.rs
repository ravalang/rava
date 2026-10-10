//! Explicit migration validates the entire original v1/v2 scope before v3 capture.
use super::*;
use serde::de::{self, DeserializeSeed, MapAccess, SeqAccess, Visitor};
use serde_json::Value as Json;
use std::fmt;
mod legacy;
pub(super) use legacy::Legacy;

pub(super) fn validate(
    start: &Start,
    path: &Path,
    standard: &StandardContext,
) -> Result<Legacy, PackageError> {
    let fail = |detail| start.failure(invalid(start.at(), detail));
    let bytes = start
        .baseline
        .bytes()
        .ok_or_else(|| fail("Lock migration requires an existing v1 or v2 lock."))?;
    if bytes.len() > super::super::super::MAX_LOCK_BYTES {
        return Err(fail("The previous lock exceeds its v1/v2 byte limit."));
    }
    // The ordinary loader preserves the complete project-v1 source and manifest
    // contract. Dependencies and build rows enter after this migration completes.
    let legacy = legacy::capture(path, standard, start.retained)?;
    let package = &legacy.package;
    start.compare(package).map_err(|e| start.failure(e))?;
    let program = package
        .compile_with_retained(None, 0)
        .map_err(|e| with_package(package, e))?;
    let (expected, output_bytes) = package
        .legacy_lock_data_with_retained(&program, 0)
        .map_err(|e| with_package(package, vec![e]))?;
    if !matches!(
        expected.get("lock_version").and_then(Json::as_u64),
        Some(1 | 2)
    ) {
        return Err(fail(
            "Explicit migration expects a project-v1 lock with schema 1 or 2.",
        ));
    }
    // Streaming comparison borrows the generated contract. Map keys must each
    // occur exactly once; reordered keys and harmless whitespace remain valid.
    let controls = (128 + 1)
        * (size_of::<Matches<'_>>() + size_of::<Keys<'_>>() + size_of::<[u64; 4]>())
        + bytes.len(); // serde's bounded decoded-string scratch
    let program_bytes = program.concepts().map_or(0, |concepts| {
        concepts.ownership().metadata_bytes() + 2 * size_of::<usize>()
    });
    let mut budget = LocalMetadataBudget::from_retained(
        package
            .metadata_bytes()
            .saturating_add(output_bytes)
            .saturating_add(program_bytes),
        start.at(),
    )
    .map_err(|e| start.failure(e))?;
    budget
        .reserve(controls, start.at())
        .map_err(|e| start.failure(e))?;
    let mut parser = serde_json::Deserializer::from_slice(bytes);
    Matches(&expected).deserialize(&mut parser).and_then(|()| parser.end())
        .map_err(|_| fail("The previous lock differs from its current project inputs. Restore its recorded sources and profiles before migrating."))?;
    drop(parser);
    budget.release(controls);
    legacy
        .revalidate(output_bytes + program_bytes)
        .map_err(|e| start.failure(e))?;
    // The captured baseline remains owned by Start until its guarded v3 publish.
    start
        .baseline
        .revalidate()
        .map_err(|e| start.failure(host_error(path, e)))?;
    Ok(legacy)
}

struct Matches<'a>(&'a Json);
fn mismatch<E: de::Error>() -> E {
    E::custom("the value differs from the retained legacy contract")
}
impl<'de> DeserializeSeed<'de> for Matches<'_> {
    type Value = ();
    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<(), D::Error> {
        deserializer.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Matches<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("the complete recorded legacy lock value")
    }
    fn visit_unit<E: de::Error>(self) -> Result<(), E> {
        if self.0.is_null() {
            Ok(())
        } else {
            Err(mismatch())
        }
    }
    fn visit_bool<E: de::Error>(self, v: bool) -> Result<(), E> {
        if self.0.as_bool() == Some(v) {
            Ok(())
        } else {
            Err(mismatch())
        }
    }
    fn visit_u64<E: de::Error>(self, v: u64) -> Result<(), E> {
        if self.0.as_u64() == Some(v) {
            Ok(())
        } else {
            Err(mismatch())
        }
    }
    fn visit_i64<E: de::Error>(self, v: i64) -> Result<(), E> {
        if self.0.as_i64() == Some(v) {
            Ok(())
        } else {
            Err(mismatch())
        }
    }
    fn visit_f64<E: de::Error>(self, v: f64) -> Result<(), E> {
        if serde_json::Number::from_f64(v).is_some_and(|number| self.0.as_number() == Some(&number))
        {
            Ok(())
        } else {
            Err(mismatch())
        }
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<(), E> {
        if self.0.as_str() == Some(v) {
            Ok(())
        } else {
            Err(mismatch())
        }
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<(), A::Error> {
        let expected = self.0.as_array().ok_or_else(mismatch)?;
        for value in expected {
            if sequence.next_element_seed(Matches(value))?.is_none() {
                return Err(mismatch());
            }
        }
        if sequence.next_element::<de::IgnoredAny>()?.is_some() {
            return Err(mismatch());
        }
        Ok(())
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let expected = self.0.as_object().ok_or_else(mismatch)?;
        if expected.len() > 256 {
            return Err(de::Error::custom("legacy object field limit exceeded"));
        }
        let mut seen = [0u64; 4];
        let mut count = 0;
        while let Some(index) = map.next_key_seed(Keys(expected))? {
            let word = index / 64;
            let mask = 1 << (index % 64);
            if seen[word] & mask != 0 {
                return Err(de::Error::custom("duplicate legacy lock field"));
            }
            seen[word] |= mask;
            let value = expected.values().nth(index).expect("validated field index");
            map.next_value_seed(Matches(value))?;
            count += 1;
        }
        if count == expected.len() {
            Ok(())
        } else {
            Err(mismatch())
        }
    }
}
struct Keys<'a>(&'a serde_json::Map<String, Json>);
impl<'de> DeserializeSeed<'de> for Keys<'_> {
    type Value = usize;
    fn deserialize<D: de::Deserializer<'de>>(self, deserializer: D) -> Result<usize, D::Error> {
        deserializer.deserialize_str(self)
    }
}
impl Visitor<'_> for Keys<'_> {
    type Value = usize;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("one distinct recorded legacy field")
    }
    fn visit_str<E: de::Error>(self, v: &str) -> Result<usize, E> {
        self.0.keys().position(|key| key == v).ok_or_else(mismatch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn accepts(expected: &Json, bytes: &[u8]) -> bool {
        let mut parser = serde_json::Deserializer::from_slice(bytes);
        Matches(expected)
            .deserialize(&mut parser)
            .and_then(|()| parser.end())
            .is_ok()
    }
    #[test]
    fn legacy_stream_comparison_retains_types_keys_ordered_arrays_and_duplicate_refusal() {
        let expected = serde_json::json!({"lock_version":2,"modules":{"Café":{"source_hash":"abc","imports":["First","Second"]}},"adapters":null});
        assert!(accepts(&expected, br#"{ "modules": {"Caf\u00e9":{"imports":["First","Second"],"source_hash":"abc"}},"adapters":null,"lock_version":2 }"#));
        for text in [
            r#"{"lock_version":2,"lock_version":2,"modules":{"Caf\u00e9":{"source_hash":"abc","imports":["First","Second"]}},"adapters":null}"#,
            r#"{"lock_version":2.0,"modules":{"Caf\u00e9":{"source_hash":"abc","imports":["First","Second"]}},"adapters":null}"#,
            r#"{"lock_version":2,"modules":{"Caf\u00e9":{"source_hash":"abc","imports":["Second","First"]}},"adapters":null}"#,
            r#"{"lock_version":2,"modules":{"Caf\u00e9":{"source_hash":"abc","imports":["First","Second"],"extra":true}},"adapters":null}"#,
            r#"{"lock_version":2,"modules":{"Caf\u00e9":{"source_hash":"abc","imports":["First","Second"]}}}"#,
        ] {
            assert!(!accepts(&expected, text.as_bytes()), "{text}");
        }
    }
}
