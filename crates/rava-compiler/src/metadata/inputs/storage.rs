//! Borrowed capacity accounting and allocation-free JSON tree measurement.
use super::*;
use serde::de::{DeserializeSeed, MapAccess, SeqAccess, Visitor};
use std::fmt;

pub(super) fn retained_inputs(inputs: &Inputs) -> usize {
    let mut bytes = size_of::<Inputs>().saturating_add(
        inputs
            .modules
            .capacity()
            .saturating_mul(size_of::<ModuleInput>()),
    );
    for text in [
        &inputs.toolchain.version,
        &inputs.toolchain.compiler_digest,
        &inputs.toolchain.catalog_digest,
        &inputs.language_profile,
        &inputs.configuration_digest,
    ] {
        bytes = bytes.saturating_add(text.capacity());
    }
    for row in &inputs.modules {
        bytes = bytes
            .saturating_add(row.source_digest.capacity())
            .saturating_add(row.interface_digest.capacity());
        let (a, b) = match &row.module {
            ModuleIdentity::Project { domain } => (Some(domain), None),
            ModuleIdentity::Standalone { domain } => (domain.as_ref(), None),
            ModuleIdentity::Core { catalog_digest } => (Some(catalog_digest), None),
            ModuleIdentity::Local { domain, instance }
            | ModuleIdentity::Published { domain, instance } => (Some(domain), Some(instance)),
            ModuleIdentity::Standard {
                domain,
                bundle_digest,
            } => (Some(domain), Some(bundle_digest)),
        };
        bytes = bytes
            .saturating_add(a.map_or(0, String::capacity))
            .saturating_add(b.map_or(0, String::capacity));
    }
    bytes
}

pub(super) fn decoded(bytes: &[u8], maximum: usize) -> Result<usize, usize> {
    let mut state = State {
        used: size_of::<Value>(),
        maximum,
    };
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    Seed {
        state: &mut state,
        depth: 0,
    }
    .deserialize(&mut reader)
    .and_then(|()| reader.end())
    .map_err(|_| state.used.max(maximum.saturating_add(1)))?;
    Ok(state.used)
}
struct State {
    used: usize,
    maximum: usize,
}
impl State {
    fn add<E: serde::de::Error>(&mut self, bytes: usize) -> Result<(), E> {
        self.used = self.used.saturating_add(bytes);
        if self.used > self.maximum {
            Err(E::custom("Inputs tree storage limit"))
        } else {
            Ok(())
        }
    }
}
struct Seed<'a> {
    state: &'a mut State,
    depth: usize,
}
impl<'de> DeserializeSeed<'de> for Seed<'_> {
    type Value = ();
    fn deserialize<D: serde::Deserializer<'de>>(self, reader: D) -> Result<(), D::Error> {
        if self.depth > 128 {
            return Err(serde::de::Error::custom("Inputs tree depth limit"));
        }
        self.state.add::<D::Error>(0)?;
        reader.deserialize_any(self)
    }
}
impl<'de> Visitor<'de> for Seed<'_> {
    type Value = ();
    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("canonical Inputs JSON")
    }
    fn visit_unit<E: serde::de::Error>(self) -> Result<(), E> {
        Ok(())
    }
    fn visit_bool<E: serde::de::Error>(self, _: bool) -> Result<(), E> {
        Ok(())
    }
    fn visit_u64<E: serde::de::Error>(self, _: u64) -> Result<(), E> {
        Ok(())
    }
    fn visit_i64<E: serde::de::Error>(self, _: i64) -> Result<(), E> {
        Ok(())
    }
    fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<(), E> {
        self.state.add::<E>(text.len().saturating_mul(2))
    }
    fn visit_seq<S: SeqAccess<'de>>(self, mut values: S) -> Result<(), S::Error> {
        self.state.add::<S::Error>(4 * size_of::<Value>())?;
        loop {
            // Includes capacity growth and the next Value before decoding it.
            self.state.add::<S::Error>(2 * size_of::<Value>())?;
            if values
                .next_element_seed(Seed {
                    state: self.state,
                    depth: self.depth + 1,
                })?
                .is_none()
            {
                break;
            }
        }
        Ok(())
    }
    fn visit_map<M: MapAccess<'de>>(self, mut fields: M) -> Result<(), M::Error> {
        self.state.add::<M::Error>(768)?;
        loop {
            self.state.add::<M::Error>(192)?;
            if fields
                .next_key_seed(Seed {
                    state: self.state,
                    depth: self.depth + 1,
                })?
                .is_none()
            {
                break;
            }
            fields.next_value_seed(Seed {
                state: self.state,
                depth: self.depth + 1,
            })?;
        }
        Ok(())
    }
}
