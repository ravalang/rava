//! Selected environment snapshots behind `Rava.Environment` grants (Design 54,
//! section 3 and its CONTRACTS "Selected environment"; Design 112, WP06).
//!
//! A grant names 1–256 variables and a byte allowance. The host captures only
//! those names, once, when it installs the grant; later changes to the process
//! environment never reach running work. Invalid UTF-8 is kept as a per-name
//! state rather than a lossy String.
use super::*;
use rava_source::environment::{MAX_GRANT_BYTES, MAX_NAMES, valid_name};

/// A launch request for one Environment grant.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EnvironmentRequest {
    pub name: String,
    /// The selected variable names, unique and in request order.
    pub names: Vec<String>,
    /// The allowance for the sum of present values' bytes, excluding names.
    pub maximum_bytes: usize,
}

/// One selected name's captured state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvironmentValue {
    Absent,
    Present(String),
    InvalidEncoding,
}

/// What `environment value` observes, in the contract's order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EnvironmentLookup {
    /// A revoked, foreign or wrong-kind grant, or a name it did not select.
    Denied,
    /// A name that is not `[A-Za-z_][A-Za-z0-9_]*` of at most 128 bytes.
    InvalidName,
    Found(EnvironmentValue),
}

/// The captured values of one installed grant.
#[derive(Debug)]
pub(crate) struct Snapshot {
    pub(crate) request: EnvironmentRequest,
    pub(crate) values: BTreeMap<String, EnvironmentValue>,
}

impl EnvironmentRequest {
    /// Schema validation before any value is read.
    fn validate(&self) -> Result<(), HostError> {
        if self.names.is_empty() || self.names.len() > MAX_NAMES {
            return Err(HostError::request(
                &self.name,
                "names",
                "Select 1 to 256 environment variable names.",
            ));
        }
        let mut seen = std::collections::BTreeSet::new();
        for name in &self.names {
            if !valid_name(name.as_bytes()) {
                return Err(HostError::request(
                    &self.name,
                    "names",
                    "Use names of the form [A-Za-z_][A-Za-z0-9_]*, at most 128 bytes each.",
                ));
            }
            if !seen.insert(name.as_str()) {
                return Err(HostError::request(
                    &self.name,
                    "names",
                    "List each environment variable name once.",
                ));
            }
        }
        if self.maximum_bytes == 0 || self.maximum_bytes > MAX_GRANT_BYTES {
            return Err(allowance_error(&self.name, self.maximum_bytes.to_string()));
        }
        Ok(())
    }
}

fn allowance_error(name: &str, observed: String) -> HostError {
    let mut error = HostError::request(
        name,
        "maximum_bytes",
        "Choose a positive byte allowance of at most 1048576.",
    );
    error.fact(FactValue::Bounds {
        domain: "maximum_bytes".into(),
        minimum: Some("1".into()),
        maximum: Some(MAX_GRANT_BYTES.to_string()),
        observed,
    });
    error
}

impl Host {
    /// Install an Environment grant from the process environment.
    pub fn environment_grant(&mut self, request: EnvironmentRequest) -> Result<Grant, HostError> {
        self.install_environment(request, |name| std::env::var_os(name).map(os_bytes))
    }

    /// Install an Environment grant from explicit values; test hosts only.
    pub fn environment_grant_with(
        &mut self,
        request: EnvironmentRequest,
        values: &[(String, Option<Vec<u8>>)],
    ) -> Result<Grant, HostError> {
        if !self.test {
            return Err(HostError::state(
                "install a fixed environment",
                "the host reads the process environment",
                "Create an explicit test host before supplying environment values.",
            ));
        }
        self.install_environment(request, |name| {
            values
                .iter()
                .find(|(candidate, _)| candidate == name)
                .and_then(|(_, value)| value.clone())
        })
    }

