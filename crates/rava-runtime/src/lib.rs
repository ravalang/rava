//! Exact integer storage and allocation frames for native Rava programs.
//! Native exports use checked scalar handles; managed operations remain safe Rust.
use num_bigint::BigInt;
use num_rational::BigRational;
use std::collections::BTreeSet;
pub mod adapters;
pub mod arguments;
mod binary;
mod budgets;
mod bytes;
pub mod checks;
mod codec;
mod codec_evidence;
mod collections;
mod csv;
mod csv_codec;
mod data;
mod data_shapes;
pub mod diagnostics;
mod equality;
pub mod evidence;
mod intelligence;
mod json;
mod launch;
mod mathematics;
mod numeric_angle;
mod pattern_engine;
mod patterns;
mod protocol_codec;
mod protocols;
#[cfg(test)]
mod standard_test_schema;
mod statistics;
mod toml;
mod toml_codec;
mod toml_guard;
pub use launch::{launch_host, program_host};
mod limits;
mod mail;
pub use limits::{LimitKind, ResourceLimit};
mod console;
mod database;
mod decisions;
mod environment;
mod files;
mod files_snapshot;
mod httpclient;
mod httpserver;
pub use httpserver::ServeCall;
mod io;
mod time;
mod time_text;
mod work;
pub use work::WorkersCall;
mod markup;
mod media;
mod metadata;
mod providers;
mod random;
mod records;
mod resource_roots;
mod resources;
mod scope_renewal;
mod security;
mod security_keys;
mod semantics;
mod string;
mod string_data;
mod string_numbers;
mod string_text;
mod string_unicode;
mod task_transfer;
pub mod tasks;
pub mod test_worker;
mod text;
mod utf8_decoding;
pub use rava_host::tasks::TaskLimits;
mod variants;
pub use records::{MAX_RECORD_FIELDS, MAX_RECORD_TYPES, RECORD_KIND_BASE};
pub use variants::{MAX_VARIANT_CASES, MAX_VARIANT_TYPES, NO_PAYLOAD, VARIANT_KIND_BASE};

// The native ABI exports the identity required by compiled standard-library calls.
rava_stdlib::export_bridge_identity!();
rava_core::export_semantics_identity!({
    abi::require_semantics();
});

pub type Handle = u64;
static GENERATION: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
fn generation() -> Option<u32> {
    GENERATION
        .fetch_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |n| n.checked_add(1),
        )
        .ok()
}
pub use budgets::Budgets;
pub use rava_media::AudioLimits;
pub use rava_media::images::ImageLimits;
pub use rava_services::intelligence::ServiceLimits;
pub const MAX_STRING_BYTES: usize = 1_048_576;
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub values: usize,
    pub frames: usize,
    pub bits: u64,
    pub steps: Option<u64>,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            values: 262_144,
            frames: 512,
            bits: 1_048_576,
            steps: None,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RuntimeError {
    Verification(Box<rava_core::VerificationError>),
    Located {
        error: Box<RuntimeError>,
        origin: diagnostics::Origin,
    },
    Host(rava_host::HostError),
    Configuration(Box<rava_source::diagnostic::configuration::ConfigurationError>),
    Launch(Box<arguments::ArgumentLaunchError>),
    InvalidHandle,
    MissingFrame,
    InvalidDigit,
    InvalidKind,
    Limit(ResourceLimit),
    Reentrant,
    TaskCancelled,
    UninitializedFunction,
    Internal(checks::Check),
}
impl std::fmt::Display for RuntimeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Located { error, .. } => error.fmt(f),
            Self::Verification(error) => error.fmt(f),
            Self::Configuration(error) => error.fmt(f),
            Self::Launch(error) => error.fmt(f),
            Self::Host(message) => write!(f, "host: {message}"),
            Self::InvalidHandle => write!(f, "invalid or expired managed value handle"),
            Self::MissingFrame => write!(f, "allocation frame is missing"),
            Self::InvalidDigit => write!(f, "invalid integer literal digit"),
            Self::InvalidKind => write!(f, "invalid native value kind"),
            Self::Limit(limit) => limit.fmt(f),
            Self::TaskCancelled => write!(f, "task cancelled"),
            Self::UninitializedFunction => write!(f, "uninitialized function value"),
            Self::Reentrant => write!(f, "reentrant runtime access"),
            Self::Internal(check) => check.description().fmt(f),
        }
    }
}
impl std::error::Error for RuntimeError {}
fn effect_names(bits: u16) -> Vec<String> {
    rava_core::EFFECT_NAMES
        .iter()
        .enumerate()
        .filter(|(i, _)| bits & (1 << i) != 0)
        .map(|(_, name)| (*name).into())
        .collect()
}

