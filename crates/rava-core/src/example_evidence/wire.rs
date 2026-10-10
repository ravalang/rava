use super::*;
use rava_source::canonical::records::{self, Record, Writer};
type WireResult = std::result::Result<(), records::Error>;

pub(super) struct Header<'a> {
    pub base: &'a str,
    pub analysis: &'a str,
    pub binding: &'a str,
    pub catalog: &'a str,
    pub name: &'a str,
    pub file: u64,
    pub revision: u64,
    pub digest: &'a str,
    pub length: usize,
    pub owner: &'a ModuleIdentity,
    pub entry: &'a SymbolKey,
}
struct Owner<'a>(&'a ModuleIdentity);
impl Record for Owner<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> WireResult {
        match self.0 {
            ModuleIdentity::Project { domain } => {
                writer.object(&[("domain", domain), ("origin", &"project")])
            }
            ModuleIdentity::Standalone { domain } => {
                writer.object(&[("domain", domain), ("origin", &"standalone")])
            }
            ModuleIdentity::Local { instance, domain }
            | ModuleIdentity::Published { instance, domain } => writer.object(&[
                ("domain", domain),
                ("instance", instance),
                (
                    "origin",
                    &if matches!(self.0, ModuleIdentity::Local { .. }) {
                        "local"
                    } else {
                        "published"
                    },
                ),
            ]),
            ModuleIdentity::Core { catalog_digest } => {
                writer.object(&[("catalog_digest", catalog_digest), ("origin", &"core")])
            }
            ModuleIdentity::Standard {
                bundle_digest,
                domain,
            } => writer.object(&[
                ("bundle_digest", bundle_digest),
                ("domain", domain),
                ("origin", &"standard"),
            ]),
        }
    }
}
struct Key<'a>(&'a SymbolKey);
impl Record for Key<'_> {
    fn write(&self, writer: &mut Writer<'_>) -> WireResult {
        let kind = match self.0.kind {
            SymbolKind::Function => "function",
            SymbolKind::Record => "record",
            SymbolKind::Variant => "variant",
            SymbolKind::Alias => "alias",
            SymbolKind::Noun => "noun",
            SymbolKind::Members => "members",
            SymbolKind::Rule => "rule",
            SymbolKind::Constant => "constant",
            SymbolKind::Field => "field",
            SymbolKind::Case => "case",
            SymbolKind::Builtin => "builtin",
        };
        writer.object(&[
            ("kind", &kind),
            ("module", &Owner(&self.0.module)),
            ("name", &self.0.name),
        ])
    }
}
struct Keys<I>(I);
impl<'a, I: Iterator<Item = &'a SymbolKey> + Clone> Record for Keys<I> {
    fn write(&self, writer: &mut Writer<'_>) -> WireResult {
        writer.array(self.0.clone().map(Key))
    }
}
struct Source<'a, 'b>(&'a Header<'b>);
impl Record for Source<'_, '_> {
    fn write(&self, writer: &mut Writer<'_>) -> WireResult {
        let h = self.0;
        writer.object(&[
            ("byte_length", &(h.length as u64)),
            ("digest", &h.digest),
            ("file", &h.file),
            ("name", &h.name),
            ("revision", &h.revision),
        ])
    }
}
struct Table<'a, 'b, I> {
    header: &'a Header<'b>,
    keys: Keys<I>,
}
impl<'a, I: Iterator<Item = &'a SymbolKey> + Clone> Record for Table<'_, '_, I> {
    fn write(&self, writer: &mut Writer<'_>) -> WireResult {
        let h = self.header;
        writer.object(&[
            ("analysis_snapshot", &h.analysis),
            ("base_snapshot", &h.base),
            ("binding_digest", &h.binding),
            ("catalog_digest", &h.catalog),
            ("declarations", &self.keys),
            ("entry", &Key(h.entry)),
            ("generated_owner", &Owner(h.owner)),
            ("generated_source", &Source(h)),
            ("schema", &SCHEMA),
            ("version", &1u64),
        ])
    }
}
pub(super) fn encode<'a>(
    header: &Header<'_>,
    keys: impl ExactSizeIterator<Item = &'a SymbolKey> + Clone,
    maximum: usize,
) -> Result<Vec<u8>> {
    bound(keys.len(), MAX_KEYS)?;
    bound(header.name.len(), FIELD_BYTES)?;
    bound(header.length, EXAMPLE_BYTES)?;
    let record = Table {
        header,
        keys: Keys(keys),
    };
    // The record's fixed field sets and borrowed structured keys have already
    // been admitted; this first walk can fail only at the encoded byte ceiling.
    records::measured_len(&record, MAX_BYTES).map_err(|_| Error::Limit {
        maximum: MAX_BYTES,
        observed: MAX_BYTES + 1,
    })?;
    let mut budget = Budget::new(maximum);
    budget.reserve(size_of::<Vec<u8>>())?;
    let mut failure = None;
    records::encode_with_reservation(&record, MAX_BYTES, |bytes| {
        budget.reserve(bytes).map_err(|error| {
            failure = Some(error);
            records::InputError("example evidence metadata allowance")
        })
    })
    .map_err(|_| failure.unwrap_or(Error::Allocation))
}
