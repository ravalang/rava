//! Captured input and evidence transport shared by the paired test engines.
//! Preparation owns source/identity checks; START is the runtime authority gate.
use rava_diagnostics::test_sources::{ResolvedSourceInput, ResolvedSourceKind, SourceMap};
use rava_host::{test_capsule as capsule, test_process as process};
use rava_source::{Diagnostic, SourceLimit, SourceSnapshot, SourceStore, Span};
use serde_json::{Value, json};
use std::{
    fs::File,
    mem::size_of,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread::JoinHandle,
    time::Duration,
};
mod example;

pub fn toolchain_identity() -> capsule::ToolchainIdentity {
    capsule::ToolchainIdentity {
        compiler_digest: rava_stdlib::COMPILER_DIGEST.into(),
        catalog_digest: rava_stdlib::CORE_CATALOG_DIGEST.into(),
        bundle_digest: rava_stdlib::BUNDLE_DIGEST.into(),
        bridge_digest: rava_stdlib::BRIDGE_DIGEST.into(),
    }
}
pub fn fault(message: impl Into<String>) -> Diagnostic {
    rava_host::HostError::internal("execute isolated test", message.into()).diagnostic("E_TEST")
}
pub struct Worker {
    pub capsule: capsule::WorkerCapsule,
    pub sources: SourceMap,
    pub cancellation: rava_host::transport::Cancellation,
    channels: Arc<Mutex<process::WorkerChannels>>,
    root: capsule::RootPin,
    stopped: Arc<AtomicBool>,
    observer: Option<JoinHandle<()>>,
    signals: Arc<process::SignalCancellation>,
    retained: std::collections::BTreeMap<String, Arc<SourceSnapshot>>,
    metadata_base: usize,
    native_example: Option<example::NativeExampleContext>,
}
impl Worker {
    pub fn inherit(engine: capsule::Engine, binding: Option<&str>) -> Result<Self, String> {
        let signals = Arc::new(process::SignalCancellation::install().map_err(|e| e.to_string())?);
        let mut channels = process::WorkerChannels::inherit().map_err(|e| e.to_string())?;
        let base = fixed_metadata();
        let capsule =
            capsule::WorkerCapsule::read(&mut channels.capsule, base).map_err(|e| e.to_string())?;
        let executable = if engine == capsule::Engine::Native {
            Some(
                File::open(std::env::current_exe().map_err(|e| e.to_string())?)
                    .map_err(|e| e.to_string())?,
            )
        } else {
            None
        };
        let (root, admission) = capsule
            .validate_worker(
                &toolchain_identity(),
                rava_stdlib::TARGET,
                engine,
                binding,
                executable.as_ref(),
                base,
            )
            .map_err(|e| e.to_string())?;
        let metadata_base = admission.map_or(base, |a| a.metadata_bytes);
        let (sources, retained) = source_map(&capsule, metadata_base)?;
        Ok(Self {
            capsule,
            sources,
            cancellation: Default::default(),
            channels: Arc::new(Mutex::new(channels)),
            root,
            stopped: Arc::new(AtomicBool::new(false)),
            observer: None,
            retained,
            metadata_base,
            native_example: None,
            signals,
        })
    }
    pub fn base_snapshot(&self) -> &str {
        self.capsule.binding().snapshot
    }
    pub fn binding_digest(&self) -> &str {
        self.capsule.binding_digest()
    }
    pub fn catalog_digest(&self) -> &str {
        self.capsule.binding().toolchain.catalog_digest.as_str()
    }
    pub fn example_payload(&self) -> Option<&capsule::Payload> {
        self.capsule.binding().example_input
    }
    pub fn requires_example_evidence(&self) -> bool {
        self.capsule.version() == 2
            && matches!(
                self.capsule.binding().test,
                capsule::TestIdentity::Example(_)
            )
    }
    pub fn generated_source(&self, name: &str, digest: &str) -> Option<&Arc<SourceSnapshot>> {
        let payload = self.example_payload()?;
        if payload.sha256 != digest {
            return None;
        }
        let source = if let capsule::WorkerCapsule::Resolved(capsule) = &self.capsule {
            let input = capsule.binding.sources.rows().iter().find(|row| {
                row.kind == capsule::SourceKind2::Example
                    && row.name == name
                    && row.digest == digest
            })?;
            &self
                .sources
                .resolved_original(input.original.file, input.original.revision)?
                .snapshot
        } else {
            self.retained_source(name, digest)?
        };
        (source.text() == payload.text).then_some(source)
    }
    fn retained_source(&self, name: &str, digest: &str) -> Option<&Arc<SourceSnapshot>> {
        let mut rows = self
            .capsule
            .binding()
            .sources
            .filter(|row| row.name == name && row.digest == digest);
        let selected = rows.next()?;
        if rows.any(|row| row.key != selected.key) {
            return None;
        }
        match selected.original {
            Some(original) => Some(
                &self
                    .sources
                    .resolved_original(original.file, original.revision)?
                    .snapshot,
            ),
            None => self.retained.get(selected.key),
        }
    }
    fn retained_metadata_bytes(&self) -> usize {
        self.metadata_base
            .saturating_add(self.sources.resolved_metadata_bytes().unwrap_or(0))
    }
    pub fn remaining_metadata_bytes(&self) -> usize {
        capsule::MAX_RESOLVED_METADATA.saturating_sub(self.retained_metadata_bytes())
    }
    pub fn retain_example_metadata(&mut self, bytes: usize) -> Result<(), String> {
        let updated = self
            .metadata_base
            .checked_add(bytes)
            .ok_or("test metadata allowance")?;
        if bytes > self.remaining_metadata_bytes() {
            return Err("test metadata allowance".into());
        }
        self.sources
            .set_resolved_retained_metadata(updated)
            .map_err(|e| format!("{e:?}"))?;
        self.metadata_base = updated;
        Ok(())
    }
    fn frame_profile(&self, value: &mut Value) {
        if self.capsule.version() == 2 {
            value["version"] = 2.into();
            value["identity_profile"] = self.capsule.identity_profile().into();
            value["snapshot"] = self.base_snapshot().into();
        }
    }
    pub fn identity(&self) -> process::ControlIdentity {
        process::ControlIdentity {
            prepared_digest: self.capsule.prepared_digest().into(),
            export_digest: self.capsule.binding().export_digest.into(),
        }
    }
    pub fn start(&mut self) -> Result<bool, String> {
        self.capsule
            .recheck_root(&self.root, self.retained_metadata_bytes())
            .map_err(|e| e.to_string())?;
        let accepted = self
            .channels
            .lock()
            .map_err(|_| "test channel lock")?
            .ready_and_wait_start(&self.identity())
            .map_err(|e| e.to_string())?;
        if !accepted {
            return Ok(false);
        }
        self.capsule
            .recheck_root(&self.root, self.retained_metadata_bytes())
            .map_err(|e| e.to_string())?;
        let channels = self.channels.clone();
        let stopped = self.stopped.clone();
        let cancellation = self.cancellation.clone();
        let signals = self.signals.clone();
        self.observer = Some(
            std::thread::Builder::new()
                .name("rava-test-control".into())
                .spawn(move || {
                    while !stopped.load(Ordering::Acquire) {
                        let cancelled = channels.lock().map_or(true, |mut channels| {
                            channels.control_cancelled().unwrap_or(true)
                        });
                        if cancelled || signals.cancellation().load(Ordering::Acquire) {
                            cancellation.cancel();
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(true)
    }
    /// Resolve recorded grant mappings only after START; resource acquisition
    /// remains owned by the engine's ordinary fresh Host.
    pub fn selections(&self) -> Result<rava_host::LaunchSelections, Diagnostic> {
        self.capsule
            .recheck_root(&self.root, self.retained_metadata_bytes())
            .map_err(|e| fault(e.to_string()))?;
        let binding = self.capsule.binding();
        if binding.parameters.is_empty() && binding.mappings.is_empty() {
            return Ok(Default::default());
        }
        let parameters = binding
            .parameters
            .iter()
            .map(|p| (p.label.clone(), p.kind.clone()))
            .collect::<Vec<_>>();
        rava_host::launch_selections(
            binding.manifest.ok_or_else(|| {
                fault("A configured standalone test has no manifest grant namespace.")
            })?,
            &self.root.path,
            binding.mappings,
            &parameters,
        )
        .map_err(|e| e.diagnostic("E_GRANT"))
    }
    pub fn declaration(&self) -> Option<Span> {
        let declaration = self.capsule.binding().declaration?;
        let source = match declaration.original {
            Some(original) => {
                &self
                    .sources
                    .resolved_original(original.file, original.revision)?
                    .snapshot
            }
            None => self.retained.get(declaration.source)?,
        };
        source
            .span(declaration.start as usize..declaration.end as usize)
            .ok()
    }
    pub fn native_error(
        &self,
        error: &super::RuntimeError,
        table: &rava_diagnostics::native::Table,
    ) -> Result<Diagnostic, String> {
        let site = match error.origin() {
            Some(super::diagnostics::Origin::Native(site)) => table.site(site),
            _ => None,
        };
        let operation = site.map_or("test execution", |s| s.operation.as_str());
        let mut diagnostic = error.diagnostic("E_RUNTIME", operation);
        if let Some(site) = site {
            let native = table
                .sources
                .get(site.source)
                .ok_or("native source identity")?;
            let source = self
                .retained_source(&native.name, &native.hash)
                .ok_or("unretained native failure source")?;
            let span = source
                .span(site.bytes.clone())
                .map_err(|_| "native failure byte range")?;
            diagnostic.labels.push(rava_source::Label {
                span,
                message: String::new(),
                primary: true,
            });
            if let Some(explanation) = &mut diagnostic.explanation {
                for fact in &mut explanation.facts {
                    if fact.origin.is_none() {
                        fact.origin = Some(span);
                    }
                }
            }
        }
        Ok(diagnostic)
    }
    fn stop_observer(&mut self) -> Result<(), String> {
        self.stopped.store(true, Ordering::Release);
        if let Some(observer) = self.observer.take() {
            observer
                .join()
                .map_err(|_| "test cancellation observer failed")?;
        }
        Ok(())
    }
    pub fn preparation_failure(&mut self, diagnostics: &mut [Diagnostic]) -> Result<(), String> {
        let mut frame = json!({"schema":"rava.test-preparation", "version":1,
            "prepared_digest":self.capsule.prepared_digest(),
            "export_digest":self.capsule.binding().export_digest,"diagnostics":[]});
        self.frame_profile(&mut frame);
        let bytes = self.frame(&mut frame, diagnostics)?;
        self.channels
            .lock()
            .map_err(|_| "test channel lock")?
            .preparation_failure(&self.identity(), &bytes)
            .map_err(|e| e.to_string())
    }
    pub fn result(
        &mut self,
        assertion: &str,
        diagnostics: &mut [Diagnostic],
    ) -> Result<(), String> {
        self.stop_observer()?;
        let mut frame = json!({"schema":"rava.test-result", "version":1,
            "export_digest":self.capsule.binding().export_digest,
            "test":self.capsule.binding().test,"assertion":assertion,"diagnostics":[]});
        self.frame_profile(&mut frame);
        let bytes = self.frame(&mut frame, diagnostics)?;
        self.channels
            .lock()
            .map_err(|_| "test channel lock")?
            .result(&self.identity(), &bytes)
            .map_err(|e| e.to_string())
    }
    pub fn result_with_evidence(
        &mut self,
        assertion: &str,
        diagnostics: &mut [Diagnostic],
        context: &dyn rava_diagnostics::test_sources::EvidenceIdentityContext,
    ) -> Result<(), String> {
        self.stop_observer()?;
        let mut frame = json!({"schema":"rava.test-result","version":1,
            "export_digest":self.capsule.binding().export_digest,
            "test":self.capsule.binding().test,"assertion":assertion,"diagnostics":[]});
        self.frame_profile(&mut frame);
        let bytes = self.frame_with(&mut frame, diagnostics, Some(context))?;
        self.channels
            .lock()
            .map_err(|_| "test channel lock")?
            .result(&self.identity(), &bytes)
            .map_err(|e| e.to_string())
    }
    fn frame(&self, frame: &mut Value, diagnostics: &mut [Diagnostic]) -> Result<Vec<u8>, String> {
        self.frame_with(
            frame,
            diagnostics,
            self.native_example.as_ref().map(|context| {
                context as &dyn rava_diagnostics::test_sources::EvidenceIdentityContext
            }),
        )
    }
    fn frame_with(
        &self,
        frame: &mut Value,
        diagnostics: &mut [Diagnostic],
        context: Option<&dyn rava_diagnostics::test_sources::EvidenceIdentityContext>,
    ) -> Result<Vec<u8>, String> {
        use rava_diagnostics::wire::{self, WireError};
        let evidence = context
            .map(|context| self.sources.with_evidence(context))
            .transpose()
            .map_err(|e| format!("{e:?}"))?;
        loop {
            frame["diagnostics"] = json!([]);
            let mut used = rava_source::canonical::encoded_len(frame, process::STATE_LIMIT)
                .map_err(|e| format!("test envelope admission: {e:?}"))?;
            let mut values = Vec::new();
            let mut limit = false;
            for diagnostic in diagnostics.iter() {
                let joined = (|| {
                    let bytes = wire::encode_diagnostic(
                        &self.sources.sources(),
                        diagnostic,
                        process::STATE_LIMIT,
                    )?;
                    let mut value = wire::decode_diagnostic(&bytes)?;
                    if let Some(evidence) = &evidence {
                        evidence.into_portable(&mut value)?;
                    } else {
                        self.sources.into_portable(&mut value)?;
                    }
                    Ok::<_, WireError>(value)
                })();
                match joined {
                    Ok(value) => {
                        let separator = usize::from(!values.is_empty());
                        let remaining = process::STATE_LIMIT
                            .saturating_sub(used)
                            .saturating_sub(separator);
                        match rava_source::canonical::encoded_len(
                            &value,
                            remaining.saturating_add(1),
                        ) {
                            Ok(length) => {
                                used += length - 1 + separator;
                                values.push(value);
                            }
                            Err(rava_source::canonical::Error::Limit) => {
                                limit = true;
                                break;
                            }
                            Err(error) => {
                                return Err(format!("test diagnostic admission: {error:?}"));
                            }
                        }
                    }
                    Err(WireError::Limit) => {
                        limit = true;
                        break;
                    }
                    Err(error) => return Err(format!("{error:?}")),
                }
            }
            if !limit {
                frame["diagnostics"] = values.into();
                match rava_source::canonical::encode(frame, process::STATE_LIMIT) {
                    Ok(bytes) => return Ok(bytes),
                    Err(rava_source::canonical::Error::Limit) => {}
                    Err(error) => return Err(format!("test result encoding: {error:?}")),
                }
            }
            let mut changed = false;
            for diagnostic in diagnostics.iter_mut().rev() {
                let removed = diagnostic.notes.pop().is_some();
                diagnostic
                    .presentation_clipping
                    .notes
                    .truncate(diagnostic.notes.len());
                if let Some(explanation) = &mut diagnostic.explanation {
                    let proposal = !removed && explanation.proposals.pop().is_some();
                    changed |= proposal;
                    changed |=
                        rava_source::evidence::narrow_retained(explanation, !removed && !proposal)
                            .map_err(|e| format!("test evidence admission: {e:?}"))?;
                }
                changed |= removed;
            }
            if !changed {
                return Err("The test result exceeds the encoded transport limit.".into());
            }
        }
    }
}
// Headers and shared control allocations stay live throughout preparation.
fn fixed_metadata() -> usize {
    size_of::<Worker>()
        + size_of::<Mutex<process::WorkerChannels>>()
        + size_of::<process::SignalCancellation>()
        + size_of::<AtomicBool>()
        + size_of::<[usize; 8]>()
}
type LegacySources = std::collections::BTreeMap<String, Arc<SourceSnapshot>>;
fn source_map(
    capsule: &capsule::WorkerCapsule,
    retained_bytes: usize,
) -> Result<(SourceMap, LegacySources), String> {
    let binding = capsule.binding();
    if let capsule::WorkerCapsule::Resolved(value) = capsule {
        let rows = value
            .binding
            .sources
            .rows()
            .iter()
            .map(|row| ResolvedSourceInput {
                kind: match row.kind {
                    capsule::SourceKind2::Module => ResolvedSourceKind::Module,
                    capsule::SourceKind2::Manifest => ResolvedSourceKind::Manifest,
                    capsule::SourceKind2::Example => ResolvedSourceKind::Example,
                },
                key: &row.key,
                digest: &row.digest,
                original: (row.original.file, row.original.revision),
                name: &row.name,
                text: &row.text,
            });
        let map = SourceMap::from_resolved(binding.snapshot, rows, retained_bytes)
            .map_err(|e| format!("{e:?}"))?;
        return Ok((map, LegacySources::new()));
    }
    let mut sources = SourceMap::new(binding.snapshot.into()).map_err(|e| format!("{e:?}"))?;
    let mut store = SourceStore::default();
    let mut retained = LegacySources::new();
    for input in binding.sources {
        let source = store
            .add(
                input.name,
                input.text.as_bytes(),
                SourceLimit {
                    max_bytes: capsule::MAX_PROJECT_BYTES,
                },
            )
            .map_err(|e| format!("{e:?}"))?;
        sources
            .insert(input.key.into(), input.digest.into(), source.clone())
            .map_err(|e| format!("{e:?}"))?;
        retained.insert(input.key.into(), source);
    }
    Ok((sources, retained))
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.stop_observer();
    }
}

#[cfg(test)]
mod tests;