impl From<rava_source::diagnostic::configuration::ConfigurationError> for RuntimeError {
    fn from(error: rava_source::diagnostic::configuration::ConfigurationError) -> Self {
        Self::Configuration(Box::new(error))
    }
}
#[derive(Clone, Debug)]
enum ManagedValue {
    Int(BigInt),
    Number(BigRational),
    String(String),
    Record(records::RecordValue),
    Variant(variants::VariantValue),
}
impl ManagedValue {
    fn charge(&self) -> usize {
        if matches!(self, Self::Variant(_)) {
            return 160;
        }
        if let Self::Record(record) = self {
            return 128 + record.fields.len() * 16;
        }
        let bits = match self {
            Self::Record(_) | Self::Variant(_) => unreachable!("aggregate charge handled above"),
            Self::String(value) => (value.len() as u64).saturating_mul(8),
            Self::Int(value) => value.bits(),
            Self::Number(value) => value.numer().bits().saturating_add(value.denom().bits()),
        };
        let bytes = bits.div_ceil(8).saturating_mul(2).saturating_add(128);
        usize::try_from(bytes).unwrap_or(usize::MAX)
    }
    fn bits(&self) -> u64 {
        match self {
            Self::String(_) | Self::Record(_) | Self::Variant(_) => 0,
            Self::Int(value) => value.bits(),
            Self::Number(value) => value.numer().bits().max(value.denom().bits()),
        }
    }
}
#[derive(Debug)]
struct Slot {
    generation: u32,
    value: Option<ManagedValue>,
    owner: u64,
    building: bool,
    retained_references: usize,
    owned_position: usize,
    renewal_next: usize,
}
#[derive(Debug)]
struct Frame {
    semantic_depth: usize,
    id: u64,
    owned: Vec<Handle>,
    retained_root: Option<Handle>,
    fresh_start: usize,
}
#[derive(Debug)]
pub struct Runtime {
    task_limits: TaskLimits,
    task_context: Option<rava_host::tasks::TaskContext>,
    execution_cancellation: Option<rava_host::transport::Cancellation>,
    execution_cleanup: std::sync::atomic::AtomicUsize,
    stream_handles: std::collections::BTreeMap<u64, rava_host::StreamToken>,
    open_streams: BTreeSet<Handle>,
    leaked_stream: bool,
    /// The Ports a worker runtime holds (Design 112, increment 4).
    work_ports: Option<work::HeldPorts>,
    /// This runtime's resource task and the readers and writers its values
    /// name (Design 112, increment 5).
    resource_task: u64,
    io_handles: std::collections::BTreeMap<u64, rava_host::extensions::ResourceRef>,
    file_resource_charges: Vec<(u64, usize)>,
    file_table_charge: usize,
    application_exit: u8,
    pattern_programs: std::collections::BTreeMap<u64, std::sync::Arc<pattern_engine::Program>>,
    pattern_replacements:
        std::collections::BTreeMap<u64, std::sync::Arc<pattern_engine::Replacement>>,
    byte_buffers: std::collections::BTreeMap<u64, std::sync::Arc<[u8]>>,
    audio_values: std::collections::BTreeMap<u64, rava_media::Audio>,
    http_contexts: std::collections::BTreeMap<u64, rava_host::http_server::RequestContext>,
    audio_limits: AudioLimits,
    image_values: std::collections::BTreeMap<u64, rava_media::images::Image>,
    image_limits: ImageLimits,
    service_limits: ServiceLimits,
    native_initialized: bool,
    native_host_installed: bool,
    native_launched: bool,
    mutable: bool,
    effect_frames: Vec<u16>,
    root_bytes: usize,
    live_frames: Vec<std::collections::BTreeMap<usize, u64>>,
    provider_handles: std::collections::BTreeMap<u64, (u64, rava_host::providers::ProviderHandle)>,
    host: rava_host::Host,
    grants: Vec<rava_host::Grant>,
    /// Grants narrowed by this runtime: number → (live grant values, heap bytes charged for the
    /// grant). At zero values the charge is returned and the host may reclaim the slot.
    created_grants: std::collections::BTreeMap<u128, (usize, usize)>,
    /// Grant values counted in `created_grants`: handle → number.
    grant_records: std::collections::BTreeMap<u64, u128>,
    cell_grants: std::collections::BTreeMap<u64, rava_host::Grant>,
    launch_parameters: Vec<(u32, String)>,
    launch_values: Vec<u64>,
    launch_input: Option<Vec<Vec<u8>>>,
    allow_opaque: bool,
    semantics_required: bool,
    semantic_registration: Option<rava_core::concepts::registration::Registration>,
    checked_semantics: Option<rava_core::concepts::registration::CheckedRegistration>,
    semantic_work: semantics::WorkRegion,
    /// The ticks of the pairwise scan in progress, if one is (Design 75
    /// decision 5); no other kernel has a per-call work maximum.
    collection_work: Option<usize>,
    pattern_work: Option<usize>,
    collection_temporary: usize,
    /// Input bounds with host settings (Design 75 decision 5).
    budgets: Budgets,
    /// Kernels running now; while any is, `tick` polls task cancellation
    /// every `budgets::CANCELLATION_POLL_TICKS` steps.
    kernels: usize,
    metadata: std::collections::BTreeMap<u32, metadata::TypeMetadata>,
    rules: Vec<(rava_core::RuleMetadata, usize)>,
    metadata_bytes: usize,
    unequal_types: BTreeSet<u32>,
    variant_schemas: Vec<variants::VariantSchema>,
    variant_cases: usize,
    variant_schema_bytes: usize,
    schemas: Vec<records::RecordSchema>,
    schemas_sealed: bool,
    schema_fields: usize,
    schema_bytes: usize,
    limits: Limits,
    slots: Vec<Slot>,
    free: Vec<usize>,
    frames: Vec<Frame>,
    next_frame: u64,
    pending: BTreeSet<Handle>,
    roots: Vec<Handle>,
    live: usize,
    steps: u64,
    heap_budget: usize,
    charged_bytes: usize,
    /// The reference engine's last instruction in the program's own source and the sources that
    /// name it; native code keeps the same as its last program site.
    program_span: Option<rava_source::Span>,
    program_sources: Vec<std::sync::Arc<rava_source::SourceSnapshot>>,
    #[cfg(test)]
    renewal_counts: (usize, usize, usize),
}
impl Default for Runtime {
    fn default() -> Self {
        Self::new(Limits::default())
    }
}
impl Runtime {
    pub fn new(limits: Limits) -> Self {
        Self::with_heap_budget(limits, 64 * 1024 * 1024)
    }
    /// Install the launch's input budgets (Design 75 decision 5).
    pub fn with_budgets(mut self, budgets: Budgets) -> Self {
        self.budgets = budgets;
        self
    }
    pub fn budgets(&self) -> Budgets {
        self.budgets
    }
    /// The sources an interpreting engine resolves its program spans against.
    pub fn with_program_sources(
        mut self,
        sources: Vec<std::sync::Arc<rava_source::SourceSnapshot>>,
    ) -> Self {
        self.program_sources = sources;
        self
    }
    /// An interpreting engine's instruction in the program's own source.
    pub fn at_program_span(&mut self, span: rava_source::Span) {
        self.program_span = Some(span);
    }
    /// Where the call that led to a failure came from: the last instruction outside the bundled
    /// library.
    pub(crate) fn failure_origin(&self) -> Option<diagnostics::FailureOrigin> {
        let Some(span) = self.program_span else {
            return diagnostics::program_origin();
        };
        let source = self
            .program_sources
            .iter()
            .find(|s| s.file() == span.file() && s.revision() == span.revision())?;
        let position = source.position(span.range().start).ok()?;
        Some(diagnostics::FailureOrigin {
            source: source.name().to_owned(),
            line: position.line,
            column: position.scalar_column,
        })
    }
    /// The record traversal edges this runtime admits.
    pub(crate) fn traversal_limit(&self) -> usize {
        self.budgets.traversal_limit(self.heap_budget)
    }
    pub fn with_heap_budget(limits: Limits, heap_budget: usize) -> Self {
        Self {
            task_limits: TaskLimits::default(),
            program_span: None,
            program_sources: Vec::new(),
            task_context: None,
            execution_cancellation: None,
            execution_cleanup: std::sync::atomic::AtomicUsize::new(0),
            stream_handles: Default::default(),
            open_streams: BTreeSet::new(),
            leaked_stream: false,
            work_ports: None,
            resource_task: io::next_resource_task(),
            io_handles: Default::default(),
            file_resource_charges: Vec::new(),
            file_table_charge: 0,
            application_exit: 0,
            pattern_programs: Default::default(),
            pattern_replacements: Default::default(),
            byte_buffers: Default::default(),
            audio_values: Default::default(),
            http_contexts: Default::default(),
            audio_limits: AudioLimits::default(),
            image_values: Default::default(),
            image_limits: ImageLimits::default(),
            service_limits: ServiceLimits::default(),
            native_initialized: false,
            native_host_installed: false,
            native_launched: false,
            mutable: false,
            effect_frames: vec![],
            root_bytes: 0,
            live_frames: vec![],
            provider_handles: Default::default(),
            host: rava_host::Host::real(),
            grants: vec![],
            created_grants: Default::default(),
            grant_records: Default::default(),
            cell_grants: Default::default(),
            launch_parameters: vec![],
            launch_values: vec![],
            launch_input: None,
            allow_opaque: false,
            semantics_required: false,
            semantic_registration: None,
            checked_semantics: None,
            semantic_work: semantics::WorkRegion::default(),
            collection_work: None,
            pattern_work: None,
            collection_temporary: 0,
            budgets: Budgets::default(),
            kernels: 0,
            metadata: std::collections::BTreeMap::new(),
            rules: Vec::new(),
            metadata_bytes: 0,
            unequal_types: BTreeSet::new(),
            variant_schemas: Vec::new(),
            variant_cases: 0,
            variant_schema_bytes: 0,
            schemas: Vec::new(),
            schemas_sealed: false,
            schema_fields: 0,
            schema_bytes: 0,
            limits,
            slots: vec![],
            free: vec![],
            frames: vec![],
            next_frame: 1,
            pending: BTreeSet::new(),
            roots: vec![],
            live: 0,
            steps: 0,
            heap_budget,
            charged_bytes: 0,
            #[cfg(test)]
            renewal_counts: (0, 0, 0),
        }
    }
    pub fn charged_bytes(&self) -> usize {
        self.charged_bytes
    }
    fn revised_charge(&self, old: usize, new: usize) -> Result<usize, RuntimeError> {
        let charge = self
            .charged_bytes
            .checked_sub(old)
            .and_then(|n| n.checked_add(new))
            .ok_or(RuntimeError::budget(
                "managed value bytes",
                self.heap_budget as u64,
                None,
            ))?;
        if charge.saturating_add(self.collection_temporary) > self.heap_budget {
            return Err(RuntimeError::budget(
                "managed value bytes",
                self.heap_budget as u64,
                charge
                    .checked_add(self.collection_temporary)
                    .map(|n| n as u64),
            ));
        }
        Ok(charge)
    }
    pub fn live_values(&self) -> usize {
        self.live
    }
    pub fn frame_count(&self) -> usize {
        self.frames.len()
    }
    fn tick(&mut self) -> Result<(), RuntimeError> {
        if let Some(work) = self.pattern_work.as_mut() {
            *work = work.saturating_add(1);
            if *work > self.budgets.pattern_work {
                return Err(RuntimeError::budget(
                    "Pattern work",
                    self.budgets.pattern_work as u64,
                    Some(*work as u64),
                ));
            }
        }
        if let Some(work) = self.collection_work.as_mut() {
            *work = work.saturating_add(1);
            if *work > self.budgets.collection_work {
                return Err(RuntimeError::budget(
                    "collection work",
                    self.budgets.collection_work as u64,
                    Some(*work as u64),
                ));
            }
        }
        if self.kernels > 0
            && self.steps % budgets::CANCELLATION_POLL_TICKS == budgets::CANCELLATION_POLL_TICKS - 1
            && self.task_cancellation().is_cancelled()
        {
            return Err(RuntimeError::TaskCancelled);
        }
        if let Some(maximum) = self.limits.steps
            && self.steps >= maximum
        {
            return Err(RuntimeError::budget(
                "execution step",
                maximum,
                self.steps.checked_add(1),
            ));
        }
        self.steps = self.steps.checked_add(1).ok_or(RuntimeError::budget(
            "execution step",
            u64::MAX,
            None,
        ))?;
        Ok(())
    }
    fn index(&self, handle: Handle) -> Result<usize, RuntimeError> {
        let index = (handle & 0xffff_ffff) as usize;
        let generation = (handle >> 32) as u32;
        match self.slots.get(index) {
            Some(slot)
                if generation != 0 && slot.generation == generation && slot.value.is_some() =>
            {
                Ok(index)
            }
            _ => Err(RuntimeError::InvalidHandle),
        }
    }
    pub fn get(&self, handle: Handle) -> Result<&BigInt, RuntimeError> {
        let index = self.index(handle)?;
        if self.slots[index].building {
            return Err(RuntimeError::Internal(
                crate::checks::Check::IntegerLiteralIsStillUnderConstruction,
            ));
        }
        match self.slots[index].value.as_ref() {
            Some(ManagedValue::Int(value)) => Ok(value),
            Some(_) => Err(RuntimeError::InvalidKind),
            None => Err(RuntimeError::InvalidHandle),
        }
    }
    pub fn enter(&mut self) -> Result<(), RuntimeError> {
        self.seal_schemas()?;
        self.tick()?;
        if self.frames.len() >= self.limits.frames {
            return Err(RuntimeError::budget(
                "call frame",
                self.limits.frames as u64,
                self.frames.len().checked_add(1).map(|n| n as u64),
            ));
        }
        let id = self.next_frame;
        self.next_frame =
            id.checked_add(1)
                .ok_or(RuntimeError::budget("frame identity", u64::MAX, None))?;
        let mut owned = Vec::new();
        for handle in std::mem::take(&mut self.pending) {
            let index = self.index(handle)?;
            if self.slots[index].owner == 0 {
                self.slots[index].owner = id;
                self.slots[index].retained_references = 0;
                self.slots[index].owned_position = owned.len();
                owned.push(handle);
            }
        }
        self.frames.push(Frame {
            id,
            owned,
            semantic_depth: self.semantic_work.depth,
            retained_root: None,
            fresh_start: 0,
        });
        Ok(())
    }
    pub fn allocate(&mut self, value: BigInt) -> Result<Handle, RuntimeError> {
        self.allocate_value(ManagedValue::Int(value))
    }
    fn allocate_value(&mut self, value: ManagedValue) -> Result<Handle, RuntimeError> {
        self.tick()?;
        let owner = self.frames.last().ok_or(RuntimeError::MissingFrame)?.id;
        let owned_position = self.frames.last().expect("validated frame").owned.len();
        if value.bits() > self.limits.bits {
            return Err(RuntimeError::budget(
                "integer bit length",
                self.limits.bits,
                Some(value.bits()),
            ));
        }
        if self.live >= self.limits.values {
            return Err(RuntimeError::budget(
                "live managed values",
                self.limits.values as u64,
                self.live.checked_add(1).map(|n| n as u64),
            ));
        }
        let charge = self.revised_charge(0, value.charge())?;
        let index = if let Some(index) = self.free.pop() {
            self.slots[index].value = Some(value);
            self.slots[index].owner = owner;
            self.slots[index].building = false;
            self.slots[index].retained_references = 0;
            self.slots[index].owned_position = owned_position;
            index
        } else {
            if self.slots.len() >= u32::MAX as usize {
                return Err(RuntimeError::budget(
                    "managed value slots",
                    u32::MAX as u64,
                    self.slots.len().checked_add(1).map(|n| n as u64),
                ));
            }
            self.slots
                .try_reserve(1)
                .map_err(|_| RuntimeError::allocation("managed value slots", Some(1)))?;
            let index = self.slots.len();
            self.slots.push(Slot {
                generation: generation().ok_or(RuntimeError::budget(
                    "handle generations",
                    u32::MAX as u64 - 1,
                    Some(u32::MAX as u64),
                ))?,
                value: Some(value),
                owner,
                building: false,
                retained_references: 0,
                owned_position,
                renewal_next: usize::MAX,
            });
            index
        };
        let handle = ((self.slots[index].generation as u64) << 32) | index as u64;
        self.live += 1;
        self.charged_bytes = charge;
        self.frames
            .last_mut()
            .ok_or(RuntimeError::MissingFrame)?
            .owned
            .push(handle);
        Ok(handle)
    }
    pub fn start_integer(&mut self) -> Result<Handle, RuntimeError> {
        let handle = self.allocate(BigInt::from(0))?;
        let index = self.index(handle)?;
        self.slots[index].building = true;
        Ok(handle)
    }
    pub fn seal_integer(&mut self, handle: Handle) -> Result<(), RuntimeError> {
        let index = self.index(handle)?;
        if !self.slots[index].building
            || !matches!(self.slots[index].value, Some(ManagedValue::Int(_)))
            || self.frames.last().map(|f| f.id) != Some(self.slots[index].owner)
        {
            return Err(RuntimeError::Internal(
                crate::checks::Check::IntegerLiteralBuilderIsNotOwnedByThisFrame,
            ));
        }
        self.slots[index].building = false;
        Ok(())
    }
    /// Append to a fresh literal while it is owned by the current allocation frame.
    pub fn digit(
        &mut self,
        handle: Handle,
        radix: u32,
        digit: u32,
    ) -> Result<Handle, RuntimeError> {
        self.tick()?;
        if ![10, 16].contains(&radix) || digit >= radix {
            return Err(RuntimeError::InvalidDigit);
        }
        let index = self.index(handle)?;
        if self.frames.last().map(|f| f.id) != Some(self.slots[index].owner) {
            return Err(RuntimeError::Internal(
                crate::checks::Check::LiteralBuilderBelongsToAnotherFrame,
            ));
        }
        if !self.slots[index].building {
            return Err(RuntimeError::Internal(
                crate::checks::Check::IntegerValueIsSealed,
            ));
        }
        let Some(ManagedValue::Int(value)) = self.slots[index].value.as_ref() else {
            return Err(RuntimeError::InvalidKind);
        };
        let value = value * radix + digit;
        if value.bits() > self.limits.bits {
            return Err(RuntimeError::budget(
                "integer bit length",
                self.limits.bits,
                Some(value.bits()),
            ));
        }
        let value = ManagedValue::Int(value);
        let old_charge = self.slots[index]
            .value
            .as_ref()
            .expect("occupied slot")
            .charge();
        let charge = self.revised_charge(old_charge, value.charge())?;
        self.slots[index].value = Some(value);
        self.charged_bytes = charge;
        Ok(handle)
    }
    pub fn negate(&mut self, a: Handle) -> Result<Handle, RuntimeError> {
        let value = -self.get(a)?;
        self.allocate(value)
    }
    pub fn add(&mut self, a: Handle, b: Handle) -> Result<Handle, RuntimeError> {
        let value = self.get(a)? + self.get(b)?;
        self.allocate(value)
    }
    pub fn subtract(&mut self, a: Handle, b: Handle) -> Result<Handle, RuntimeError> {
        let value = self.get(a)? - self.get(b)?;
        self.allocate(value)
    }
    pub fn multiply(&mut self, a: Handle, b: Handle) -> Result<Handle, RuntimeError> {
        let left = self.get(a)?;
        let right = self.get(b)?;
        if left.bits() != 0
            && right.bits() != 0
            && left.bits().saturating_add(right.bits()) > self.limits.bits.saturating_add(1)
        {
            return Err(RuntimeError::budget(
                "integer multiplication work bits",
                self.limits.bits.saturating_add(1),
                left.bits().checked_add(right.bits()),
            ));
        }
        let value = left * right;
        self.allocate(value)
    }
    pub fn get_string(&self, handle: Handle) -> Result<&str, RuntimeError> {
        let index = self.index(handle)?;
        if self.slots[index].building {
            return Err(RuntimeError::Internal(
                crate::checks::Check::StringLiteralIsStillUnderConstruction,
            ));
        }
        match self.slots[index].value.as_ref() {
            Some(ManagedValue::String(value)) => Ok(value),
            Some(_) => Err(RuntimeError::InvalidKind),
            None => Err(RuntimeError::InvalidHandle),
        }
    }
    pub fn allocate_string(&mut self, value: String) -> Result<Handle, RuntimeError> {
        if value.len() > self.budgets.string_bytes {
            return Err(RuntimeError::budget(
                "String bytes",
                self.budgets.string_bytes as u64,
                Some(value.len() as u64),
            ));
        }
        self.allocate_value(ManagedValue::String(value))
    }
    pub fn start_string(&mut self) -> Result<Handle, RuntimeError> {
        let handle = self.allocate_string(String::new())?;
        let index = self.index(handle)?;
        self.slots[index].building = true;
        Ok(handle)
    }
    pub fn string_push(&mut self, handle: Handle, scalar: u32) -> Result<(), RuntimeError> {
        self.tick()?;
        let ch = char::from_u32(scalar).ok_or(RuntimeError::InvalidKind)?;
        let index = self.index(handle)?;
        if !self.slots[index].building
            || self.frames.last().map(|f| f.id) != Some(self.slots[index].owner)
        {
            return Err(RuntimeError::Internal(
                crate::checks::Check::StringBuilderIsNotOwnedByThisFrame,
            ));
        }
        let Some(ManagedValue::String(value)) = self.slots[index].value.as_ref() else {
            return Err(RuntimeError::InvalidKind);
        };
        let old_length = value.len();
        let new_length = old_length
            .checked_add(ch.len_utf8())
            .ok_or(RuntimeError::budget(
                "String bytes",
                self.budgets.string_bytes as u64,
                None,
            ))?;
        if new_length > self.budgets.string_bytes {
            return Err(RuntimeError::budget(
                "String bytes",
                self.budgets.string_bytes as u64,
                Some(new_length as u64),
            ));
        }
        let charge = self.revised_charge(128 + old_length * 2, 128 + new_length * 2)?;
        let Some(ManagedValue::String(value)) = self.slots[index].value.as_mut() else {
            return Err(RuntimeError::InvalidKind);
        };
        value
            .try_reserve(ch.len_utf8())
            .map_err(|_| RuntimeError::allocation("String bytes", Some(ch.len_utf8() as u64)))?;
        value.push(ch);
        self.charged_bytes = charge;
        Ok(())
    }
    pub fn seal_string(&mut self, handle: Handle) -> Result<Handle, RuntimeError> {
        let index = self.index(handle)?;
        if !self.slots[index].building
            || !matches!(self.slots[index].value, Some(ManagedValue::String(_)))
            || self.frames.last().map(|f| f.id) != Some(self.slots[index].owner)
        {
            return Err(RuntimeError::Internal(
                crate::checks::Check::StringBuilderIsNotOwnedByThisFrame,
            ));
        }
        self.slots[index].building = false;
        Ok(handle)
    }
    pub fn concatenate(&mut self, left: Handle, right: Handle) -> Result<Handle, RuntimeError> {
        let left = self.get_string(left)?;
        let right = self.get_string(right)?;
        let length = left
            .len()
            .checked_add(right.len())
            .ok_or(RuntimeError::budget(
                "String bytes",
                self.budgets.string_bytes as u64,
                None,
            ))?;
        if length > self.budgets.string_bytes {
            return Err(RuntimeError::budget(
                "String bytes",
                self.budgets.string_bytes as u64,
                Some(length as u64),
            ));
        }
        self.revised_charge(0, 128 + length * 2)?;
        let mut result = String::new();
        result
            .try_reserve(length)
            .map_err(|_| RuntimeError::allocation("String bytes", Some(length as u64)))?;
        result.push_str(left);
        result.push_str(right);
        self.allocate_string(result)
    }
    pub fn string_compare(&mut self, left: Handle, right: Handle) -> Result<i32, RuntimeError> {
        self.tick()?;
        Ok(
            match self
                .get_string(left)?
                .chars()
                .cmp(self.get_string(right)?.chars())
            {
                std::cmp::Ordering::Less => -1,
                std::cmp::Ordering::Equal => 0,
                std::cmp::Ordering::Greater => 1,
            },
        )
    }
    pub fn get_number(&self, handle: Handle) -> Result<&BigRational, RuntimeError> {
        match self.slots[self.index(handle)?].value.as_ref() {
            Some(ManagedValue::Number(value)) => Ok(value),
            Some(_) => Err(RuntimeError::InvalidKind),
            None => Err(RuntimeError::InvalidHandle),
        }
    }
    pub fn allocate_number(&mut self, value: BigRational) -> Result<Handle, RuntimeError> {
        if value.denom() <= &BigInt::from(0) {
            return Err(RuntimeError::InvalidKind);
        }
        let value = BigRational::new(value.numer().clone(), value.denom().clone());
        self.allocate_value(ManagedValue::Number(value))
    }
    pub fn number_new(
        &mut self,
        numerator: Handle,
        denominator: Handle,
    ) -> Result<Handle, RuntimeError> {
        let numerator = self.get(numerator)?.clone();
        let denominator = self.get(denominator)?.clone();
        if denominator <= BigInt::from(0) {
            return Err(RuntimeError::InvalidKind);
        }
        self.allocate_number(BigRational::new(numerator, denominator))
    }
    pub fn as_number(&mut self, integer: Handle) -> Result<Handle, RuntimeError> {
        self.allocate_number(BigRational::from_integer(self.get(integer)?.clone()))
    }
    fn number_work_limit(&self, a: Handle, b: Handle) -> Result<(), RuntimeError> {
        let a = self.get_number(a)?;
        let b = self.get_number(b)?;
        let left = a.numer().bits().max(a.denom().bits());
        let right = b.numer().bits().max(b.denom().bits());
        if left.saturating_add(right).saturating_add(1)
            > self.limits.bits.saturating_mul(2).saturating_add(1)
        {
            return Err(RuntimeError::budget(
                "rational intermediate work bits",
                self.limits.bits.saturating_mul(2).saturating_add(1),
                left.checked_add(right).and_then(|n| n.checked_add(1)),
            ));
        }
        Ok(())
    }
    pub fn number_add(&mut self, a: Handle, b: Handle) -> Result<Handle, RuntimeError> {
        self.number_work_limit(a, b)?;
        let value = self.get_number(a)? + self.get_number(b)?;
        self.allocate_number(value)
    }
    pub fn number_subtract(&mut self, a: Handle, b: Handle) -> Result<Handle, RuntimeError> {
        self.number_work_limit(a, b)?;
        let value = self.get_number(a)? - self.get_number(b)?;
        self.allocate_number(value)
    }
    pub fn number_multiply(&mut self, a: Handle, b: Handle) -> Result<Handle, RuntimeError> {
        self.number_work_limit(a, b)?;
        let value = self.get_number(a)? * self.get_number(b)?;
        self.allocate_number(value)
    }
    pub fn exact_divide(
        &mut self,
        a: Handle,
        b: Handle,
        kind: u32,
    ) -> Result<Handle, RuntimeError> {
        let value = match kind {
            0 => {
                let numerator = self.get(a)?.clone();
                let denominator = self.get(b)?.clone();
                if denominator == BigInt::from(0) {
                    return Err(RuntimeError::InvalidKind);
                }
                BigRational::new(numerator, denominator)
            }
            3 => {
                self.number_work_limit(a, b)?;
                if self.get_number(b)?.numer() == &BigInt::from(0) {
                    return Err(RuntimeError::InvalidKind);
                }
                self.get_number(a)? / self.get_number(b)?
            }
            _ => return Err(RuntimeError::InvalidKind),
        };
        self.allocate_number(value)
    }
    pub fn number_negate(&mut self, a: Handle) -> Result<Handle, RuntimeError> {
        let value = -self.get_number(a)?;
        self.allocate_number(value)
    }
    pub fn number_compare(&mut self, a: Handle, b: Handle) -> Result<i32, RuntimeError> {
        self.tick()?;
        self.number_work_limit(a, b)?;
        Ok(match self.get_number(a)?.cmp(self.get_number(b)?) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        })
    }

    pub fn compare(&mut self, a: Handle, b: Handle) -> Result<i32, RuntimeError> {
        self.tick()?;
        Ok(match self.get(a)?.cmp(self.get(b)?) {
            std::cmp::Ordering::Less => -1,
            std::cmp::Ordering::Equal => 0,
            std::cmp::Ordering::Greater => 1,
        })
    }
    fn release(&mut self, handle: Handle) -> Result<(), RuntimeError> {
        if self.open_streams.remove(&handle) {
            self.leaked_stream = true;
            self.charged_bytes -= 64;
        }
        if let Some(stream) = self.stream_handles.remove(&handle) {
            let _ = self.host.close_stream(stream);
        }
        if self.http_contexts.remove(&handle).is_some() {
            self.charged_bytes -= 128;
        }
        if self.provider_handles.remove(&handle).is_some() {
            self.charged_bytes -= 64;
        }
        if self.image_values.remove(&handle).is_some() {
            self.charged_bytes -= 256;
        }
        if self.audio_values.remove(&handle).is_some() {
            self.charged_bytes -= 256;
        }
        if let Some(program) = self.pattern_programs.remove(&handle) {
            self.charged_bytes -= program.charge;
        }
        if let Some(replacement) = self.pattern_replacements.remove(&handle) {
            self.charged_bytes -= replacement.charge;
        }
        if let Some(bytes) = self.byte_buffers.remove(&handle) {
            self.charged_bytes -= bytes.len() + 64;
        }
        if let Some(grant) = self.cell_grants.remove(&handle) {
            self.host.release_cell(grant);
        }
        if let Some(number) = self.grant_records.remove(&handle) {
            self.release_grant_value(number);
        }
        let index = self.index(handle)?;
        let slot = &mut self.slots[index];
        self.charged_bytes -= slot
            .value
            .as_ref()
            .ok_or(RuntimeError::InvalidHandle)?
            .charge();
        slot.value = None;
        slot.building = false;
        slot.owner = 0;
        slot.retained_references = 0;
        self.live -= 1;
        if let Some(next) = generation() {
            slot.generation = next;
            self.free.push(index);
        }
        Ok(())
    }
    fn validate_value(&self, value: u64, kind: u32) -> Result<(), RuntimeError> {
        match kind {
            0 => {
                self.get(value)?;
                Ok(())
            }
            3 => {
                self.get_number(value)?;
                Ok(())
            }
            4 => {
                self.get_string(value)?;
                Ok(())
            }
            kind if kind >= VARIANT_KIND_BASE => {
                self.variant_schema_index(kind)?;
                if self.variant_kind(value)? == kind {
                    Ok(())
                } else {
                    Err(RuntimeError::InvalidKind)
                }
            }
            kind if kind >= RECORD_KIND_BASE => {
                self.schema_index(kind)?;
                if self.record_kind(value)? == kind {
                    Ok(())
                } else {
                    Err(RuntimeError::InvalidKind)
                }
            }
            1 if value <= 1 => Ok(()),
            2 if value == 0 => Ok(()),
            _ => Err(RuntimeError::InvalidKind),
        }
    }
    /// Retain the next state while reclaiming this iteration's temporaries.
    pub fn renew(&mut self, result: u64, kind: u32) -> Result<u64, RuntimeError> {
        self.validate_value(result, kind)?;
        let owner = self.frames.last().ok_or(RuntimeError::MissingFrame)?.id;
        if self.incremental_renewal() {
            return self.renew_immutable(result, kind, owner);
        }
        let retained = self.leaving_reachable(result, kind, owner)?;
        self.tick()?;
        let owned = std::mem::take(&mut self.frames.last_mut().expect("validated frame").owned);
        for handle in owned {
            if retained.contains(&handle) {
                let index = self.index(handle)?;
                self.slots[index].retained_references = 0;
                self.slots[index].owned_position =
                    self.frames.last().expect("live frame").owned.len();
                self.frames
                    .last_mut()
                    .expect("live frame")
                    .owned
                    .push(handle);
            } else {
                self.release(handle)?;
            }
        }
        let frame = self.frames.last_mut().expect("live frame");
        frame.retained_root = None;
        frame.fresh_start = 0;
        self.sweep_active(&retained)?;
        Ok(result)
    }
    pub fn leave(&mut self, result: u64, kind: u32) -> Result<u64, RuntimeError> {
        self.validate_value(result, kind)?;
        let owner = self.frames.last().ok_or(RuntimeError::MissingFrame)?.id;
        let retained = self.leaving_reachable(result, kind, owner)?;
        let frame = self.frames.pop().ok_or(RuntimeError::MissingFrame)?;
        self.restore_semantic_work(frame.semantic_depth);
        for handle in frame.owned {
            if retained.contains(&handle) {
                let index = self.index(handle)?;
                self.slots[index].retained_references = 0;
                if let Some(parent) = self.frames.last_mut() {
                    self.slots[index].owner = parent.id;
                    self.slots[index].owned_position = parent.owned.len();
                    parent.owned.push(handle);
                } else {
                    self.slots[index].owner = 0;
                    self.roots.push(handle);
                }
            } else {
                self.release(handle)?;
            }
        }
        self.sweep_active(&retained)?;
        Ok(result)
    }
    pub fn tail_begin(&mut self) -> Result<(), RuntimeError> {
        if self.frames.is_empty() {
            return Err(RuntimeError::MissingFrame);
        }
        if !self.pending.is_empty() {
            return Err(RuntimeError::Internal(
                crate::checks::Check::PendingTailRootsAlreadyExist,
            ));
        }
        Ok(())
    }
    pub fn tail_keep(&mut self, handle: Handle) -> Result<(), RuntimeError> {
        let index = self.index(handle)?;
        if self.slots[index].building {
            return Err(RuntimeError::Internal(
                crate::checks::Check::IntegerLiteralIsStillUnderConstruction,
            ));
        }
        if !self.mutable && self.actual_kind(handle)? < RECORD_KIND_BASE {
            self.pending.insert(handle);
            return Ok(());
        }
        let retained = self.reachable(handle, None)?;
        self.pending.extend(retained);
        Ok(())
    }
    pub fn tail_exit(&mut self) -> Result<(), RuntimeError> {
        let active = self.active_reachable()?;
        self.pending.extend(active);
        let frame = self.frames.pop().ok_or(RuntimeError::MissingFrame)?;
        self.restore_semantic_work(frame.semantic_depth);
        for handle in frame.owned {
            if self.pending.contains(&handle) {
                let index = self.index(handle)?;
                self.slots[index].owner = 0;
                self.slots[index].retained_references = 0;
            } else {
                self.release(handle)?;
            }
        }
        self.sweep_active(&BTreeSet::new())?;
        Ok(())
    }
    pub fn application_exit_status(&self) -> u8 {
        self.application_exit
    }
    pub fn finish(&mut self, result: u64, kind: u32) -> Result<String, RuntimeError> {
        if self.leaked_stream || !self.open_streams.is_empty() {
            return Err(RuntimeError::Host(rava_host::HostError::resource(
                "finish program",
                "Stream",
                "an unclosed stream remains",
                "Close every stream on each completion path, including recovery branches.",
            )));
        }
        if !self.io_handles.is_empty() {
            return Err(RuntimeError::Host(rava_host::HostError::resource(
                "finish program",
                "IO owner",
                "an unclosed IO owner remains",
                "Close every IO owner on each completion path.",
            )));
        }
        if !self.frames.is_empty() || !self.pending.is_empty() {
            return Err(RuntimeError::Internal(
                crate::checks::Check::ExecutionHasUnsettledAllocationFrames,
            ));
        }
        self.validate_value(result, kind)?;
        let explicit_status = self.console_exit_status(result, kind)?;
        self.application_exit = explicit_status.unwrap_or(0);
        let text = if explicit_status.is_some() {
            String::new()
        } else {
            match kind {
                0 => format!("{}\n", self.get(result)?),
                1 => {
                    if result == 0 {
                        "false\n".into()
                    } else {
                        "true\n".into()
                    }
                }
                2 => String::new(),
                4 => format!("{}\n", self.get_string(result)?),
                3 => format!("{}\n", number_text(self.get_number(result)?)),
                kind if kind >= RECORD_KIND_BASE => self.render_record(result, kind)?,
                _ => return Err(RuntimeError::InvalidKind),
            }
        };
        for handle in std::mem::take(&mut self.roots) {
            self.release(handle)?;
        }
        if self.live != 0 {
            return Err(RuntimeError::Internal(
                crate::checks::Check::UnrootedValuesRemainAfterExecution,
            ));
        }
        Ok(text)
    }
}