    /// Validate, share an active snapshot of the same request, or capture the
    /// selected names once through `read`.
    fn install_environment(
        &mut self,
        request: EnvironmentRequest,
        mut read: impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Result<Grant, HostError> {
        self.require_io_work("install environment grant")?;
        request.validate()?;
        // A provider's or an HTTP client's credential name never leaves through an
        // Environment grant.
        for entry in &self.entries {
            if let Some(provider) = &entry.request.provider
                && request.names.contains(&provider.credential_env)
            {
                return Err(HostError::request(
                    &request.name,
                    "names",
                    "An environment grant cannot select a provider credential name.",
                ));
            }
        }
        if self
            .http_credential_names()
            .any(|name| request.names.contains(name))
        {
            return Err(HostError::request(
                &request.name,
                "names",
                "An environment grant cannot select an HTTP client credential name.",
            ));
        }
        if self
            .secret_slot_variables()
            .iter()
            .any(|name| request.names.contains(name))
        {
            return Err(HostError::request(
                &request.name,
                "names",
                "An environment grant cannot select a secret slot's variable.",
            ));
        }
        if let Some((index, entry)) = self.entries.iter().enumerate().find(|(index, entry)| {
            entry.request.name == request.name
                && entry.active.load(Ordering::Acquire)
                && self.environments.contains_key(index)
        }) {
            // Multiple mappings of one request share its snapshot.
            if self.environments[&index].request != request {
                return Err(HostError::request(
                    &request.name,
                    "request",
                    "An active grant name must retain the same names and allowance.",
                ));
            }
            return Ok(Grant {
                host: self.id,
                index,
                generation: entry.generation,
            });
        }
        let mut total = 0usize;
        let mut captured = BTreeMap::new();
        for name in &request.names {
            let value = match read(name) {
                None => EnvironmentValue::Absent,
                Some(bytes) => {
                    // Inspect each value against the remaining allowance first.
                    total = total.saturating_add(bytes.len());
                    if total > request.maximum_bytes {
                        return Err(HostError::limit(
                            "install environment grant",
                            "environment value bytes",
                            request.maximum_bytes,
                            total,
                        ));
                    }
                    match String::from_utf8(bytes) {
                        Ok(text) => EnvironmentValue::Present(text),
                        Err(_) => EnvironmentValue::InvalidEncoding,
                    }
                }
            };
            captured.insert(name.clone(), value);
        }
        let grant = self.grant_entry(Request {
            file_policy: None,
            provider: None,
            name: request.name.clone(),
            kind: Kind::Environment,
            root: None,
            maximum: request.maximum_bytes,
            persistence: Persistence::Accepted,
        })?;
        self.environments.insert(
            grant.index,
            Arc::new(Snapshot {
                request,
                values: captured,
            }),
        );
        Ok(grant)
    }

    /// `environment value(named:using:)`: the grant first, then the name's
    /// syntax, then its selection (Design 54's CONTRACTS order).
    pub fn environment_value(&self, g: Grant, name: &str) -> EnvironmentLookup {
        let Some(snapshot) = self
            .entry(g, Kind::Environment)
            .ok()
            .and_then(|_| self.environments.get(&g.index))
        else {
            return EnvironmentLookup::Denied;
        };
        if !valid_name(name.as_bytes()) {
            return EnvironmentLookup::InvalidName;
        }
        match snapshot.values.get(name) {
            Some(value) => EnvironmentLookup::Found(value.clone()),
            None => EnvironmentLookup::Denied,
        }
    }
}

/// One `[grants.<name>] kind = "environment"` table, checked against the
/// entry's parameter type and every provider credential name in the manifest.
pub(crate) fn manifest_request(
    name: &str,
    ty: &str,
    table: &toml::map::Map<String, toml::Value>,
    grants: &toml::map::Map<String, toml::Value>,
) -> Result<EnvironmentRequest, HostError> {
    if ty != Kind::Environment.source() {
        return Err(HostError::grant(
            Some(name),
            ty,
            Some(Kind::Environment.source()),
            GrantState::WrongKind,
        ));
    }
    let allowed = ["kind", "names", "maximum_bytes"];
    if let Some(key) = table.keys().find(|key| !allowed.contains(&key.as_str())) {
        let mut error =
            HostError::request(name, key, "Use only fields belonging to this grant kind.");
        error.fact(FactValue::Alternatives {
            namespace: "grant field".into(),
            owner: Some(Kind::Environment.source().into()),
            names: allowed.iter().map(|field| (*field).into()).collect(),
        });
        return Err(error);
    }
    let names = table
        .get("names")
        .and_then(|value| value.as_array())
        .and_then(|values| {
            values
                .iter()
                .map(|value| value.as_str().map(String::from))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| HostError::request(name, "names", "List the selected names as Strings."))?;
    let allowance = table
        .get("maximum_bytes")
        .and_then(|value| value.as_integer());
    let maximum_bytes = allowance
        .filter(|value| *value > 0)
        .and_then(|value| usize::try_from(value).ok())
        .ok_or_else(|| {
            allowance_error(
                name,
                allowance.map_or_else(|| "not an integer".into(), |value| value.to_string()),
            )
        })?;
    let request = EnvironmentRequest {
        name: name.to_owned(),
        names,
        maximum_bytes,
    };
    request.validate()?;
    // Design 54: overlap with any credential_env in this manifest fails,
    // including a secret slot's (Design 64 section 3) and an HTTP client credential's.
    for table in grants.values().filter_map(|value| value.as_table()) {
        let credentials: Vec<&str> = match table.get("kind").and_then(|value| value.as_str()) {
            Some("http-client") => table
                .get("credential_envs")
                .and_then(|names| names.as_array())
                .into_iter()
                .flatten()
                .filter_map(|name| name.as_str())
                .collect(),
            Some("provider") => table
                .get("credential_env")
                .and_then(|value| value.as_str())
                .into_iter()
                .collect(),
            Some("secret") => table
                .get("slots")
                .and_then(|slots| slots.as_array())
                .into_iter()
                .flatten()
                .filter_map(|slot| slot.get("credential_env")?.as_str())
                .collect(),
            _ => Vec::new(),
        };
        if request
            .names
            .iter()
            .any(|selected| credentials.contains(&selected.as_str()))
        {
            return Err(HostError::request(
                name,
                "names",
                "An environment grant cannot select a provider credential, secret slot or HTTP client credential name.",
            ));
        }
    }
    Ok(request)
}

fn os_bytes(value: std::ffi::OsString) -> Vec<u8> {
    use std::os::unix::ffi::OsStringExt;
    value.into_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A memory test host with the release I/O and work policy installed.
    fn io_host() -> Host {
        let mut host = Host::memory();
        host.install_io_work(IOWorkPolicy::release(RELEASE_CLEANUP_GRACE).unwrap())
            .unwrap();
        host
    }

    #[test]
    fn an_environment_grant_needs_the_io_work_policy() {
        let mut host = Host::memory();
        let error = host
            .environment_grant_with(request(&["A"], 8), &[])
            .unwrap_err();
        assert!(
            format!("{error:?}").contains("I/O and work policy"),
            "{error:?}"
        );
    }

    fn request(names: &[&str], maximum_bytes: usize) -> EnvironmentRequest {
        EnvironmentRequest {
            name: "settings".into(),
            names: names.iter().map(|name| (*name).into()).collect(),
            maximum_bytes,
        }
    }

    #[test]
    fn lookups_distinguish_absent_empty_present_invalid_and_denied() {
        let mut host = io_host();
        let grant = host
            .environment_grant_with(
                request(&["APP_MODE", "EMPTY", "MISSING", "BROKEN"], 64),
                &[
                    ("APP_MODE".into(), Some(b"live".to_vec())),
                    ("EMPTY".into(), Some(Vec::new())),
                    ("BROKEN".into(), Some(vec![0xff, 0xfe])),
                    ("UNSELECTED".into(), Some(b"hidden".to_vec())),
                ],
            )
            .unwrap();
        let found = |value| EnvironmentLookup::Found(value);
        assert_eq!(
            host.environment_value(grant, "APP_MODE"),
            found(EnvironmentValue::Present("live".into()))
        );
        assert_eq!(
            host.environment_value(grant, "EMPTY"),
            found(EnvironmentValue::Present(String::new()))
        );
        assert_eq!(
            host.environment_value(grant, "MISSING"),
            found(EnvironmentValue::Absent)
        );
        assert_eq!(
            host.environment_value(grant, "BROKEN"),
            found(EnvironmentValue::InvalidEncoding)
        );
        assert_eq!(
            host.environment_value(grant, "UNSELECTED"),
            EnvironmentLookup::Denied
        );
        assert_eq!(
            host.environment_value(grant, "NOT-A-NAME"),
            EnvironmentLookup::InvalidName
        );
        // A foreign grant is denied before its name is examined.
        let other = Host::memory();
        assert_eq!(
            other.environment_value(grant, "NOT-A-NAME"),
            EnvironmentLookup::Denied
        );
    }

    #[test]
    fn requests_are_validated_before_any_value_is_read() {
        let mut host = io_host();
        for bad in [
            request(&[], 8),
            request(&["A", "A"], 8),
            request(&["1A"], 8),
            request(&["A"], 0),
            request(&["A"], MAX_GRANT_BYTES + 1),
        ] {
            assert!(host.environment_grant_with(bad, &[]).is_err());
        }
        let names: Vec<String> = (0..=MAX_NAMES).map(|index| format!("N{index}")).collect();
        let too_many = EnvironmentRequest {
            name: "settings".into(),
            names,
            maximum_bytes: 8,
        };
        assert!(host.environment_grant_with(too_many, &[]).is_err());
    }

    #[test]
    fn the_allowance_counts_present_bytes_and_overflow_fails_installation() {
        let mut host = io_host();
        let values = [
            ("A".to_string(), Some(vec![b'x'; 4])),
            ("B".to_string(), Some(vec![b'y'; 4])),
        ];
        assert!(
            host.environment_grant_with(request(&["A", "B", "C"], 8), &values)
                .is_ok()
        );
        let mut host = io_host();
        assert!(
            host.environment_grant_with(request(&["A", "B"], 7), &values)
                .is_err()
        );
    }

    #[test]
    fn the_snapshot_is_taken_once_and_shared_by_repeated_mappings() {
        let mut host = io_host();
        let first = host
            .environment_grant_with(request(&["A"], 8), &[("A".into(), Some(b"one".to_vec()))])
            .unwrap();
        // The same request again maps to the same grant and snapshot.
        let again = host
            .environment_grant_with(request(&["A"], 8), &[("A".into(), Some(b"two".to_vec()))])
            .unwrap();
        assert_eq!(first, again);
        assert_eq!(
            host.environment_value(again, "A"),
            EnvironmentLookup::Found(EnvironmentValue::Present("one".into()))
        );
        // A same-named request with other names is refused.
        assert!(
            host.environment_grant_with(request(&["A", "B"], 8), &[])
                .is_err()
        );
    }

    const GRANT: &str = "Rava.Environment.EnvironmentGrant";

    fn select(manifest: &str, ty: &str) -> Result<crate::LaunchSelections, HostError> {
        crate::launch_selections(
            manifest,
            Path::new("."),
            &["settings=settings".into()],
            &[("settings".into(), ty.into())],
        )
    }

    #[test]
    fn a_manifest_selects_names_and_an_allowance() {
        let selected = select(
            "[grants.settings]\nkind = \"environment\"\nnames = [\"APP_MODE\", \"APP_ENDPOINT\"]\nmaximum_bytes = 65536\n",
            GRANT,
        )
        .unwrap();
        assert_eq!(selected.requests.len(), 1);
        let entry = &selected.requests[0];
        assert_eq!(
            (entry.kind, entry.maximum, entry.root.is_none()),
            (Kind::Environment, 65536, true)
        );
        assert_eq!(
            selected.environments["settings"],
            request(&["APP_MODE", "APP_ENDPOINT"], 65536)
        );
        // An environment request without its names is refused; the
        // selections install it with them.
        let mut host = io_host();
        assert!(host.grant(entry.clone()).is_err());
        assert_eq!(host.install_selections(selected).unwrap().len(), 1);
    }

    #[test]
    fn two_parameters_mapped_to_one_request_share_its_snapshot() {
        let selected = crate::launch_selections(
            "[grants.settings]\nkind = \"environment\"\nnames = [\"APP_MODE\"]\nmaximum_bytes = 8\n",
            Path::new("."),
            &["first=settings".into(), "second=settings".into()],
            &[("first".into(), GRANT.into()), ("second".into(), GRANT.into())],
        )
        .unwrap();
        let mut host = io_host();
        let grants = host.install_selections(selected).unwrap();
        assert_eq!(grants.len(), 2);
        assert_eq!(grants[0], grants[1]);
    }

    #[test]
    fn schema_errors_fail_selection_before_anything_is_captured() {
        let table = |body: &str| format!("[grants.settings]\nkind = \"environment\"\n{body}");
        for body in [
            "names = [\"A\"]\nmaximum_bytes = 8\nextra = 1\n",
            "names = []\nmaximum_bytes = 8\n",
            "names = [\"A\", \"A\"]\nmaximum_bytes = 8\n",
            "names = [\"1A\"]\nmaximum_bytes = 8\n",
            "names = [\"A-B\"]\nmaximum_bytes = 8\n",
            "names = [\"A\"]\n",
            "names = [\"A\"]\nmaximum_bytes = 0\n",
            "names = [\"A\"]\nmaximum_bytes = -1\n",
            "names = [\"A\"]\nmaximum_bytes = 1048577\n",
            "names = [\"A\"]\nmaximum_bytes = \"8\"\n",
            "names = \"A\"\nmaximum_bytes = 8\n",
            "names = [1]\nmaximum_bytes = 8\n",
            "maximum_bytes = 8\n",
        ] {
            assert!(select(&table(body), GRANT).is_err(), "{body}");
        }
        let names = (0..=MAX_NAMES)
            .map(|index| format!("\"N{index}\""))
            .collect::<Vec<_>>()
            .join(", ");
        assert!(
            select(
                &table(&format!("names = [{names}]\nmaximum_bytes = 8\n")),
                GRANT
            )
            .is_err()
        );
        assert!(select(&table("names = [\"A\"]\nmaximum_bytes = 1048576\n"), GRANT).is_ok());
        // The table and the parameter must both be environment.
        assert!(select(&table("names = [\"A\"]\nmaximum_bytes = 8\n"), "FileRead").is_err());
        assert!(select("[grants.settings]\nkind = \"clock\"\n", GRANT).is_err());
    }

    #[test]
    fn a_provider_credential_name_cannot_be_selected() {
        // Any provider table in the manifest counts, mapped or not.
        let manifest = "[grants.settings]\nkind = \"environment\"\nnames = [\"APP_MODE\", \"SERVICE_KEY\"]\nmaximum_bytes = 8\n[grants.service]\nkind = \"provider\"\ncredential_env = \"SERVICE_KEY\"\n";
        let error = select(manifest, GRANT).unwrap_err();
        assert!(
            format!("{error:?}")
                .contains("provider credential, secret slot or HTTP client credential name"),
            "{error:?}"
        );
        let other = manifest.replace(
            "credential_env = \"SERVICE_KEY\"",
            "credential_env = \"OTHER_KEY\"",
        );
        assert!(select(&other, GRANT).is_ok());
        // A secret slot's variable is a credential too (Design 64 section 3).
        let slot = manifest.replace(
            "kind = \"provider\"\ncredential_env = \"SERVICE_KEY\"",
            "kind = \"secret\"\nslots = [{ name = \"key\", purpose = \"secret\", credential_env = \"SERVICE_KEY\", encoding = \"utf8\", uses = [] }]",
        );
        assert!(select(&slot, GRANT).is_err());
        // So is an HTTP client credential's.
        let http = manifest.replace(
            "kind = \"provider\"\ncredential_env = \"SERVICE_KEY\"",
            "kind = \"http-client\"\ncredential_envs = [\"SERVICE_KEY\"]",
        );
        assert!(select(&http, GRANT).is_err());
    }

    #[test]
    fn every_registered_grant_kind_is_a_host_kind_of_the_same_type() {
        for extension in rava_source::extensions::registered() {
            for grant in extension.grant_kinds {
                let kind = Kind::registered(grant.host_kind).unwrap();
                assert_eq!(kind.source(), grant.nominal_type);
            }
        }
        assert_eq!(Kind::registered("file-read"), Some(Kind::FileRead));
        assert_eq!(Kind::registered("file-write"), Some(Kind::FileWrite));
        assert_eq!(Kind::registered("console"), Some(Kind::Console));
        assert_eq!(Kind::registered("unregistered"), None);
    }

    #[test]
    fn only_a_test_host_accepts_fixed_values() {
        let mut host = Host::real();
        assert!(
            host.environment_grant_with(request(&["A"], 8), &[])
                .is_err()
        );
    }
}
