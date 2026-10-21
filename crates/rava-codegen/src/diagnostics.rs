use super::*;
use rava_diagnostics::native::{MAX_BYTES, MAX_SITES, Site, Source, Table};
use rava_source::Span;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub(super) struct BlockSites {
    pub entry: u32,
    pub instructions: Vec<u32>,
    pub exit: u32,
}
pub(super) struct FunctionSites {
    pub entry: u32,
    pub blocks: Vec<BlockSites>,
}
pub(super) struct Sites {
    pub bytes: Vec<u8>,
    pub functions: Vec<FunctionSites>,
}
struct Builder<'a> {
    program: &'a VerifiedProgram,
    table: Table,
    sources: BTreeMap<(u64, u64), usize>,
    interned: BTreeMap<(u64, u64, usize, usize, String), u32>,
    operations: BTreeMap<String, usize>,
    charged: usize,
}
impl Builder<'_> {
    fn site(&mut self, span: Span, operation: &str) -> Result<u32, BuildError> {
        let Some(source) = self.program.source(span) else {
            if self.program.sources().is_empty() {
                return Ok(0);
            }
            return Err(failure::internal(
                failure::InternalCheck::Snapshot,
                "The verified source revision is unavailable.",
                Some(span),
            ));
        };
        let identity = (span.file().number(), span.revision().number());
        let range = span.range();
        let key = (
            identity.0,
            identity.1,
            range.start,
            range.end,
            operation.to_owned(),
        );
        if let Some(site) = self.interned.get(&key) {
            return Ok(*site);
        }
        if self.table.sites.len() == MAX_SITES {
            return Err(failure::limit(
                "native diagnostic sites",
                MAX_SITES,
                Some(self.table.sites.len() + 1),
                Some(span),
            ));
        }
        let source_index = if let Some(index) = self.sources.get(&identity) {
            *index
        } else {
            let index = self.table.sources.len();
            let record = Source {
                name: source.name().into(),
                file_id: identity.0,
                revision: identity.1,
                hash: format!("{:x}", Sha256::digest(source.text().as_bytes())),
                bytes: source.text().len(),
            };
            self.charged += serde_json::to_vec(&record)
                .expect("serializable source")
                .len()
                + 1;
            self.table.sources.push(record);
            self.sources.insert(identity, index);
            index
        };
        let site = Site {
            source: source_index,
            bytes: range.clone(),
            start: source
                .position(range.start)
                .map_err(|e| {
                    failure::internal(failure::InternalCheck::Locate, e.to_string(), Some(span))
                })?
                .into(),
            end: source
                .position(range.end)
                .map_err(|e| {
                    failure::internal(failure::InternalCheck::Locate, e.to_string(), Some(span))
                })?
                .into(),
            operation: operation.into(),
            excerpt: rava_diagnostics::locate(source, span).ok_or_else(|| {
                failure::internal(
                    failure::InternalCheck::Locate,
                    "The native source range is invalid.",
                    Some(span),
                )
            })?,
        };
        // Charge encoded bytes while interning, before the final table allocation.
        let next = self.operations.len();
        let operation_index = *self.operations.entry(operation.into()).or_insert_with(|| {
            self.charged += serde_json::to_vec(operation)
                .expect("serializable operation")
                .len()
                + 1;
            next
        });
        self.charged = self.charged.saturating_add(
            rava_diagnostics::native::encoded_site_size(&site, operation_index) + 1,
        );
        if self.charged > MAX_BYTES {
            return Err(failure::limit(
                "native diagnostic metadata bytes",
                MAX_BYTES,
                Some(self.charged),
                Some(span),
            ));
        }
        self.table.sites.push(site);
        let id = self.table.sites.len() as u32;
        self.interned.insert(key, id);
        Ok(id)
    }
}
impl Sites {
    pub fn new(program: &VerifiedProgram) -> Result<Self, BuildError> {
        let mut builder = Builder {
            program,
            table: Table::default(),
            sources: BTreeMap::new(),
            interned: BTreeMap::new(),
            operations: BTreeMap::new(),
            charged: 0,
        };
        let mut functions = Vec::new();
        for function in program.functions() {
            let entry = builder.site(function.span, "function entry")?;
            let mut blocks = Vec::new();
            for block in &function.blocks {
                let span = block.instructions.first().map_or(function.span, |i| i.span);
                let entry = builder.site(span, "continue execution")?;
                let mut instructions = Vec::new();
                for instruction in &block.instructions {
                    instructions.push(
                        builder.site(instruction.span, instruction.operation.diagnostic_name())?,
                    );
                }
                let (span, operation) = match &block.terminator {
                    Terminator::Return(value) => (function.registers[value.0].span, "return"),
                    Terminator::TailCall { .. } => (function.span, "tail call"),
                    Terminator::Trap => (function.span, "function dispatch"),
                    _ => (span, "continue execution"),
                };
                blocks.push(BlockSites {
                    entry,
                    instructions,
                    exit: builder.site(span, operation)?,
                });
            }
            functions.push(FunctionSites { entry, blocks });
        }
        let bytes = builder.table.encode_checked().map_err(|e| match e {
            rava_diagnostics::native::EncodeError::Invalid(detail) => {
                failure::internal(failure::InternalCheck::Encode, detail, None)
            }
            rava_diagnostics::native::EncodeError::Limit { maximum, observed } => failure::limit(
                "native diagnostic metadata bytes",
                maximum,
                Some(observed),
                None,
            ),
        })?;
        Ok(Self { bytes, functions })
    }
    pub fn emit_table(&self, ir: &mut String) {
        ir.push_str("declare void @rava_diagnostics_register_v1(ptr, i64)\ndeclare void @rava_diagnostics_site_v1(i32)\ndeclare void @rava_program_site_v1(i32)\n");
        write!(
            ir,
            "@rava_diagnostic_table = private unnamed_addr constant [{} x i8] c\"",
            self.bytes.len()
        )
        .expect("String write");
        for byte in &self.bytes {
            if (b' '..=b'~').contains(byte) && !matches!(byte, b'"' | b'\\') {
                ir.push(char::from(*byte));
            } else {
                write!(ir, "\\{byte:02X}").expect("String write");
            }
        }
        ir.push_str("\", align 1\n");
    }
}
pub(super) fn set(ir: &mut String, site: u32) {
    writeln!(ir, "  call void @rava_diagnostics_site_v1(i32 {site})").expect("String write");
}
