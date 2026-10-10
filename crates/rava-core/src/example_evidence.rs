//! Checked generated-example authority retained by a paired native artifact.
use crate::{VerifiedProgram, concepts::FunctionOrigin, source_ownership::SourceOwnershipTable};
use rava_source::{
    Diagnostic, Span,
    diagnostic::{Explanation, FactValue, Reason},
    identity::{
        IdentityError, InlineType, ModuleIdentity, PublicCaseIdentity, PublicOperationIdentity,
        PublicTypeIdentity, SymbolKey, SymbolKind, valid_digest,
    },
};
use sha2::{Digest as _, Sha256};
use std::mem::size_of;
mod decode;
#[cfg(test)]
mod tests;
mod wire;

pub const MAX_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_METADATA_BYTES: usize = rava_source::package_identity::PACKAGE_METADATA_BYTES;
pub const MAX_KEYS: usize = 262_144;
const FIELD_BYTES: usize = 16_384;
const EXAMPLE_BYTES: usize = 65_536;
const SCHEMA: &str = "rava.test-example-evidence";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    Invalid(&'static str),
    Limit { maximum: usize, observed: usize },
    Allocation,
}
impl Error {
    pub fn diagnostic(&self, span: Span) -> Diagnostic {
        let message = match self {
            Self::Invalid(message) => *message,
            Self::Limit { .. } => "The generated example evidence exceeds its metadata allowance.",
            Self::Allocation => "The generated example evidence could not be allocated.",
        };
        let mut explanation = Explanation::new(if matches!(self, Self::Limit { .. }) {
            Reason::MetadataLimit
        } else {
            Reason::MetadataReference
        });
        explanation.fact(
            FactValue::Source {
                name: "generated example evidence".into(),
                byte_offset: Some(span.range().start),
                byte_length: Some(span.range().len()),
            },
            Some(span),
        );
        if let Self::Limit { maximum, observed } = self {
            explanation.fact(
                FactValue::Budget {
                    name: "example evidence metadata bytes".into(),
                    maximum: Some(*maximum as u64),
                    observed: Some(*observed as u64),
                },
                Some(span),
            );
        } else {
            explanation.fact(
                FactValue::Requirement {
                    rule: "Design 59".into(),
                    detail: message.into(),
                },
                Some(span),
            );
        }
        Diagnostic::at(
            if matches!(self, Self::Limit { .. }) {
                "E_LIMIT"
            } else {
                "E_METADATA"
            },
            "R068",
            message,
            span,
        )
        .explained(explanation)
    }
}
type Result<T> = std::result::Result<T, Error>;
fn require(value: bool, message: &'static str) -> Result<()> {
    value.then_some(()).ok_or(Error::Invalid(message))
}
fn bound(observed: usize, maximum: usize) -> Result<()> {
    if observed > maximum {
        Err(Error::Limit { maximum, observed })
    } else {
        Ok(())
    }
}
struct Budget {
    used: usize,
    maximum: usize,
}
impl Budget {
    fn new(maximum: usize) -> Self {
        Self {
            used: 0,
            maximum: maximum.min(MAX_METADATA_BYTES),
        }
    }
    fn reserve(&mut self, bytes: usize) -> Result<()> {
        let observed = self.used.saturating_add(bytes);
        bound(observed, self.maximum)?;
        self.used = observed;
        Ok(())
    }
    fn text(&mut self, value: &str) -> Result<String> {
        self.reserve(value.len())?;
        let mut result = String::new();
        result
            .try_reserve_exact(value.len())
            .map_err(|_| Error::Allocation)?;
        self.reserve(result.capacity().saturating_sub(value.len()))?;
        result.push_str(value);
        Ok(result)
    }
    fn vector<T>(&mut self, count: usize) -> Result<Vec<T>> {
        self.reserve(count.saturating_mul(size_of::<T>()))?;
        let mut result = Vec::new();
        result
            .try_reserve_exact(count)
            .map_err(|_| Error::Allocation)?;
        self.reserve(
            result
                .capacity()
                .saturating_sub(count)
                .saturating_mul(size_of::<T>()),
        )?;
        Ok(result)
    }
}