/// A Number as Rava shows it when no rendering was asked for: its exact decimal when the
/// expansion ends (`0.3`, `700.5`, `2400`), otherwise its reduced fraction (`1/3`). Nothing is
/// rounded, so what is shown is always the value.
pub(crate) fn number_text(value: &BigRational) -> String {
    use num_traits::{Signed, Zero};
    let mut rest = value.denom().clone();
    let (mut twos, mut fives) = (0u32, 0u32);
    while (&rest % 2u8).is_zero() {
        rest /= 2u8;
        twos += 1;
    }
    while (&rest % 5u8).is_zero() {
        rest /= 5u8;
        fives += 1;
    }
    if rest != BigInt::from(1) {
        return format!("{}/{}", value.numer(), value.denom());
    }
    let scale = twos.max(fives);
    let digits = (value.numer().abs()
        * BigInt::from(2).pow(scale - twos)
        * BigInt::from(5).pow(scale - fives))
    .to_str_radix(10);
    let sign = if value.is_negative() { "-" } else { "" };
    let scale = scale as usize;
    if scale == 0 {
        return format!("{sign}{digits}");
    }
    let digits = format!("{digits:0>width$}", width = scale + 1);
    let point = digits.len() - scale;
    format!("{sign}{}.{}", &digits[..point], &digits[point..])
}

