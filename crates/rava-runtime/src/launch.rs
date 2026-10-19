//! Explicit launcher-owned argument capture and grants shared by both engines.
use super::*;
use num_traits::ToPrimitive;
use rava_host::{Grant, Host, HostError, IOWorkPolicy, Kind, LaunchSelections};
use std::sync::atomic::{AtomicBool, AtomicU8};

/// The language profile this native executable declared, as `LanguageProfile as u8`.
static NATIVE_PROFILE: AtomicU8 = AtomicU8::new(0);
/// Whether this native executable uses the I/O test registration.
static NATIVE_TEST_REGISTRATION: AtomicBool = AtomicBool::new(false);

pub(crate) fn declare_native_test_registration() {
    NATIVE_TEST_REGISTRATION.store(true, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn declare_native_profile(profile: rava_core::LanguageProfile) {
    NATIVE_PROFILE.store(profile as u8, std::sync::atomic::Ordering::Relaxed);
}

pub(crate) fn native_profile() -> rava_core::LanguageProfile {
    match NATIVE_PROFILE.load(std::sync::atomic::Ordering::Relaxed) {
        2 => rava_core::LanguageProfile::V0_3,
        1 => rava_core::LanguageProfile::V0_2,
        _ => rava_core::LanguageProfile::V0_1,
    }
}

/// A fresh launch host. Language 0.2 launches supply the release I/O and work
/// policy, starting the process guard, before any grant is installed; a guard
/// that cannot start refuses the launch (Design 63 section 7).
pub fn launch_host(profile: rava_core::LanguageProfile) -> Result<Host, RuntimeError> {
    launch_with(profile, false)
}

/// The launch host for `program`: its profile's policy, and the I/O test
/// registration when the program uses its operations (Design 112, increment
/// 5).
pub fn program_host(program: &rava_core::VerifiedProgram) -> Result<Host, RuntimeError> {
    launch_with(program.profile(), program.test_registration())
}

/// The launch host for this executable, from its declarations.
pub(crate) fn native_host() -> Result<Host, RuntimeError> {
    launch_with(
        native_profile(),
        NATIVE_TEST_REGISTRATION.load(std::sync::atomic::Ordering::Relaxed),
    )
}

fn launch_with(
    profile: rava_core::LanguageProfile,
    test_registration: bool,
) -> Result<Host, RuntimeError> {
    let mut host = Host::real();
    if profile >= rava_core::LanguageProfile::V0_2 {
        let policy =
            IOWorkPolicy::release(rava_host::RELEASE_CLEANUP_GRACE).map_err(RuntimeError::Host)?;
        host.install_io_work(policy).map_err(RuntimeError::Host)?;
    }
    if test_registration {
        host.install_test_io().map_err(RuntimeError::Host)?;
    }
    Ok(host)
}
use rava_source::diagnostic::{FactValue, Reason};
impl Runtime {
    pub fn install_host(&mut self, host: Host, grants: Vec<Grant>) -> Result<(), RuntimeError> {
        if self.live != 0 || !self.grants.is_empty() {
            return Err(RuntimeError::Host(HostError::state(
                "install host",
                "execution has begun or grants are already installed",
                "Install the host before allocating values or installing launch grants.",
            )));
        }
        self.host = host;
        self.grants = grants;
        Ok(())
    }
    /// Existing embedding entry points continue to supply no application input.
    pub fn grant_arguments(
        &mut self,
        parameters: &[(String, u32)],
    ) -> Result<Vec<u64>, RuntimeError> {
        self.entry_arguments(parameters, &[])
    }
    pub fn entry_arguments(
        &mut self,
        parameters: &[(String, u32)],
        input: &[Vec<u8>],
    ) -> Result<Vec<u64>, RuntimeError> {
        let result = self.entry_arguments_inner(parameters, input);
        if result.is_err() {
            self.grants.clear();
            self.host = Host::real();
        }
        result
    }
    fn entry_arguments_inner(
        &mut self,
        parameters: &[(String, u32)],
        input: &[Vec<u8>],
    ) -> Result<Vec<u64>, RuntimeError> {
        use crate::arguments::{ArgumentLaunchError, validate_launch_input};
        validate_launch_input(input).map_err(|error| RuntimeError::Launch(Box::new(error)))?;
        let arguments = parameters
            .iter()
            .filter(|(_, kind)| self.role(*kind) == 37)
            .count();
        if arguments > 1 {
            return Err(RuntimeError::InvalidKind);
        }
        if arguments == 0 && !input.is_empty() {
            return Err(RuntimeError::Launch(Box::new(
                ArgumentLaunchError::UnexpectedInput { count: input.len() },
            )));
        }
        // An optional parameter whose label the launch left without a grant receives `absent`
        // and consumes no grant.
        let absent = self.host.absent_entry_labels().clone();
        let grant_count = parameters
            .iter()
            .filter(|(label, kind)| {
                self.role(*kind) != 37
                    && !(self.optional_grant(*kind).is_some() && absent.contains(label))
            })
            .count();
        if grant_count != self.grants.len() {
            return Err(RuntimeError::Host({
                let mut error = HostError::selection(
                    "main",
                    "exactly one grant per capability parameter",
                    &parameters
                        .iter()
                        .filter(|(_, kind)| self.role(*kind) != 37)
                        .map(|p| p.0.clone())
                        .collect::<Vec<_>>(),
                    "Install grants in capability-parameter order before execution.",
                );
                error.fact(FactValue::Arity {
                    role: "launch grants".into(),
                    expected: grant_count,
                    actual: self.grants.len(),
                });
                error
            }));
        }
        let mut grant_index = 0;
        for (label, kind) in parameters {
            if self.role(*kind) == 37 {
                rava_core::arguments::validate_shape(self, *kind)
                    .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
            } else if let Some(inner) = self.optional_grant(*kind) {
                if !absent.contains(label) {
                    self.host
                        .validate(self.grants[grant_index], self.capability_kind(inner)?)
                        .map_err(RuntimeError::Host)?;
                    grant_index += 1;
                }
            } else {
                self.host
                    .validate(self.grants[grant_index], self.capability_kind(*kind)?)
                    .map_err(RuntimeError::Host)?;
                grant_index += 1;
            }
        }
        // The entire ordered vector is owned by this frame until all captures and
        // grant values succeed. No partially constructed entry vector escapes.
        self.enter()?;
        let frame_id = self.frames.last().unwrap().id;
        let mut retained_handles = Vec::new();
        let result = (|| {
            let mut values = Vec::new();
            values.try_reserve_exact(parameters.len()).map_err(|_| {
                RuntimeError::allocation("entry values", Some(parameters.len() as u64))
            })?;
            let mut grant_index = 0usize;
            for (label, kind) in parameters {
                let value = if self.role(*kind) == 37 {
                    self.capture_argument_value(*kind, input)?
                } else if let Some(inner) = self.optional_grant(*kind) {
                    if absent.contains(label) {
                        self.tagged(*kind, 1, 0)?
                    } else {
                        let number = self.grants[grant_index].number();
                        let grant = self.wrapped_int(inner, BigInt::from(number))?;
                        grant_index += 1;
                        self.tagged(*kind, 0, grant)?
                    }
                } else {
                    let number = self.grants[grant_index].number();
                    let value = self.wrapped_int(*kind, BigInt::from(number))?;
                    grant_index += 1;
                    value
                };
                values.push(value);
            }
            self.tail_begin()?;
            for value in &values {
                self.tail_keep(*value)?;
            }
            let owned = &self.frames.last().unwrap().owned;
            self.revised_charge(0, owned.len().saturating_mul(std::mem::size_of::<u64>()))?;
            retained_handles
                .try_reserve_exact(owned.len())
                .map_err(|_| {
                    RuntimeError::allocation("entry retention", Some(owned.len() as u64))
                })?;
            retained_handles.extend_from_slice(owned);
            self.tail_exit()?;
            Ok(values)
        })();
        if result.is_err() {
            self.pending.clear();
            if let Some(frame) = self.frames.pop_if(|frame| frame.id == frame_id) {
                retained_handles = frame.owned;
            }
            for value in retained_handles {
                if self.index(value).is_ok() {
                    self.release(value)?;
                }
            }
        }
        result
    }
    /// The grant kind inside an `Option of` grant entry parameter (language 0.0.3).
    fn optional_grant(&self, kind: u32) -> Option<u32> {
        (self.role(kind) == rava_core::TypeRole::Option as u8)
            .then(|| rava_core::resources::Schema::cases(self, kind))
            .flatten()
            .and_then(|cases| cases.first().and_then(|(_, payload)| *payload))
            .filter(|inner| self.capability_kind(*inner).is_ok())
    }
    fn capability_kind(&self, kind: u32) -> Result<Kind, RuntimeError> {
        // A bundled grant carrier's host kind is registered by its extension.
        if let Some(kind) = rava_core::standard::carrier_role(self.role(kind))
            .and_then(|carrier| rava_source::extensions::grant_kind(carrier.public))
            .and_then(|grant| Kind::registered(grant.host_kind))
        {
            return Ok(kind);
        }
        if self.role(kind) != 33 {
            return Err(RuntimeError::Host(HostError::requirement(
                Reason::GrantRequest,
                "supply entry arguments",
                "An entry parameter is an ordinary value.",
                "Accept a host capability in main, and pass ordinary values to a function called by main.",
            )));
        }
        match self.display_type(kind, "") {
            "TaskAuthority" => Ok(Kind::TaskAuthority),
            "ProviderGrant" => Ok(Kind::ProviderGrant),
            "FileRead" => Ok(Kind::FileRead),
            "FileWrite" => Ok(Kind::FileWrite),
            "State" => Ok(Kind::State),
            "Clock" => Ok(Kind::Clock),
            "Console" => Ok(Kind::Console),
            "ApplicationUrls" => Ok(Kind::ApplicationUrls),
            _ => Err(RuntimeError::Host(HostError::requirement(
                Reason::GrantRequest,
                "supply entry arguments",
                "The launcher cannot supply this capability.",
                "Use TaskAuthority, ProviderGrant, FileRead, FileWrite, State, Clock or ApplicationUrls.",
            ))),
        }
    }
    pub(super) fn grant_value(
        &self,
        v: u64,
        k: u32,
        expected: Kind,
    ) -> Result<Grant, RuntimeError> {
        if self.capability_kind(k)? != expected {
            return Err(RuntimeError::InvalidKind);
        }
        let number = self.ri(v, k)?.to_u128().ok_or(RuntimeError::InvalidKind)?;
        self.grant_number(number, expected)
    }
    /// The live grant a value's number names: its slot and generation.
    pub(super) fn grant_number(&self, number: u128, expected: Kind) -> Result<Grant, RuntimeError> {
        let g = self
            .host
            .grant_of(number)
            .ok_or(RuntimeError::InvalidHandle)?;
        self.host
            .validate(g, expected)
            .map_err(RuntimeError::Host)?;
        Ok(g)
    }
    /// The grant a carrier value names, without checking it; the host checks liveness, kind
    /// and generation when it is used.
    pub(super) fn grant_of_value(&self, value: u64, kind: u32) -> Option<Grant> {
        self.host.grant_of(self.ri(value, kind).ok()?.to_u128()?)
    }
    /// A grant value for a grant this runtime has just narrowed. The grant's host bookkeeping
    /// (`host_bytes`) and this runtime's own are charged to the heap until no value of the
    /// grant remains; then the charge is returned and the host may reclaim the grant.
    pub(super) fn narrowed_value(
        &mut self,
        kind: u32,
        grant: Grant,
        host_bytes: usize,
    ) -> Result<u64, RuntimeError> {
        const RUNTIME_BYTES: usize = 64;
        let number = grant.number();
        let charge = host_bytes.saturating_add(RUNTIME_BYTES);
        let value = match self.revised_charge(0, charge).and_then(|charged| {
            self.charged_bytes = charged;
            self.wrapped_int(kind, BigInt::from(number))
                .inspect_err(|_| self.charged_bytes -= charge)
        }) {
            Ok(value) => value,
            Err(error) => {
                self.host.release(grant);
                return Err(error);
            }
        };
        self.created_grants.insert(number, (1, charge));
        self.grant_records.insert(value, number);
        Ok(value)
    }
    /// The number a grant carrier record holds, or `None` for any other value.
    pub(super) fn grant_number_of(&self, handle: u64) -> Option<u128> {
        let kind = self.actual_kind(handle).ok()?;
        let carrier = rava_core::standard::carrier_role(self.role(kind))
            .is_some_and(|carrier| rava_source::extensions::grant_kind(carrier.public).is_some());
        if !carrier && self.role(kind) != 33 {
            return None;
        }
        self.ri(handle, kind).ok()?.to_u128()
    }
    /// Counts another value of a grant this runtime narrowed, such as one a task returned.
    pub(super) fn count_grant_value(&mut self, value: u64, number: u128) {
        if let Some((count, _)) = self.created_grants.get_mut(&number) {
            *count += 1;
            self.grant_records.insert(value, number);
        }
    }
    pub(super) fn release_grant_value(&mut self, number: u128) {
        let Some((count, charge)) = self.created_grants.get_mut(&number) else {
            return;
        };
        *count -= 1;
        if *count == 0 {
            self.charged_bytes -= *charge;
            self.created_grants.remove(&number);
            if let Some(grant) = self.host.grant_of(number) {
                self.host.release(grant);
            }
        }
    }
    pub fn launch_selected(&mut self, selected: LaunchSelections) -> Result<(), RuntimeError> {
        let mut host = native_host()?;
        let grants = host
            .install_selections(selected)
            .map_err(RuntimeError::Host)?;
        self.install_host(host, grants)
    }
    /// The type a launch manifest selects for an entry parameter: a grant
    /// carrier's public name, as entry descriptors spell it, or the type label;
    /// `Option of` it for an optional parameter.
    fn selected_type(&self, kind: u32) -> String {
        if let Some(inner) = self.optional_grant(kind) {
            return format!("Option of {}", self.selected_type(inner));
        }
        rava_core::standard::carrier_role(self.role(kind))
            .filter(|carrier| rava_source::extensions::grant_kind(carrier.public).is_some())
            .map_or_else(|| self.display_type(kind, ""), |carrier| carrier.public)
            .to_owned()
    }
    pub(super) fn launch_begin_parameter(&mut self, kind: u32) -> Result<(), RuntimeError> {
        if self.role(kind) == 37 {
            rava_core::arguments::validate_shape(self, kind)
                .map_err(|error| RuntimeError::Verification(Box::new(error)))?;
            if self
                .launch_parameters
                .iter()
                .any(|(kind, _)| self.role(*kind) == 37)
            {
                return Err(RuntimeError::InvalidKind);
            }
        } else if self.optional_grant(kind).is_none() {
            self.capability_kind(kind)?;
        }
        if self.launch_parameters.len() >= 256 {
            return Err(RuntimeError::budget(
                "entry parameters",
                256,
                Some(self.launch_parameters.len() as u64 + 1),
            ));
        }
        self.launch_parameters.push((kind, String::new()));
        Ok(())
    }
    pub(super) fn launch_label_scalar(&mut self, scalar: u32) -> Result<(), RuntimeError> {
        let ch = char::from_u32(scalar).ok_or(RuntimeError::InvalidKind)?;
        let (_, label) = self
            .launch_parameters
            .last_mut()
            .ok_or(RuntimeError::InvalidKind)?;
        if label.len() > 1024 {
            return Err(RuntimeError::budget(
                "entry label bytes before append",
                1024,
                Some(label.len() as u64),
            ));
        }
        label.push(ch);
        Ok(())
    }
    pub(super) fn native_launch(&mut self) -> Result<(), RuntimeError> {
        if self.native_launched {
            return Err(RuntimeError::Host(HostError::state(
                "launch native program",
                "this runtime has already launched",
                "Create a fresh runtime for another launch.",
            )));
        }
        self.native_launched = true;
        let parameters = self
            .launch_parameters
            .iter()
            .map(|(kind, label)| (label.clone(), *kind))
            .collect::<Vec<_>>();
        if self.native_host_installed || self.launch_input.is_some() {
            let input = self.launch_input.take().unwrap_or_default();
            self.launch_values = self.entry_arguments(&parameters, &input)?;
            return Ok(());
        }
        let mut manifest = None;
        let mut mappings = vec![];
        let mut policy = None;
        let mut flags = Vec::new();
        let mut args = std::env::args_os().skip(1);
        let mut input = Vec::new();
        while let Some(arg) = args.next() {
            if arg == "--" {
                input = crate::arguments::capture_os_arguments(args)?;
                break;
            }
            if arg == "--manifest" && manifest.is_none() {
                manifest =
                    Some(std::path::PathBuf::from(args.next().ok_or_else(|| {
                        native_option("`--manifest` needs a path.")
                    })?));
            } else if arg == "--grant" {
                let mapping = args
                    .next()
                    .ok_or_else(|| native_option("`--grant` needs a mapping."))?;
                mappings.push(
                    mapping
                        .into_string()
                        .map_err(|_| native_option("A grant mapping is not UTF-8."))?,
                );
            } else if (arg == "--grants" || arg == "--grants-fd") && policy.is_none() {
                let value = args
                    .next()
                    .ok_or_else(|| native_option("`--grants` needs a launch policy file."))?;
                policy = Some(if arg == "--grants" {
                    PolicySource::File(std::path::PathBuf::from(value))
                } else {
                    PolicySource::Descriptor(
                        value
                            .to_str()
                            .and_then(|n| n.parse::<u32>().ok())
                            .ok_or_else(|| {
                                native_option("`--grants-fd` needs a descriptor number.")
                            })?,
                    )
                });
            } else if arg == "--read" || arg == "--write" || arg == "--site" {
                let kind = if arg == "--read" {
                    rava_host::policy::FlagKind::Read
                } else if arg == "--write" {
                    rava_host::policy::FlagKind::Write
                } else {
                    rava_host::policy::FlagKind::Site
                };
                let value = args
                    .next()
                    .and_then(|value| value.into_string().ok())
                    .ok_or_else(|| {
                        native_option("A launch flag needs a UTF-8 LABEL=PATH value.")
                    })?;
                flags.push(
                    rava_host::policy::Flag::parse(kind, &value).map_err(RuntimeError::Host)?,
                );
            } else {
                return Err(native_option(
                    "This native launch option is not accepted here.",
                ));
            }
        }
        crate::arguments::validate_launch_input(&input)
            .map_err(|error| RuntimeError::Launch(Box::new(error)))?;
        if !input.is_empty() && !parameters.iter().any(|(_, kind)| self.role(*kind) == 37) {
            return Err(RuntimeError::Launch(Box::new(
                crate::arguments::ArgumentLaunchError::UnexpectedInput { count: input.len() },
            )));
        }
        let params = self
            .launch_parameters
            .iter()
            .filter(|(kind, _)| self.role(*kind) != 37)
            .map(|(k, l)| (l.clone(), self.selected_type(*k)))
            .collect::<Vec<_>>();
        let legacy = manifest.is_some() || !mappings.is_empty();
        if legacy && (policy.is_some() || !flags.is_empty()) {
            return Err(native_option(
                "Choose one source of grants: `--manifest` with `--grant`, or `--grants` and launch flags.",
            ));
        }
        // Optional parameters alone need no grant source: each unbound label receives `absent`.
        let all_optional =
            !params.is_empty() && params.iter().all(|(_, ty)| ty.starts_with("Option of "));
        if policy.is_some() || !flags.is_empty() || (all_optional && !legacy) {
            let inputs = rava_host::policy::Inputs {
                document: policy.map(PolicySource::read).transpose()?,
                flags,
                working_directory: std::env::current_dir().map_err(|error| {
                    RuntimeError::Host(HostError::io("read the working directory", None, &error))
                })?,
            };
            let evaluated =
                rava_host::policy::evaluate(&inputs, &params).map_err(RuntimeError::Host)?;
            self.launch_selected(evaluated.selections)?;
        } else if !params.is_empty() || legacy {
            let path = manifest.ok_or_else(|| {
                RuntimeError::Host(HostError::requirement(
                    Reason::LaunchArguments,
                    "select launch manifest",
                    "This entry needs grants for its capabilities.",
                    "Pass `--grants POLICY` or launch flags such as `--read LABEL=PATH`, or the legacy `--manifest PATH` with `--grant LABEL=NAME`.",
                ))
            })?;
            let text = read_manifest(&path)?;
            let selected = rava_host::launch_selections(
                &text,
                path.parent().unwrap_or(std::path::Path::new(".")),
                &mappings,
                &params,
            )
            .map_err(RuntimeError::Host)?;
            self.launch_selected(selected)?;
        } else if native_profile() >= rava_core::LanguageProfile::V0_2 {
            self.install_host(native_host()?, Vec::new())?;
        }
        let parameters = self
            .launch_parameters
            .iter()
            .map(|(k, l)| (l.clone(), *k))
            .collect::<Vec<_>>();
        self.launch_values = self.entry_arguments(&parameters, &input)?;
        Ok(())
    }
}
pub fn read_manifest(path: &std::path::Path) -> Result<String, RuntimeError> {
    rava_host::read_manifest(path).map_err(RuntimeError::Host)
}

/// Where a built program's launch policy comes from.
enum PolicySource {
    File(std::path::PathBuf),
    /// A descriptor `rava launch` passes, holding the policy it validated.
    Descriptor(u32),
}
impl PolicySource {
    fn read(self) -> Result<rava_host::policy::DocumentInput, RuntimeError> {
        match self {
            Self::File(path) => Ok(rava_host::policy::DocumentInput {
                name: path.display().to_string(),
                text: read_manifest(&path)?,
                base: Some(
                    path.parent()
                        .filter(|parent| !parent.as_os_str().is_empty())
                        .map_or_else(
                            || std::path::PathBuf::from("."),
                            std::path::Path::to_path_buf,
                        ),
                ),
            }),
            Self::Descriptor(number) => {
                // The descriptor is read through its path, so no raw descriptor is adopted.
                let path = std::path::PathBuf::from(format!("/dev/fd/{number}"));
                let limit = rava_host::policy::LOCAL_V1.maximum_policy_bytes;
                let mut text = String::new();
                std::io::Read::read_to_string(
                    &mut std::io::Read::take(
                        std::fs::File::open(&path).map_err(|error| {
                            RuntimeError::Host(HostError::io(
                                "read the launch policy descriptor",
                                Some(&path),
                                &error,
                            ))
                        })?,
                        limit as u64 + 1,
                    ),
                    &mut text,
                )
                .map_err(|error| {
                    RuntimeError::Host(HostError::io(
                        "read the launch policy descriptor",
                        Some(&path),
                        &error,
                    ))
                })?;
                Ok(rava_host::policy::DocumentInput {
                    name: format!("launch policy on descriptor {number}"),
                    text,
                    base: None,
                })
            }
        }
    }
}

fn native_option(detail: &str) -> RuntimeError {
    RuntimeError::Host(HostError::requirement(
        Reason::LaunchArguments,
        "read launch options",
        detail,
        "Use `PROGRAM [--grants POLICY] [--read LABEL=PATH] [--write LABEL=PATH] [-- ARGUMENTS...]`, or the legacy `PROGRAM [--manifest PATH --grant LABEL=NAME] [-- ARGUMENTS...]`.",
    ))
}