#[derive(Debug)]
pub struct CheckedExampleEvidence {
    base_snapshot: String,
    analysis_snapshot: String,
}
impl CheckedExampleEvidence {
    pub fn base_snapshot(&self) -> &str {
        &self.base_snapshot
    }
    pub fn analysis_snapshot(&self) -> &str {
        &self.analysis_snapshot
    }
    pub fn metadata_bytes(&self) -> usize {
        size_of::<Self>() + self.base_snapshot.capacity() + self.analysis_snapshot.capacity()
    }
}

fn analysis_matches(base: &str, source: &str, expected: &str) -> bool {
    if ![base, source, expected].into_iter().all(valid_digest) {
        return false;
    }
    let mut hash = Sha256::new();
    hash.update(
        b"{\"schema\":\"rava.documentation-example-analysis\",\"value\":{\"base_snapshot\":\"",
    );
    hash.update(base.as_bytes());
    hash.update(b"\",\"source_digest\":\"");
    hash.update(source.as_bytes());
    hash.update(b"\"},\"version\":1}\n");
    hex_matches(&hash.finalize(), expected)
}
fn hex_matches(bytes: &[u8], text: &str) -> bool {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    text.len() == bytes.len() * 2
        && bytes.iter().enumerate().all(|(i, b)| {
            text.as_bytes()[i * 2] == HEX[(b >> 4) as usize]
                && text.as_bytes()[i * 2 + 1] == HEX[(b & 15) as usize]
        })
}

impl VerifiedProgram {
    pub fn with_example_evidence(
        mut self,
        base_snapshot: &str,
        analysis_snapshot: &str,
        owners: &SourceOwnershipTable,
        maximum: usize,
    ) -> Result<Self> {
        require(
            self.example_evidence.is_none(),
            "The generated example evidence is already attached.",
        )?;
        let concepts = self.concepts().ok_or(Error::Invalid(
            "The example needs checked source ownership.",
        ))?;
        let generated = concepts.ownership().example().ok_or(Error::Invalid(
            "The compiled program has no generated example attachment.",
        ))?;
        require(
            concepts.ownership().same_originals(owners),
            "The example evidence and compiled sources differ.",
        )?;
        require(
            owners.example().is_some_and(|expected| {
                expected.entry() == generated.entry()
                    && expected.source().file() == generated.source().file()
                    && expected.source().revision() == generated.source().revision()
            }),
            "The generated example entry differs.",
        )?;
        let entry = self
            .entry()
            .ok_or(Error::Invalid("The compiled example has no entry."))?;
        require(
            matches!(concepts.origin(entry), Some(FunctionOrigin::Source(origin))
            if &origin.declaration == generated.entry()
                && origin.source.file == generated.source().file()
                && origin.source.revision == generated.source().revision()),
            "The compiled entry belongs to a different source declaration.",
        )?;
        require(
            analysis_matches(base_snapshot, generated.content_digest(), analysis_snapshot),
            "The example analysis snapshot differs from its checked inputs.",
        )?;
        let mut budget = Budget::new(maximum);
        budget.reserve(size_of::<CheckedExampleEvidence>())?;
        self.example_evidence = Some(CheckedExampleEvidence {
            base_snapshot: budget.text(base_snapshot)?,
            analysis_snapshot: budget.text(analysis_snapshot)?,
        });
        Ok(self)
    }
    pub fn example_evidence(&self) -> Option<&CheckedExampleEvidence> {
        self.example_evidence.as_ref()
    }
    pub fn example_evidence_bytes(&self, binding: &str, maximum: usize) -> Result<Option<Vec<u8>>> {
        let Some(proof) = &self.example_evidence else {
            return Ok(None);
        };
        require(
            valid_digest(binding),
            "The native example binding is invalid.",
        )?;
        let owners = self.concepts().expect("admitted concepts").ownership();
        let generated = owners.example().expect("admitted example");
        let header = wire::Header {
            base: &proof.base_snapshot,
            analysis: &proof.analysis_snapshot,
            binding,
            catalog: rava_stdlib::CORE_CATALOG_DIGEST,
            name: generated.source().name(),
            file: generated.source().file().number(),
            revision: generated.source().revision().number(),
            digest: generated.content_digest(),
            length: generated.source().text().len(),
            owner: generated.owner(),
            entry: generated.entry(),
        };
        wire::encode(&header, owners.declaration_keys(), maximum).map(Some)
    }
}

