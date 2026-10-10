//! Resolved captures keep canonical instances and every physical original.
use super::invalid;
use crate::package::{Package, hash, local};
use rava_source::{
    Diagnostic, SourceSnapshot, configuration::CheckedConfiguration, identity::valid_digest,
};
use serde::{Deserialize, Serialize};
use std::{mem::size_of, sync::Arc};

mod admission;
mod decode;
mod producer;
mod restore;
pub use restore::{CapturedSourceKind, RestoredCapture, RestoredSource};

const MAX_METADATA: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;
const MAX_PROJECT: usize = 16 * 1024 * 1024;
const MAX_STANDARD: usize = 4 * 1024 * 1024;
const MAX_NODES: usize = 4097;
const MAX_SOURCES: usize = MAX_NODES * 257 + 64;
const MAX_NAME: usize = 16_384;
const MAX_ENCODED: usize = 6 * (MAX_METADATA + MAX_PROJECT + MAX_STANDARD + 65_536);

fn required_option<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    Option::<T>::deserialize(d)
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capture2 {
    schema: String,
    version: u32,
    identity_profile: String,
    root: Vec<u8>,
    configuration: Configuration,
    sources: Vec<Original>,
    #[serde(deserialize_with = "required_option")]
    project: Option<Project>,
    #[serde(deserialize_with = "required_option")]
    standalone: Option<Standalone>,
    standard: Vec<Standard>,
    bundle_digest: String,
    compiler_digest: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Configuration {
    canonical: String,
    digest: String,
    catalog_digest: String,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct OriginalId {
    file: u64,
    revision: u64,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Original {
    id: usize,
    original: OriginalId,
    name: String,
    text: String,
    digest: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Project {
    root: u32,
    nodes: Vec<Node>,
    edges: Vec<Edge>,
    graph: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Node {
    id: u32,
    manifest: usize,
    files: Vec<File>,
    input_digest: String,
    instance: String,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    path: String,
    source: usize,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Edge {
    from: u32,
    alias: String,
    to: u32,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Standard {
    domain: String,
    path: String,
    source: usize,
}
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Standalone {
    source: usize,
    #[serde(deserialize_with = "required_option")]
    domain: Option<String>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SourceClass {
    Unused,
    Manifest,
    Project,
    Standard,
}
struct Admission {
    metadata: usize,
    peak_metadata: usize,
    classes: Vec<SourceClass>,
}
struct Budget {
    used: usize,
}
impl Budget {
    fn new(retained: usize) -> Result<Self, Diagnostic> {
        let mut result = Self { used: 0 };
        result.add(retained)?;
        Ok(result)
    }
    fn add(&mut self, bytes: usize) -> Result<(), Diagnostic> {
        let total = self.used.saturating_add(bytes);
        if total > MAX_METADATA {
            return Err(invalid("The captured input metadata exceeds 64 MiB."));
        }
        self.used = total;
        Ok(())
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>, Diagnostic> {
        self.add(count.saturating_mul(size_of::<T>()))?;
        let mut value = Vec::new();
        value
            .try_reserve_exact(count)
            .map_err(|_| invalid("The captured input allocation could not be reserved."))?;
        self.add(
            value
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(value)
    }
    fn text(&mut self, value: &str) -> Result<String, Diagnostic> {
        self.add(value.len())?;
        let mut result = String::new();
        result
            .try_reserve_exact(value.len())
            .map_err(|_| invalid("The captured input text allocation could not be reserved."))?;
        self.add(result.capacity().saturating_sub(value.len()))?;
        result.push_str(value);
        Ok(result)
    }
}
fn require(value: bool, message: &'static str) -> Result<(), Diagnostic> {
    if value { Ok(()) } else { Err(invalid(message)) }
}
fn identity(source: &SourceSnapshot) -> OriginalId {
    OriginalId {
        file: source.file().number(),
        revision: source.revision().number(),
    }
}
fn source_text(value: &str) -> Result<String, Diagnostic> {
    let mut result = String::new();
    result
        .try_reserve_exact(value.len())
        .map_err(|_| invalid("The captured source allocation could not be reserved."))?;
    result.push_str(value);
    Ok(result)
}

#[cfg(test)]
mod tests;

impl Capture2 {
    /// Owned capture metadata beyond its borrowed checked Configuration.
    pub fn metadata_bytes(
        &self,
        configuration: &CheckedConfiguration,
    ) -> Result<usize, Vec<Diagnostic>> {
        self.admit(
            configuration,
            configuration.metadata_bytes() + 2 * size_of::<usize>(),
        )
        .map(|admission| admission.metadata)
        .map_err(|error| vec![error])
    }
    /// Encode with no separately retained caller metadata.
    pub fn encode(&self, configuration: &CheckedConfiguration) -> Result<Vec<u8>, Vec<Diagnostic>> {
        self.encode_with_retained(configuration, 0)
    }
    /// Encode while retaining other caller owners beside this capture and its
    /// checked Configuration. `retained` excludes those two admitted owners.
    pub fn encode_with_retained(
        &self,
        configuration: &CheckedConfiguration,
        retained: usize,
    ) -> Result<Vec<u8>, Vec<Diagnostic>> {
        fn encode(
            capture: &Capture2,
            configuration: &CheckedConfiguration,
            retained: usize,
        ) -> Result<Vec<u8>, Diagnostic> {
            let mut budget = Budget::new(retained)?;
            budget.add(configuration.metadata_bytes() + 2 * size_of::<usize>())?;
            let admission = capture.admit(configuration, budget.used)?;
            budget.add(admission.peak_metadata)?;
            let released = admission.peak_metadata - admission.metadata;
            drop(admission);
            budget.used -= released;
            struct Counter(usize);
            impl std::io::Write for Counter {
                fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                    self.0 = self.0.saturating_add(bytes.len());
                    if self.0 > MAX_ENCODED {
                        return Err(std::io::ErrorKind::FileTooLarge.into());
                    }
                    Ok(bytes.len())
                }
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }
            struct Output {
                bytes: Vec<u8>,
                maximum: usize,
            }
            impl std::io::Write for Output {
                fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
                    if self.bytes.len().saturating_add(bytes.len()) > self.maximum {
                        return Err(std::io::ErrorKind::FileTooLarge.into());
                    }
                    self.bytes.extend_from_slice(bytes);
                    Ok(bytes.len())
                }
                fn flush(&mut self) -> std::io::Result<()> {
                    Ok(())
                }
            }
            budget.add(
                size_of::<Counter>()
                    + size_of::<Output>()
                    + size_of::<&Capture2>()
                    + size_of::<&CheckedConfiguration>()
                    + 4 * size_of::<usize>(),
            )?;
            let mut count = Counter(0);
            serde_json::to_writer(&mut count, capture)
                .map_err(|_| invalid("The captured input exceeds its encoded transport limit."))?;
            budget.add(count.0)?;
            let mut bytes = Vec::new();
            bytes
                .try_reserve_exact(count.0)
                .map_err(|_| invalid("The capture transport allocation could not be reserved."))?;
            budget.add(bytes.capacity().saturating_sub(count.0))?;
            let mut output = Output {
                bytes,
                maximum: count.0,
            };
            serde_json::to_writer(&mut output, capture)
                .map_err(|_| invalid("The captured input encoding exceeded its measured size."))?;
            Ok(output.bytes)
        }
        encode(self, configuration, retained).map_err(|error| vec![error])
    }
}

#[cfg(test)]
mod encoding_tests;