/// Install explicit native embedding authority after rava_init and before rava_launch.
/// Generated Rava source has no access to this Rust entry point.
pub fn install_native_host(
    host: rava_host::Host,
    grants: Vec<rava_host::Grant>,
) -> Result<(), RuntimeError> {
    install_native_host_and_arguments(host, grants, &[])
}
pub fn install_native_host_and_arguments(
    host: rava_host::Host,
    grants: Vec<rava_host::Grant>,
    input: &[Vec<u8>],
) -> Result<(), RuntimeError> {
    let input = arguments::snapshot_launch_input(input)?;
    abi::install_host(host, grants, input)
}

// These symbols are the native ABI. The export attributes reserve their names.
#[allow(unsafe_code)]
mod abi {
    include!("test_native.rs");
    include!("test_native_example.rs");
    use super::*;
    use std::{
        cell::RefCell,
        io,
        panic::{AssertUnwindSafe, catch_unwind},
    };
    thread_local! {static STATE:RefCell<Runtime>=RefCell::new(Runtime::default());static TASK_ACTIVE:std::cell::Cell<bool>=const {std::cell::Cell::new(false)};static TASK_STACK:std::cell::Cell<(usize,usize)>=const {std::cell::Cell::new((0,0))};static BOUNDARY:std::cell::Cell<bool>=const {std::cell::Cell::new(false)};}
    pub(super) fn handles_panic() -> bool {
        BOUNDARY.try_with(|flag| flag.get()).unwrap_or(false)
            || TASK_ACTIVE.try_with(|flag| flag.get()).unwrap_or(false)
            || TEST_ACTIVE.try_with(|flag| flag.get()).unwrap_or(false)
    }
    struct Boundary(bool);
    impl Drop for Boundary {
        fn drop(&mut self) {
            BOUNDARY.with(|flag| flag.set(self.0));
        }
    }