/// Structural native table, accepted as authority only by the paired worker's
/// capsule/artifact and original-source checks before START.
#[derive(Debug)]
pub struct NativeExampleEvidence {
    base: String,
    analysis: String,
    binding: String,
    catalog: String,
    name: String,
    file: u64,
    revision: u64,
    digest: String,
    length: usize,
    owner: ModuleIdentity,
    entry: SymbolKey,
    declarations: Vec<SymbolKey>,
    metadata_bytes: usize,
}
impl NativeExampleEvidence {
    pub fn decode(bytes: &[u8], maximum: usize) -> Result<Self> {
        decode::decode(bytes, maximum, None)
    }
    /// Join the native table to the selected declaration from a checked capsule.
    pub fn decode_for_example(
        bytes: &[u8],
        maximum: usize,
        expected_owner_declaration: &SymbolKey,
    ) -> Result<Self> {
        decode::decode(bytes, maximum, Some(expected_owner_declaration))
    }
    pub fn base_snapshot(&self) -> &str {
        &self.base
    }
    pub fn analysis_snapshot(&self) -> &str {
        &self.analysis
    }
    pub fn binding_digest(&self) -> &str {
        &self.binding
    }
    pub fn catalog_digest(&self) -> &str {
        &self.catalog
    }
    pub fn source_name(&self) -> &str {
        &self.name
    }
    pub fn source_file(&self) -> u64 {
        self.file
    }
    pub fn source_revision(&self) -> u64 {
        self.revision
    }
    pub fn source_digest(&self) -> &str {
        &self.digest
    }
    pub fn source_length(&self) -> usize {
        self.length
    }
    pub fn generated_owner(&self) -> &ModuleIdentity {
        &self.owner
    }
    pub fn entry(&self) -> &SymbolKey {
        &self.entry
    }
    pub fn metadata_bytes(&self) -> usize {
        self.metadata_bytes
    }
    fn snapshot(&self, snapshot: Option<&str>) -> std::result::Result<(), IdentityError> {
        if snapshot.is_some_and(|s| s != self.analysis) {
            Err(IdentityError::Encoding)
        } else {
            Ok(())
        }
    }
    fn key(&self, key: &SymbolKey) -> std::result::Result<(), IdentityError> {
        if let ModuleIdentity::Core { catalog_digest } = &key.module {
            return (catalog_digest == &self.catalog)
                .then_some(())
                .ok_or(IdentityError::Encoding);
        }
        self.declarations
            .binary_search(key)
            .map(|_| ())
            .map_err(|_| IdentityError::Encoding)
    }
    fn ty(&self, ty: &InlineType) -> std::result::Result<(), IdentityError> {
        match ty {
            InlineType::Named {
                declaration,
                arguments,
                ..
            } => {
                self.key(declaration)?;
                for a in arguments {
                    self.ty(a)?;
                }
            }
            InlineType::Parameter { owner, .. } => self.key(owner)?,
            InlineType::Function {
                parameters, result, ..
            } => {
                for p in parameters {
                    self.ty(&p.ty)?;
                }
                self.ty(result)?;
            }
            InlineType::Validated { value, rule, .. } => {
                self.ty(value)?;
                self.key(rule)?;
            }
            InlineType::Opaque { .. } => {}
        }
        Ok(())
    }
    pub fn check_type(&self, value: &PublicTypeIdentity) -> std::result::Result<(), IdentityError> {
        value.field_bytes(FIELD_BYTES)?;
        self.snapshot(value.snapshot.as_deref())?;
        self.ty(&value.form)
    }
    pub fn check_case(&self, value: &PublicCaseIdentity) -> std::result::Result<(), IdentityError> {
        value.field_bytes(FIELD_BYTES)?;
        self.snapshot(value.snapshot.as_deref())?;
        self.key(&value.key)
    }
    pub fn check_operation(
        &self,
        value: &PublicOperationIdentity,
    ) -> std::result::Result<(), IdentityError> {
        value.field_bytes(FIELD_BYTES)?;
        self.snapshot(value.snapshot.as_deref())?;
        self.key(&value.key)
    }
}