    /// Register the immutable table emitted by the matching Rava compiler.
    ///
    /// # Safety
    /// `bytes` must point to `length` readable bytes for this call. Generated
    /// callers pass a static LLVM byte array. No pointer is retained.
    #[unsafe(no_mangle)]
    pub unsafe extern "C-unwind" fn rava_diagnostics_register_v1(bytes: *const u8, length: u64) {
        if bytes.is_null() || length > rava_diagnostics::native::MAX_BYTES as u64 {
            fatal(
                "register diagnostic metadata",
                "Native diagnostic metadata pointer or length is invalid.",
            );
        }
        // SAFETY: the native ABI requires a readable compiler-owned byte array;
        // length was bounded above and the owned copy outlives this borrowed slice.
        let owned = unsafe { std::slice::from_raw_parts(bytes, length as usize) }.to_vec();
        if let Err(message) = diagnostics::initialize(&owned) {
            fatal("register diagnostic metadata", message);
        }
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_diagnostics_site_v1(site: u32) {
        if let Err(message) = diagnostics::set(site) {
            fatal("register diagnostic metadata", message);
        }
    }
    /// The program's own call into the bundled library at `site`: where a failure that the
    /// call leads to came from.
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_program_site_v1(site: u32) {
        if let Err(message) = diagnostics::set_program(site) {
            fatal("register diagnostic metadata", message);
        }
    }
    pub(super) fn install_host(
        host: rava_host::Host,
        grants: Vec<rava_host::Grant>,
        input: Vec<Vec<u8>>,
    ) -> Result<(), RuntimeError> {
        STATE
            .try_with(|state| {
                let mut runtime = state
                    .try_borrow_mut()
                    .map_err(|_| RuntimeError::Reentrant)?;
                if !runtime.native_initialized
                    || runtime.native_host_installed
                    || runtime.native_launched
                {
                    return Err(RuntimeError::Host(rava_host::HostError::state(
                        "install native host",
                        "the runtime is uninitialized, already configured or already launched",
                        "Initialize a fresh runtime and install its host before launch.",
                    )));
                }
                runtime.install_host(host, grants)?;
                runtime.native_host_installed = true;
                runtime.launch_input = Some(input);
                Ok(())
            })
            .map_err(|_| {
                RuntimeError::Host(rava_host::HostError::internal(
                    "install native host",
                    "The runtime thread is unavailable.",
                ))
            })?
    }

    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_effect_enter(effects: u32) {
        with(|r| r.effect_enter(effects as u16));
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_effect_exit() {
        with(Runtime::effect_exit);
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_live_enter() {
        with(Runtime::live_enter);
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_live_set(register: u32, value: u64, kind: u32) {
        with(|r| r.live_set(register as usize, value, kind));
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_live_exit() {
        with(Runtime::live_exit);
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_launch_parameter(kind: u32) {
        with(|r| r.launch_begin_parameter(kind));
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_launch_label(scalar: u32) {
        with(|r| r.launch_label_scalar(scalar));
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_launch() {
        with_code("E_GRANT", 1, |r| r.native_launch());
    }
    /// A program using the I/O test registration's operations declares it
    /// before launch, so its launch installs the registration (Design 112,
    /// increment 5). Only compilations that enable them emit this call.
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_test_registration_v1() {
        super::launch::declare_native_test_registration();
    }
    /// A language 0.0.2 executable declares its profile before launch, so its
    /// launch installs the I/O and work policy (Design 112, WP06).
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_language_profile_v1(profile: u32) {
        let profile = match profile {
            1 => rava_core::LanguageProfile::V0_1,
            2 => rava_core::LanguageProfile::V0_2,
            3 => rava_core::LanguageProfile::V0_3,
            _ => fatal("declare the language profile", "unknown language profile"),
        };
        super::launch::declare_native_profile(profile);
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_launch_get(index: u32) -> u64 {
        with(|r| {
            r.launch_values
                .get(index as usize)
                .copied()
                .ok_or(RuntimeError::InvalidHandle)
        })
    }
    /// The adapter call generated code is assembling: its adapter and
    /// operation, its (handle, kind) arguments and its callback arguments.
    struct PendingAdapterCall {
        adapter: u32,
        operation: u32,
        arguments: Vec<(u64, u32)>,
        callbacks: Vec<(usize, adapters::CallbackEntry)>,
    }
    /// The generated trampoline that runs a callback site with a closure;
    /// its arguments come from `rava_callback_argument`.
    type CallbackTrampoline = unsafe extern "C-unwind" fn(u32, u64) -> u64;
    static CALLBACK_TRAMPOLINE: std::sync::OnceLock<CallbackTrampoline> =
        std::sync::OnceLock::new();
    thread_local! {
        static ADAPTER_CALL: RefCell<Option<PendingAdapterCall>> = const { RefCell::new(None) };
        /// The managed arguments of each callback in progress, innermost last.
        static CALLBACK_ARGUMENTS: RefCell<Vec<Vec<u64>>> = const { RefCell::new(Vec::new()) };
    }
    fn pending(update: impl FnOnce(&mut PendingAdapterCall) -> bool) {
        let accepted = ADAPTER_CALL.with(|call| call.borrow_mut().as_mut().is_some_and(update));
        if !accepted {
            fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70);
        }
    }
    /// Begin an admitted native adapter call (Design 61 section 3). Generated
    /// code then passes each argument with `rava_adapter_argument` (or
    /// `rava_adapter_callback` and its parameters) and calls
    /// `rava_adapter_end`; no data pointer crosses the native ABI.
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_adapter_begin(adapter: u32, operation: u32, count: u32) {
        if count > 256 {
            fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70);
        }
        ADAPTER_CALL.with(|call| {
            *call.borrow_mut() = Some(PendingAdapterCall {
                adapter,
                operation,
                arguments: Vec::with_capacity(count as usize),
                callbacks: Vec::new(),
            })
        });
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_adapter_argument(value: u64, kind: u32) {
        pending(|call| {
            if call.arguments.len() >= 256 {
                return false;
            }
            call.arguments.push((value, kind));
            true
        });
    }
    /// A scoped callback argument: the closure, its kind, the trampoline site
    /// that runs it and the kind of its result. Its parameter kinds follow.
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_adapter_callback(value: u64, kind: u32, site: u32, result: u32) {
        pending(|call| {
            if call.arguments.len() >= 256 {
                return false;
            }
            call.callbacks.push((
                call.arguments.len(),
                adapters::CallbackEntry {
                    closure: value,
                    kind,
                    function: site,
                    parameters: Vec::new(),
                    result,
                },
            ));
            call.arguments.push((value, kind));
            true
        });
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_adapter_callback_parameter(kind: u32) {
        pending(|call| match call.callbacks.last_mut() {
            Some((_, entry)) if entry.parameters.len() < 256 => {
                entry.parameters.push(kind);
                true
            }
            _ => false,
        });
    }
    /// Entry code registers the program's callback trampoline once.
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_adapter_callbacks(trampoline: CallbackTrampoline) {
        let _ = CALLBACK_TRAMPOLINE.set(trampoline);
    }
    /// One argument of the innermost callback in progress.
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_callback_argument(index: u32) -> u64 {
        CALLBACK_ARGUMENTS
            .with(|stack| {
                stack
                    .borrow()
                    .last()
                    .and_then(|arguments| arguments.get(index as usize + 1).copied())
            })
            .unwrap_or_else(|| fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70))
    }
    /// Native callbacks: each runs the generated trampoline on this thread
    /// with no runtime borrow held, then copies its result for the adapter.
    struct NativeInvoker<'a> {
        callbacks: &'a [adapters::CallbackEntry],
        limits: rava_adapter_sdk::Limits,
        cancellation: &'a rava_host::transport::Cancellation,
        panic: Option<Box<dyn std::any::Any + Send>>,
    }
    impl rava_adapter_sdk::CallbackInvoker for NativeInvoker<'_> {
        fn invoke(
            &mut self,
            slot: u32,
            depth: u64,
            arguments: Vec<rava_adapter_sdk::Value>,
        ) -> Result<rava_adapter_sdk::Value, rava_adapter_sdk::AdapterFault> {
            adapters::in_callback(depth, || self.run(slot, arguments))
        }
        fn cancelled(&self) -> bool {
            self.cancellation.is_cancelled()
        }
    }
    impl NativeInvoker<'_> {
        fn run(
            &mut self,
            slot: u32,
            arguments: Vec<rava_adapter_sdk::Value>,
        ) -> Result<rava_adapter_sdk::Value, rava_adapter_sdk::AdapterFault> {
            let entry = self.callbacks.get(slot as usize).ok_or(
                rava_adapter_sdk::AdapterFault::implementation("stale-callback"),
            )?;
            let trampoline = *CALLBACK_TRAMPOLINE.get().ok_or(
                rava_adapter_sdk::AdapterFault::implementation("callback-unavailable"),
            )?;
            let limits = self.limits;
            let handles = STATE
                .with(|state| {
                    let mut runtime = state.try_borrow_mut().map_err(|_| ())?;
                    Ok::<_, ()>(runtime.adapter_callback_arguments(&limits, entry, arguments))
                })
                .map_err(|()| {
                    rava_adapter_sdk::AdapterFault::implementation("callback-unavailable")
                })??;
            CALLBACK_ARGUMENTS.with(|stack| stack.borrow_mut().push(handles));
            // SAFETY: the trampoline is generated code for this program; it
            // reads its arguments from `rava_callback_argument` and returns
            // the dispatch function's managed result.
            let outcome = catch_unwind(AssertUnwindSafe(|| unsafe {
                trampoline(entry.function, entry.closure)
            }));
            CALLBACK_ARGUMENTS.with(|stack| stack.borrow_mut().pop());
            let value = match outcome {
                Ok(value) => value,
                Err(payload) => {
                    // A Rava fault inside the callback ends the call; it is
                    // raised again once the adapter has returned.
                    self.panic = Some(payload);
                    return Err(rava_adapter_sdk::AdapterFault::Cancelled);
                }
            };
            STATE
                .with(|state| {
                    let mut runtime = state.try_borrow_mut().map_err(|_| ())?;
                    Ok::<_, ()>(runtime.adapter_callback_result(&limits, entry, value))
                })
                .map_err(|()| {
                    rava_adapter_sdk::AdapterFault::implementation("callback-unavailable")
                })?
        }
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_adapter_end(out: u32) -> u64 {
        let Some(call) = ADAPTER_CALL.with(|call| call.borrow_mut().take()) else {
            fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70);
        };
        let prepared = with(|r| {
            r.adapter_prepare(
                call.adapter,
                call.operation,
                &call.arguments,
                call.callbacks,
            )
        });
        let Some(set) = adapters::registered_set() else {
            fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70);
        };
        let mut invoker = NativeInvoker {
            callbacks: &prepared.callbacks,
            limits: prepared.limits,
            cancellation: &prepared.cancellation,
            panic: None,
        };
        let values = prepared.values.clone();
        let result =
            {
                let mut context = rava_adapter_sdk::CallContext::new(
                    prepared.limits,
                    adapters::next_generation(),
                    Some(&mut invoker),
                )
                .with_callback_depth(adapters::callback_depth());
                // A panic inside the adapter becomes an execution fault with its
                // own diagnostic; its message is the adapter's text, which default
                // failures never print (Design 61 N23).
                let _boundary = Boundary(BOUNDARY.with(|flag| flag.replace(true)));
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    set.call(prepared.adapter, prepared.operation, values, &mut context)
                }));
                context.settle(outcome.unwrap_or_else(|_| {
                    Err(rava_adapter_sdk::AdapterFault::implementation("panic"))
                }))
            };
        if let Some(payload) = invoker.panic.take() {
            std::panic::resume_unwind(payload);
        }
        with(|r| r.adapter_publish(prepared, result, out))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_collection(
        operation: u32,
        a: u64,
        ak: u32,
        b: u64,
        bk: u32,
        c: u64,
        ck: u32,
        d: u64,
        dk: u32,
        out: u32,
    ) -> u64 {
        with(|r| {
            let op = rava_core::CollectionOp::from_code(operation)
                .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
            let arguments = [(a, ak), (b, bk), (c, ck), (d, dk)];
            let arguments = arguments
                .get(..op.arity())
                .ok_or(RuntimeError::InvalidKind)?;
            r.collection(operation, arguments, out)
        })
    }
    /// Five-argument operations keep the earlier four-slot entry compatible.
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_collection5(
        operation: u32,
        a: u64,
        ak: u32,
        b: u64,
        bk: u32,
        c: u64,
        ck: u32,
        d: u64,
        dk: u32,
        e: u64,
        ek: u32,
        out: u32,
    ) -> u64 {
        with(|r| {
            let op = rava_core::CollectionOp::from_code(operation)
                .map_err(|e| RuntimeError::Verification(Box::new(e)))?;
            if op.arity() != 5 {
                return Err(RuntimeError::InvalidKind);
            }
            r.collection(
                operation,
                &[(a, ak), (b, bk), (c, ck), (d, dk), (e, ek)],
                out,
            )
        })
    }
    /// # Safety
    /// `bytes` points to the compiler-emitted immutable identity table for `length` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C-unwind" fn rava_type_nominal(kind: u32, bytes: *const u8, length: u64) {
        if bytes.is_null() || length > 65_536 {
            fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70);
        }
        // Native ABI boundary: generated code supplies a static constant of this length.
        let bytes = unsafe { std::slice::from_raw_parts(bytes, length as usize) };
        with(|runtime| runtime.type_nominal_json(kind, bytes));
    }
    /// # Safety
    /// `bytes` points to the compiler-emitted immutable checked rule descriptor.
    #[unsafe(no_mangle)]
    pub unsafe extern "C-unwind" fn rava_type_rule(bytes: *const u8, length: u64) {
        if bytes.is_null() || length > 65_536 {
            fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70);
        }
        let bytes = unsafe { std::slice::from_raw_parts(bytes, length as usize) };
        with(|runtime| runtime.type_rule_json(bytes));
    }
    /// # Safety
    /// `bytes` names the compiler-emitted immutable checked type form.
    #[unsafe(no_mangle)]
    pub unsafe extern "C-unwind" fn rava_type_form(
        kind: u32,
        bytes: *const u8,
        length: u64,
        visibility: u32,
    ) {
        if bytes.is_null() || length > 65_536 {
            fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70);
        }
        // The generated constant and its admitted length share the artifact.
        let bytes = unsafe { std::slice::from_raw_parts(bytes, length as usize) };
        let rule_public = match visibility {
            0 => None,
            1 => Some(false),
            2 => Some(true),
            _ => fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70),
        };
        with(|runtime| runtime.type_form_json(kind, bytes, rule_public));
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_type_role(kind: u32, role: u32) {
        with(|r| r.type_role(kind, role));
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_type_label(kind: u32, scalar: u32) {
        with(|r| r.type_label(kind, scalar));
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_exact_divide(a: u64, b: u64, kind: u32) -> u64 {
        with(|r| r.exact_divide(a, b, kind))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_invalid_function() -> ! {
        fail(RuntimeError::UninitializedFunction, "E_HOST_RUNTIME", 70)
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_variant_schema_begin(kind: u32, cases: u32) {
        with(|r| r.variant_schema_begin(kind, cases as usize));
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_variant_schema_name(kind: u32, case: i32, scalar: u32) {
        with(|r| {
            if case < -1 {
                return Err(RuntimeError::InvalidKind);
            }
            r.variant_schema_name(
                kind,
                if case == -1 {
                    None
                } else {
                    Some(case as usize)
                },
                scalar,
            )
        });
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_variant_schema_case(kind: u32, case: u32, payload_kind: u32) {
        with(|r| r.variant_schema_case(kind, case as usize, payload_kind));
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_variant_new(
        kind: u32,
        case: u32,
        value: u64,
        payload_kind: u32,
    ) -> u64 {
        with(|r| r.new_variant(kind, case as usize, value, payload_kind))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_variant_is(value: u64, kind: u32, case: u32) -> u64 {
        with(|r| r.is_variant_case(value, kind, case as usize).map(u64::from))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_variant_payload(
        value: u64,
        kind: u32,
        case: u32,
        payload_kind: u32,
    ) -> u64 {
        with(|r| r.variant_payload(value, kind, case as usize, payload_kind))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_variant_compare(a: u64, b: u64) -> i32 {
        with(|r| r.variant_compare(a, b))
    }

    fn fail(error: RuntimeError, code: &'static str, status: i32) -> ! {
        STATE.with(|state| {
            if let Ok(mut runtime) = state.try_borrow_mut() {
                runtime.settle_semantic_work();
            }
        });
        let error = error.at(diagnostics::Origin::Native(diagnostics::current()));
        if TASK_ACTIVE.with(|active| active.get()) || TEST_ACTIVE.with(|active| active.get()) {
            std::panic::resume_unwind(Box::new(error));
        }
        diagnostics::failure(&error, code);
        std::process::exit(status)
    }
    fn fatal(operation: &str, message: impl std::fmt::Display) -> ! {
        fail(
            RuntimeError::Host(rava_host::HostError::internal(
                operation,
                message.to_string(),
            )),
            "E_HOST_RUNTIME",
            70,
        )
    }
    fn with<T>(operation: impl FnOnce(&mut Runtime) -> Result<T, RuntimeError>) -> T {
        with_code("E_HOST_RUNTIME", 70, operation)
    }
    fn with_code<T>(
        code: &'static str,
        status: i32,
        operation: impl FnOnce(&mut Runtime) -> Result<T, RuntimeError>,
    ) -> T {
        let _boundary = Boundary(BOUNDARY.with(|flag| flag.replace(true)));
        match catch_unwind(AssertUnwindSafe(|| {
            STATE.with(|state| {
                let mut runtime = state
                    .try_borrow_mut()
                    .map_err(|_| RuntimeError::Reentrant)?;
                operation(&mut runtime)
            })
        })) {
            Ok(Ok(value)) => value,
            Ok(Err(error)) => fail(error, code, status),
            Err(payload) => fail(
                match payload.downcast::<RuntimeError>() {
                    Ok(error) => *error,
                    Err(_) => {
                        RuntimeError::Internal(crate::checks::Check::RuntimeOperationPanicked)
                    }
                },
                code,
                status,
            ),
        }
    }
    /// The generated callback uses C-unwind and unwind tables. Each worker installs
    /// its own runtime, catches callback failure, and restores the previous TLS state.
    fn invoke_task(
        runtime: &mut Runtime,
        value: u64,
        callback: extern "C-unwind" fn(u64) -> u64,
    ) -> Result<u64, RuntimeError> {
        let stack = worker_stack_bounds()?;
        let previous_stack = TASK_STACK.with(|slot| slot.replace(stack));
        let installed = std::mem::take(runtime);
        let previous = STATE.with(|state| state.replace(installed));
        let was_active = TASK_ACTIVE.with(|active| active.replace(true));
        let previous_site = diagnostics::replace(0);
        let result = catch_unwind(AssertUnwindSafe(|| callback(value)));
        let failed_site = diagnostics::replace(previous_site);
        let finished = STATE.with(|state| state.replace(previous));
        TASK_ACTIVE.with(|active| active.set(was_active));
        TASK_STACK.with(|slot| slot.set(previous_stack));
        *runtime = finished;
        if result.is_err() {
            runtime.settle_semantic_work();
        }
        result.map_err(|payload| {
            (match payload.downcast::<RuntimeError>() {
                Ok(error) => *error,
                Err(_) => RuntimeError::Internal(crate::checks::Check::NativeTaskPanicked),
            })
            .at(diagnostics::Origin::Native(failed_site))
        })
    }
    #[cfg(test)]
    #[test]
    fn task_failure_restores_joiner_and_keeps_worker_origin() {
        extern "C-unwind" fn callback(_: u64) -> u64 {
            with(|r| {
                r.enter()?;
                r.begin_semantic_work()?;
                r.semantic_work_tick()
            });
            diagnostics::replace(77);
            fail(
                RuntimeError::budget("integer bit length", 8, Some(9)),
                "E_HOST_RUNTIME",
                70,
            )
        }
        diagnostics::replace(31);
        let mut runtime = Runtime::default();
        let error = invoke_task(&mut runtime, 0, callback).unwrap_err();
        assert_eq!(runtime.semantic_work.depth, 0);
        assert_eq!(error.origin(), Some(diagnostics::Origin::Native(77)));
        assert_eq!(diagnostics::current(), 31);
        assert_eq!(tasks::task_error_code(&error), "task-resource-limit");
        diagnostics::replace(0);
    }
    /// # Safety
    /// `bytes` names the compiler-emitted immutable registration table of `length` bytes.
    #[unsafe(no_mangle)]
    pub unsafe extern "C-unwind" fn rava_semantics_register_v1(bytes: *const u8, length: u64) {
        if bytes.is_null()
            || length > rava_core::concepts::registration::MAX_REGISTRATION_BYTES as u64
        {
            fail(RuntimeError::InvalidKind, "E_HOST_RUNTIME", 70);
        }
        // Native ABI boundary: generated code retains this static table for the call.
        let bytes = unsafe { std::slice::from_raw_parts(bytes, length as usize) };
        with(|r| r.register_semantics_json(bytes));
    }
    pub(super) fn require_semantics() {
        with(|r| r.require_semantics());
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_semantic_work_begin_v1() {
        with(|r| r.begin_semantic_work());
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_semantic_work_tick_v1() {
        with(|r| r.semantic_work_tick());
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_semantic_work_end_v1() {
        with(|r| r.end_semantic_work());
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_task_poll() {
        if TASK_ACTIVE.with(|active| active.get()) {
            with(|runtime| runtime.task_checkpoint());
        }
    }
    fn worker_stack_bounds() -> Result<(usize, usize), RuntimeError> {
        #[cfg(target_os = "macos")]
        {
            // SAFETY: pthread_self returns the current live thread; these read-only
            // queries describe its existing stack and retain no pointers.
            let (top, size) = unsafe {
                let thread = libc::pthread_self();
                (
                    libc::pthread_get_stackaddr_np(thread) as usize,
                    libc::pthread_get_stacksize_np(thread),
                )
            };
            top.checked_sub(size)
                .filter(|_| size >= 1024 * 1024)
                .map(|low| (low, top))
                .ok_or_else(|| RuntimeError::Host(rava_host::HostError::stack(size)))
        }
        #[cfg(target_os = "linux")]
        {
            // SAFETY: the initialized pthread attributes describe this live thread;
            // getstack writes the two local outputs, and destroy releases attributes.
            unsafe {
                let mut attrs = std::mem::MaybeUninit::<libc::pthread_attr_t>::uninit();
                let status = libc::pthread_getattr_np(libc::pthread_self(), attrs.as_mut_ptr());
                if status != 0 {
                    return Err(RuntimeError::Host(rava_host::HostError::io(
                        "query task thread attributes",
                        None,
                        &std::io::Error::from_raw_os_error(status),
                    )));
                }
                let mut attrs = attrs.assume_init();
                let mut base = std::ptr::null_mut();
                let mut size = 0;
                let status = libc::pthread_attr_getstack(&attrs, &mut base, &mut size);
                libc::pthread_attr_destroy(&mut attrs);
                if status != 0 {
                    return Err(RuntimeError::Host(rava_host::HostError::io(
                        "query task stack bounds",
                        None,
                        &std::io::Error::from_raw_os_error(status),
                    )));
                }
                if size < 1024 * 1024 {
                    return Err(RuntimeError::Host(rava_host::HostError::stack(size)));
                }
                let low = base as usize;
                low.checked_add(size)
                    .map(|high| (low, high))
                    .ok_or_else(|| RuntimeError::Host(rava_host::HostError::stack(size)))
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "linux")))]
        Err(RuntimeError::Host(rava_host::HostError::state(
            "query task stack",
            "the host has no supported stack profile",
            "Run the supported macOS or Linux profile.",
        )))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_task_stack_check(required: u64) {
        if !TASK_ACTIVE.with(|active| active.get()) {
            return;
        }
        let marker = 0u8;
        let here = std::ptr::addr_of!(marker) as usize;
        let (low, high) = TASK_STACK.with(|slot| slot.get());
        if here <= low || here >= high {
            fail(
                RuntimeError::Internal(
                    crate::checks::Check::TheTaskStackPointerIsOutsideItsRegisteredBounds,
                ),
                "E_HOST_RUNTIME",
                70,
            );
        }
        let requested = required.checked_add(512 * 1024);
        if requested.is_none_or(|n| n > (here - low) as u64) {
            fail(
                RuntimeError::budget(
                    "task native stack bytes",
                    (high - low) as u64,
                    requested.and_then(|n| n.checked_add((high - here) as u64)),
                ),
                "E_HOST_RUNTIME",
                70,
            );
        }
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_tasks(
        callback: Option<extern "C-unwind" fn(u64) -> u64>,
        jobs: u64,
        jobs_kind: u32,
        maximum: u64,
        maximum_kind: u32,
        authority: u64,
        authority_kind: u32,
        output: u32,
        callback_result: u32,
        until: u32,
    ) -> u64 {
        with(|runtime| {
            let callback = callback.ok_or(RuntimeError::InvalidKind)?;
            if until > 1 {
                return Err(RuntimeError::InvalidKind);
            }
            runtime.run_task_batch(
                tasks::TaskCall {
                    arguments: [
                        (jobs, jobs_kind),
                        (maximum, maximum_kind),
                        (authority, authority_kind),
                    ],
                    output,
                    callback_result,
                    until_imperfect: until != 0,
                },
                |child, value| invoke_task(child, value, callback),
            )
        })
    }
    /// `run workers` (Design 112, WP06 increment 4): the callback is the
    /// worker wrapper of the plans' dispatcher.
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub extern "C-unwind" fn rava_workers(
        callback: Option<extern "C-unwind" fn(u64, u64) -> u64>,
        plans: u64,
        plans_kind: u32,
        channels: u64,
        channels_kind: u32,
        maximum: u64,
        maximum_kind: u32,
        wait: u64,
        wait_kind: u32,
        authority: u64,
        authority_kind: u32,
        output: u32,
        closure: u32,
        ports: u32,
        callback_result: u32,
    ) -> u64 {
        with(|runtime| {
            let callback = callback.ok_or(RuntimeError::InvalidKind)?;
            runtime.run_workers(
                super::work::WorkersCall {
                    arguments: [
                        (plans, plans_kind),
                        (channels, channels_kind),
                        (maximum, maximum_kind),
                        (wait, wait_kind),
                        (authority, authority_kind),
                    ],
                    output,
                    closure,
                    ports,
                    callback_result,
                },
                |child, closure, ports| invoke_worker(child, closure, ports, callback),
            )
        })
    }
    #[unsafe(no_mangle)]
    #[allow(clippy::too_many_arguments)]
    pub extern "C-unwind" fn rava_serve_http(
        callback: Option<extern "C-unwind" fn(u64, u64, u64) -> u64>,
        listener: u64,
        listener_kind: u32,
        context_value: u64,
        context_kind: u32,
        handler: u64,
        handler_kind: u32,
        output: u32,
        closure: u32,
        request: u32,
        context: u32,
        callback_result: u32,
        effects: u32,
    ) -> u64 {
        with(|runtime| {
            let callback = callback.ok_or(RuntimeError::InvalidKind)?;
            let effects = u16::try_from(effects).map_err(|_| RuntimeError::InvalidKind)?;
            runtime.serve_http(
                super::httpserver::ServeCall {
                    arguments: [
                        (listener, listener_kind),
                        (context_value, context_kind),
                        (handler, handler_kind),
                    ],
                    output,
                    closure,
                    request,
                    context,
                    callback_result,
                    effects,
                },
                |child, closure, request, context| {
                    invoke_http_handler(child, closure, request, context, callback)
                },
            )
        })
    }
    /// Run a worker's dispatcher in its own runtime, as a task's job runs.
    fn invoke_http_handler(
        runtime: &mut Runtime,
        closure: u64,
        request: u64,
        context: u64,
        callback: extern "C-unwind" fn(u64, u64, u64) -> u64,
    ) -> Result<u64, RuntimeError> {
        let stack = worker_stack_bounds()?;
        let previous_stack = TASK_STACK.with(|slot| slot.replace(stack));
        let installed = std::mem::take(runtime);
        let previous = STATE.with(|state| state.replace(installed));
        let was_active = TASK_ACTIVE.with(|active| active.replace(true));
        let previous_site = diagnostics::replace(0);
        let result = catch_unwind(AssertUnwindSafe(|| callback(closure, request, context)));
        let failed_site = diagnostics::replace(previous_site);
        let finished = STATE.with(|state| state.replace(previous));
        TASK_ACTIVE.with(|active| active.set(was_active));
        TASK_STACK.with(|slot| slot.set(previous_stack));
        *runtime = finished;
        if result.is_err() {
            runtime.settle_semantic_work();
        }
        result.map_err(|payload| {
            (match payload.downcast::<RuntimeError>() {
                Ok(error) => *error,
                Err(_) => RuntimeError::Internal(crate::checks::Check::NativeTaskPanicked),
            })
            .at(diagnostics::Origin::Native(failed_site))
        })
    }
    /// Run a worker's dispatcher in its own runtime, as a task's job runs.
    fn invoke_worker(
        runtime: &mut Runtime,
        closure: u64,
        ports: u64,
        callback: extern "C-unwind" fn(u64, u64) -> u64,
    ) -> Result<u64, RuntimeError> {
        let stack = worker_stack_bounds()?;
        let previous_stack = TASK_STACK.with(|slot| slot.replace(stack));
        let installed = std::mem::take(runtime);
        let previous = STATE.with(|state| state.replace(installed));
        let was_active = TASK_ACTIVE.with(|active| active.replace(true));
        let previous_site = diagnostics::replace(0);
        let result = catch_unwind(AssertUnwindSafe(|| callback(closure, ports)));
        let failed_site = diagnostics::replace(previous_site);
        let finished = STATE.with(|state| state.replace(previous));
        TASK_ACTIVE.with(|active| active.set(was_active));
        TASK_STACK.with(|slot| slot.set(previous_stack));
        *runtime = finished;
        if result.is_err() {
            runtime.settle_semantic_work();
        }
        result.map_err(|payload| {
            (match payload.downcast::<RuntimeError>() {
                Ok(error) => *error,
                Err(_) => RuntimeError::Internal(crate::checks::Check::NativeTaskPanicked),
            })
            .at(diagnostics::Origin::Native(failed_site))
        })
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_init() {
        #[cfg(unix)]
        {
            // SAFETY: The generated executable owns its process signal policy.
            // This installs the platform's SIG_IGN constant before Rava tasks start.
            if unsafe { libc::signal(libc::SIGPIPE, libc::SIG_IGN) } == libc::SIG_ERR {
                fatal(
                    "initialize output signal policy",
                    std::io::Error::last_os_error(),
                );
            }
        }
        use rava_source::diagnostic::configuration::{positive, size};
        let configure =
            || -> Result<_, rava_source::diagnostic::configuration::ConfigurationError> {
                let heap_budget = size("RAVA_MAX_HEAP_BYTES", 64 * 1024 * 1024)?;
                let defaults = Limits::default();
                let steps = std::env::var_os("RAVA_MAX_STEPS")
                    .map(|_| positive("RAVA_MAX_STEPS", u64::MAX))
                    .transpose()?;
                let limits = Limits {
                    values: size("RAVA_MAX_VALUES", defaults.values)?,
                    frames: size("RAVA_MAX_FRAMES", defaults.frames)?,
                    bits: positive("RAVA_MAX_BITS", defaults.bits)?,
                    steps,
                };
                Ok((
                    limits,
                    heap_budget,
                    ServiceLimits::from_lookup(positive)?,
                    TaskLimits::from_lookup(positive)?,
                    AudioLimits::from_lookup(positive)?,
                    ImageLimits::from_lookup(positive)?,
                    Budgets::from_lookup(positive)?,
                ))
            };
        let (limits, heap_budget, service_limits, task_limits, audio_limits, image_limits, budgets) =
            configure().unwrap_or_else(|error| fail(error.into(), "E_HOST_RUNTIME", 70));
        with(|r| {
            if !r.frames.is_empty() {
                return Err(RuntimeError::Internal(
                    crate::checks::Check::RuntimeAlreadyRunning,
                ));
            }
            *r = Runtime::with_heap_budget(limits, heap_budget).with_budgets(budgets);
            r.native_initialized = true;
            r.service_limits = service_limits;
            r.task_limits = task_limits;
            r.audio_limits = audio_limits;
            r.image_limits = image_limits;
            Ok(())
        });
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_record_schema_begin(kind: u32, count: u32) {
        with(|r| r.schema_begin(kind, count as usize))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_record_schema_name(kind: u32, field: u32, scalar: u32) {
        with(|r| {
            r.schema_name(
                kind,
                if field == u32::MAX {
                    None
                } else {
                    Some(field as usize)
                },
                scalar,
            )
        })
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_record_schema_field(kind: u32, field: u32, value_kind: u32) {
        with(|r| r.schema_field(kind, field as usize, value_kind))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_record_schemas_seal() {
        with(Runtime::seal_schemas)
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_record_new(kind: u32) -> u64 {
        with(|r| r.start_record(kind))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_record_set(record: u64, field: u32, value: u64, kind: u32) {
        with(|r| r.record_set(record, field as usize, value, kind))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_record_seal(record: u64) -> u64 {
        with(|r| r.seal_record(record))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_record_get(
        record: u64,
        record_kind: u32,
        field: u32,
        kind: u32,
    ) -> u64 {
        with(|r| r.project_record(record, record_kind, field as usize, kind))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_record_equal(a: u64, b: u64) -> u64 {
        with(|r| r.record_equal(a, b).map(u64::from))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_frame_enter() {
        with(Runtime::enter)
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_scope_renew(value: u64, kind: u32) -> u64 {
        with(|r| r.renew(value, kind))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_frame_leave(value: u64, kind: u32) -> u64 {
        with(|r| r.leave(value, kind))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_tail_begin() {
        with(Runtime::tail_begin)
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_tail_keep(value: u64) {
        with(|r| r.tail_keep(value))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_tail_exit() {
        with(Runtime::tail_exit)
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_int_new() -> u64 {
        with(Runtime::start_integer)
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_int_seal(value: u64) {
        with(|r| r.seal_integer(value))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_int_digit(value: u64, radix: u32, digit: u32) -> u64 {
        with(|r| r.digit(value, radix, digit))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_int_negate(value: u64) -> u64 {
        with(|r| r.negate(value))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_int_add(a: u64, b: u64) -> u64 {
        with(|r| r.add(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_int_subtract(a: u64, b: u64) -> u64 {
        with(|r| r.subtract(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_int_multiply(a: u64, b: u64) -> u64 {
        with(|r| r.multiply(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_int_compare(a: u64, b: u64) -> i32 {
        with(|r| r.compare(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_number_new(numerator: u64, denominator: u64) -> u64 {
        with(|r| r.number_new(numerator, denominator))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_number_from_int(value: u64) -> u64 {
        with(|r| r.as_number(value))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_number_add(a: u64, b: u64) -> u64 {
        with(|r| r.number_add(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_number_subtract(a: u64, b: u64) -> u64 {
        with(|r| r.number_subtract(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_number_multiply(a: u64, b: u64) -> u64 {
        with(|r| r.number_multiply(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_number_negate(a: u64) -> u64 {
        with(|r| r.number_negate(a))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_number_compare(a: u64, b: u64) -> i32 {
        with(|r| r.number_compare(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_string_new() -> u64 {
        with(Runtime::start_string)
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_string_push(value: u64, scalar: u32) {
        with(|r| r.string_push(value, scalar))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_string_seal(value: u64) -> u64 {
        with(|r| r.seal_string(value))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_string_concatenate(a: u64, b: u64) -> u64 {
        with(|r| r.concatenate(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_string_compare(a: u64, b: u64) -> i32 {
        with(|r| r.string_compare(a, b))
    }
    #[unsafe(no_mangle)]
    pub extern "C-unwind" fn rava_finish(value: u64, kind: u32) -> i32 {
        let text = with(|r| r.finish(value, kind));
        match rava_source::diagnostic::output::write_all(&mut io::stdout().lock(), text.as_bytes())
        {
            Ok(()) => with(|r| Ok(i32::from(r.application_exit_status()))),
            Err(error) => {
                diagnostics::emit(&error.diagnostic(), diagnostics::current());
                74
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn runtime() -> Runtime {
        let mut r = Runtime::default();
        r.enter().unwrap();
        r
    }
    #[test]
    fn exact_arithmetic() {
        let mut r = runtime();
        let a = r
            .allocate(BigInt::parse_bytes(b"123456789012345678901234567890", 10).unwrap())
            .unwrap();
        let b = r.allocate(BigInt::from(7)).unwrap();
        let c = r.multiply(a, b).unwrap();
        assert_eq!(
            r.get(c).unwrap().to_string(),
            "864197523086419752308641975230"
        );
        let c = r.leave(c, 0).unwrap();
        assert_eq!(r.finish(c, 0).unwrap(), "864197523086419752308641975230\n");
        assert_eq!(r.live_values(), 0);
    }
    #[test]
    fn expired_handles() {
        let mut r = runtime();
        let a = r.allocate(BigInt::from(42)).unwrap();
        r.leave(0, 2).unwrap();
        assert_eq!(r.get(a).unwrap_err(), RuntimeError::InvalidHandle);
        r.enter().unwrap();
        let b = r.allocate(BigInt::from(9)).unwrap();
        assert_ne!(a, b);
        assert!(r.get(a).is_err());
    }
    #[test]
    fn return_keeps_ancestor_values() {
        let mut r = runtime();
        let a = r.allocate(BigInt::from(42)).unwrap();
        r.enter().unwrap();
        let _ = r.allocate(BigInt::from(99)).unwrap();
        assert_eq!(r.leave(a, 0).unwrap(), a);
        assert_eq!(r.live_values(), 1);
        assert_eq!(*r.get(a).unwrap(), BigInt::from(42));
    }
    #[test]
    fn tail_transfer_is_bounded() {
        let mut r = runtime();
        let mut value = r.allocate(BigInt::from(0)).unwrap();
        for _ in 0..100_000 {
            let one = r.allocate(BigInt::from(1)).unwrap();
            value = r.add(value, one).unwrap();
            r.tail_begin().unwrap();
            r.tail_keep(value).unwrap();
            r.tail_keep(value).unwrap();
            r.tail_exit().unwrap();
            r.enter().unwrap();
            assert_eq!(r.live_values(), 1);
            assert_eq!(r.frame_count(), 1);
        }
        assert_eq!(r.get(value).unwrap().to_string(), "100000");
    }
    #[test]
    fn tail_keeps_ancestor_borrow() {
        let mut r = runtime();
        let root = r.allocate(BigInt::from(7)).unwrap();
        r.enter().unwrap();
        let temporary = r.allocate(BigInt::from(3)).unwrap();
        r.tail_begin().unwrap();
        r.tail_keep(root).unwrap();
        r.tail_exit().unwrap();
        r.enter().unwrap();
        assert!(r.get(temporary).is_err());
        assert!(r.get(root).is_ok());
        r.leave(root, 0).unwrap();
        assert_eq!(r.live_values(), 1);
    }

    #[test]
    fn scalar_tail_roots_keep_values_and_work_budgets() {
        for mutable in [false, true] {
            let mut r = runtime();
            r.mutable = mutable;
            let integer = r.allocate(BigInt::from(42)).unwrap();
            let number = r
                .allocate_number(BigRational::new(1.into(), 3.into()))
                .unwrap();
            let string = r
                .allocate_value(ManagedValue::String("retained".into()))
                .unwrap();
            let steps = r.steps;
            for handle in [integer, number, string, integer] {
                r.tail_keep(handle).unwrap();
            }
            assert_eq!(r.pending.len(), 3);
            assert_eq!(r.steps, steps);
            r.tail_exit().unwrap();
            r.enter().unwrap();
            assert_eq!(r.get(integer).unwrap(), &BigInt::from(42));
            assert_eq!(
                r.get_number(number).unwrap(),
                &BigRational::new(1.into(), 3.into())
            );
            assert_eq!(r.get_string(string).unwrap(), "retained");
            assert!(r.pending.is_empty());
            assert_eq!(r.live_values(), 3);
        }
    }

    #[test]
    fn scalar_tail_roots_validate_before_retaining() {
        let mut r = runtime();
        let stale = r.allocate(BigInt::from(1)).unwrap();
        r.leave(0, 2).unwrap();
        r.enter().unwrap();
        assert_eq!(r.tail_keep(stale), Err(RuntimeError::InvalidHandle));
        let unfinished = r.start_integer().unwrap();
        assert_eq!(
            r.tail_keep(unfinished),
            Err(RuntimeError::Internal(
                crate::checks::Check::IntegerLiteralIsStillUnderConstruction
            ))
        );
        assert!(r.pending.is_empty());
        r.seal_integer(unfinished).unwrap();
        r.tail_keep(unfinished).unwrap();
        assert!(r.pending.contains(&unfinished));
    }
    #[test]
    fn budgets_and_digit_validation() {
        let mut r = Runtime::new(Limits {
            values: 2,
            bits: 8,
            frames: 1,
            steps: None,
        });
        r.enter().unwrap();
        assert!(matches!(
            r.enter(),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "call frame",
                ..
            }))
        ));
        let a = r.allocate(BigInt::from(255)).unwrap();
        let b = r.allocate(BigInt::from(2)).unwrap();
        assert!(matches!(
            r.multiply(a, b),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "integer multiplication work bits",
                ..
            }))
        ));
        assert!(r.allocate(BigInt::from(0)).is_err());
        assert_eq!(r.digit(a, 10, 12).unwrap_err(), RuntimeError::InvalidDigit);
        assert_eq!(*r.get(a).unwrap(), BigInt::from(255));
    }
    #[test]
    fn zero_product_respects_numeric_limit() {
        let mut r = Runtime::new(Limits {
            bits: 8,
            ..Limits::default()
        });
        r.enter().unwrap();
        let a = r.allocate(BigInt::from(255)).unwrap();
        let z = r.allocate(BigInt::from(0)).unwrap();
        let product = r.multiply(a, z).unwrap();
        assert_eq!(*r.get(product).unwrap(), BigInt::from(0));
    }
    #[test]
    fn step_limit() {
        let mut r = Runtime::new(Limits {
            steps: Some(1),
            ..Limits::default()
        });
        r.enter().unwrap();
        assert!(matches!(
            r.allocate(BigInt::from(0)),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "execution step",
                ..
            }))
        ));
    }
    #[test]
    fn bool_unit_and_bad_kind() {
        let mut r = runtime();
        assert_eq!(r.leave(2, 1), Err(RuntimeError::InvalidKind));
        r.leave(1, 1).unwrap();
        assert_eq!(r.finish(1, 1).unwrap(), "true\n");
        let mut r = runtime();
        r.leave(0, 2).unwrap();
        assert_eq!(r.finish(0, 2).unwrap(), "");
    }
    #[test]
    fn builder_ownership() {
        let mut r = runtime();
        let a = r.allocate(BigInt::from(1)).unwrap();
        r.enter().unwrap();
        assert!(r.digit(a, 10, 2).is_err());
        assert_eq!(*r.get(a).unwrap(), BigInt::from(1));
    }
}

#[cfg(test)]
mod number_tests {
    use super::*;
    fn number(r: &mut Runtime, n: i64, d: i64) -> Handle {
        r.allocate_number(BigRational::new(n.into(), d.into()))
            .unwrap()
    }
    #[test]
    fn exact_decimal_identity() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let tenth = number(&mut r, 1, 10);
        let fifth = number(&mut r, 1, 5);
        let result = r.number_add(tenth, fifth).unwrap();
        let expected = number(&mut r, 3, 10);
        assert_eq!(r.number_compare(result, expected).unwrap(), 0);
        r.leave(result, 3).unwrap();
        assert_eq!(r.finish(result, 3).unwrap(), "0.3\n");
        assert_eq!(r.live_values(), 0);
    }
    #[test]
    fn kinds_and_denominator_are_checked() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let integer = r.allocate(42.into()).unwrap();
        let numeric = r.as_number(integer).unwrap();
        assert_eq!(r.get(numeric), Err(RuntimeError::InvalidKind));
        assert_eq!(r.get_number(integer), Err(RuntimeError::InvalidKind));
        let zero = r.allocate(0.into()).unwrap();
        assert_eq!(r.number_new(integer, zero), Err(RuntimeError::InvalidKind));
        assert_eq!(r.leave(numeric, 0), Err(RuntimeError::InvalidKind));
        r.leave(numeric, 3).unwrap();
        assert_eq!(r.finish(numeric, 3).unwrap(), "42\n");
    }
    #[test]
    fn rational_tail_frames_reclaim_temporaries() {
        let mut r = Runtime::new(Limits {
            values: 8,
            frames: 2,
            ..Limits::default()
        });
        r.enter().unwrap();
        let mut sum = number(&mut r, 0, 1);
        for _ in 0..10000 {
            let tenth = number(&mut r, 1, 10);
            sum = r.number_add(sum, tenth).unwrap();
            r.tail_begin().unwrap();
            r.tail_keep(sum).unwrap();
            r.tail_exit().unwrap();
            r.enter().unwrap();
            assert_eq!(r.live_values(), 1);
        }
        r.leave(sum, 3).unwrap();
        assert_eq!(r.finish(sum, 3).unwrap(), "1000\n");
    }
    #[test]
    fn numerator_and_denominator_limits() {
        let mut r = Runtime::new(Limits {
            bits: 8,
            ..Limits::default()
        });
        r.enter().unwrap();
        assert!(matches!(
            r.allocate_number(BigRational::new(1.into(), 257.into())),
            Err(RuntimeError::Limit(_))
        ));
        let n = number(&mut r, 255, 1);
        let two = number(&mut r, 2, 1);
        assert!(matches!(
            r.number_multiply(n, two),
            Err(RuntimeError::Limit(_))
        ));
    }
    #[test]
    fn independent_small_fraction_cross_products() {
        for n in -32i64..32 {
            for d in 1i64..17 {
                let mut r = Runtime::default();
                r.enter().unwrap();
                let left = number(&mut r, n, d);
                let right = number(&mut r, d, n.abs() + 1);
                let sum = r.number_add(left, right).unwrap();
                let actual = r.get_number(sum).unwrap();
                assert_eq!(
                    actual.numer() * BigInt::from(d * (n.abs() + 1)),
                    actual.denom() * BigInt::from(n * (n.abs() + 1) + d * d)
                );
                let product = r.number_multiply(left, right).unwrap();
                let actual = r.get_number(product).unwrap();
                assert_eq!(
                    actual.numer() * BigInt::from(n.abs() + 1),
                    actual.denom() * BigInt::from(n)
                );
            }
        }
    }
}

#[cfg(test)]
mod construction_tests {
    use super::*;
    #[test]
    fn literal_values_are_sealed_before_use() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let value = r.start_integer().unwrap();
        r.digit(value, 10, 4).unwrap();
        r.digit(value, 10, 2).unwrap();
        assert!(r.get(value).is_err());
        assert!(r.tail_keep(value).is_err());
        assert!(r.leave(value, 0).is_err());
        r.seal_integer(value).unwrap();
        assert_eq!(r.get(value).unwrap(), &BigInt::from(42));
        assert!(r.digit(value, 10, 3).is_err());
        assert!(r.seal_integer(value).is_err());
        assert_eq!(r.get(value).unwrap(), &BigInt::from(42));
        r.leave(value, 0).unwrap();
        assert_eq!(r.finish(value, 0).unwrap(), "42\n");
        assert_eq!(r.charged_bytes(), 0);
    }
    #[test]
    fn allocated_values_are_immutable() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let value = r.allocate(42.into()).unwrap();
        assert!(r.digit(value, 10, 0).is_err());
        assert_eq!(r.get(value).unwrap(), &BigInt::from(42));
    }
    #[test]
    fn builder_is_local_to_its_frame() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let value = r.start_integer().unwrap();
        r.enter().unwrap();
        assert!(r.digit(value, 10, 7).is_err());
        assert!(r.seal_integer(value).is_err());
        r.leave(0, 2).unwrap();
        r.digit(value, 10, 7).unwrap();
        r.seal_integer(value).unwrap();
    }
    #[test]
    fn aggregate_budget_returns_charge_after_reclamation() {
        let mut r = Runtime::with_heap_budget(Limits::default(), 260);
        r.enter().unwrap();
        let a = r.allocate(1.into()).unwrap();
        assert_eq!(r.charged_bytes(), 130);
        r.enter().unwrap();
        r.allocate(2.into()).unwrap();
        assert!(matches!(
            r.allocate(3.into()),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "managed value bytes",
                ..
            }))
        ));
        assert_eq!(r.live_values(), 2);
        r.leave(0, 2).unwrap();
        assert_eq!(r.charged_bytes(), 130);
        r.allocate(4.into()).unwrap();
        r.leave(a, 0).unwrap();
        r.finish(a, 0).unwrap();
        assert_eq!(r.charged_bytes(), 0);
    }
    #[test]
    fn builder_budget_failure_preserves_previous_value() {
        let mut r = Runtime::with_heap_budget(Limits::default(), 130);
        r.enter().unwrap();
        let value = r.start_integer().unwrap();
        r.digit(value, 10, 2).unwrap();
        r.digit(value, 10, 5).unwrap();
        r.digit(value, 10, 5).unwrap();
        assert!(matches!(
            r.digit(value, 10, 0),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "managed value bytes",
                ..
            }))
        ));
        r.seal_integer(value).unwrap();
        assert_eq!(r.get(value).unwrap(), &BigInt::from(255));
        assert_eq!(r.charged_bytes(), 130);
    }
}

#[cfg(test)]
mod string_value_tests {
    use super::*;
    #[test]
    fn unicode_builders_are_sealed_and_reclaimed() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let value = r.start_string().unwrap();
        for ch in "Olá 😀".chars() {
            r.string_push(value, ch as u32).unwrap();
        }
        assert!(r.get_string(value).is_err());
        assert!(r.seal_integer(value).is_err());
        assert!(r.string_push(value, 0xd800).is_err());
        r.seal_string(value).unwrap();
        assert_eq!(r.get_string(value).unwrap(), "Olá 😀");
        assert!(r.string_push(value, 65).is_err());
        r.leave(value, 4).unwrap();
        assert_eq!(r.finish(value, 4).unwrap(), "Olá 😀\n");
        assert_eq!(r.charged_bytes(), 0);
    }
    #[test]
    fn exact_concatenation_and_order() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let a = r.allocate_string("e\u{301}".into()).unwrap();
        let b = r.allocate_string("é".into()).unwrap();
        assert_ne!(r.string_compare(a, b).unwrap(), 0);
        let joined = r.concatenate(a, b).unwrap();
        assert_eq!(r.get_string(joined).unwrap(), "e\u{301}é");
        assert_eq!(r.get_string(a).unwrap(), "e\u{301}");
        assert_eq!(r.get_string(b).unwrap(), "é");
    }
    #[test]
    fn string_budgets_preserve_existing_data() {
        let mut r = Runtime::with_heap_budget(Limits::default(), 130);
        r.enter().unwrap();
        let value = r.start_string().unwrap();
        r.string_push(value, 65).unwrap();
        assert!(matches!(
            r.string_push(value, 66),
            Err(RuntimeError::Limit(ResourceLimit {
                resource: "managed value bytes",
                ..
            }))
        ));
        r.seal_string(value).unwrap();
        assert_eq!(r.get_string(value).unwrap(), "A");
        assert!(r.allocate_string("x".repeat(MAX_STRING_BYTES + 1)).is_err());
    }
    #[test]
    fn string_returns_and_tail_calls_keep_roots() {
        let mut r = Runtime::with_heap_budget(
            Limits {
                values: 8,
                frames: 2,
                ..Limits::default()
            },
            4096,
        );
        r.enter().unwrap();
        let mut value = r.allocate_string("α".into()).unwrap();
        for _ in 0..10000 {
            let empty = r.allocate_string(String::new()).unwrap();
            value = r.concatenate(value, empty).unwrap();
            r.tail_begin().unwrap();
            r.tail_keep(value).unwrap();
            r.tail_exit().unwrap();
            r.enter().unwrap();
            assert_eq!(r.live_values(), 1);
        }
        r.leave(value, 4).unwrap();
        assert_eq!(r.finish(value, 4).unwrap(), "α\n");
        assert_eq!(r.charged_bytes(), 0);
    }
    #[test]
    fn mixed_handle_kinds_fail_at_the_boundary() {
        let mut r = Runtime::default();
        r.enter().unwrap();
        let s = r.allocate_string("42".into()).unwrap();
        let n = r.allocate(42.into()).unwrap();
        assert_eq!(r.get(s), Err(RuntimeError::InvalidKind));
        assert_eq!(r.get_number(s), Err(RuntimeError::InvalidKind));
        assert_eq!(r.get_string(n), Err(RuntimeError::InvalidKind));
        assert_eq!(r.concatenate(n, s), Err(RuntimeError::InvalidKind));
    }
}
