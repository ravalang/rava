use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT: AtomicU64 = AtomicU64::new(0);
struct Folder(PathBuf);
impl Folder {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "rava-policy-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(path.join("data/inner")).unwrap();
        std::fs::write(path.join("data/report.csv"), b"a,b\n").unwrap();
        Self(std::fs::canonicalize(path).unwrap())
    }
    fn document(&self, text: &str) -> DocumentInput {
        DocumentInput {
            name: "policy.toml".into(),
            text: text.into(),
            base: Some(self.0.clone()),
        }
    }
}
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
fn params(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter()
        .map(|(l, t)| ((*l).to_owned(), (*t).to_owned()))
        .collect()
}
fn with_document(folder: &Folder, text: &str) -> Inputs {
    Inputs {
        document: Some(folder.document(text)),
        flags: Vec::new(),
        working_directory: folder.0.clone(),
    }
}
/// The headline and source fact of a refusal.
fn refusal(error: HostError) -> (String, Option<(usize, usize)>) {
    let diagnostic = error.diagnostic("E_GRANT");
    let source = diagnostic.explanation.as_ref().and_then(|e| {
        e.facts.iter().find_map(|f| match &f.value {
            FactValue::Source {
                byte_offset: Some(o),
                byte_length: Some(l),
                ..
            } => Some((*o, *l)),
            _ => None,
        })
    });
    (diagnostic.message.to_string(), source)
}
fn at(text: &str, error: HostError) -> String {
    let (message, source) = refusal(error);
    let (offset, length) = source.unwrap_or_else(|| panic!("no source span: {message}"));
    text[offset..offset + length].to_owned()
}

const READER: &str = "schema = 2\nprofile = \"local-v1\"\n\n[bindings]\ninput = \"documents\"\n\n[grants.documents]\nkind = \"file-read\"\nroot = \"data\"\nactions = [\"read\", \"list\"]\nrecursive = true\n";

#[test]
fn a_document_grant_resolves_against_its_folder_with_profile_defaults() {
    let folder = Folder::new();
    let evaluated = evaluate(
        &with_document(&folder, READER),
        &params(&[("input", "FileRead")]),
    )
    .unwrap();
    let request = &evaluated.selections.requests[0];
    assert_eq!(request.kind, Kind::FileRead);
    assert_eq!(
        request.root.as_deref(),
        Some(folder.0.join("data").as_path())
    );
    assert_eq!(request.maximum, 8 << 20);
    let policy = request.file_policy.unwrap();
    assert_eq!(policy.actions, Actions::READ.union(Actions::LIST));
    assert_eq!(policy.scope, Scope::Tree);
    assert!(!policy.bounded_streams);
    assert_eq!(policy.read_total, None);
    let entry = &evaluated.plan.entries[0];
    assert_eq!(entry.scope, Some("folder tree"));
    assert_eq!(entry.broad, vec!["the whole folder tree"]);
    assert_eq!(
        entry.origin,
        Origin::Policy {
            document: "policy.toml".into(),
            line: 7
        }
    );
    assert_eq!(entry.limits[0].value, LimitValue::NoTotal);
    assert_eq!(entry.limits[0].origin, LimitOrigin::Profile);
    assert_eq!(entry.limits[1].origin, LimitOrigin::Profile);
    assert!(
        evaluated
            .plan
            .render()
            .contains("input: file-read grant `documents`")
    );
    assert_eq!(evaluated.plan.profile_identity, LOCAL_V1.identity());
}

#[test]
fn the_envelope_is_required_and_exact() {
    let folder = Folder::new();
    let p = params(&[("input", "FileRead")]);
    for (text, located) in [
        ("profile = \"local-v1\"\n", None),
        ("schema = 1\nprofile = \"local-v1\"\n", Some("1")),
        ("schema = 2\n", None),
        (
            "schema = 2\nprofile = \"confined-v1\"\n",
            Some("\"confined-v1\""),
        ),
        (
            "schema = 2\nprofile = \"local-v1\"\nextra = 1\n",
            Some("extra"),
        ),
        ("schema = 2\nprofile = \"local-v1\"\nschema = 2\n", None),
    ] {
        let error = evaluate(&with_document(&folder, text), &p).unwrap_err();
        if let Some(expected) = located {
            assert_eq!(at(text, error), expected, "{text}");
        }
    }
}

#[test]
fn bindings_must_name_defined_grants_and_cover_every_label() {
    let folder = Folder::new();
    let p = params(&[("input", "FileRead")]);
    let missing = READER.replace("input = \"documents\"", "input = \"other\"");
    assert_eq!(
        at(
            &missing,
            evaluate(&with_document(&folder, &missing), &p).unwrap_err()
        ),
        "\"other\""
    );
    let absent = READER.replace("input = \"documents\"", "input = false");
    assert!(
        refusal(evaluate(&with_document(&folder, &absent), &p).unwrap_err())
            .0
            .contains("`input:`")
    );
    let unbound = READER.replace("input = \"documents\"\n", "");
    assert!(evaluate(&with_document(&folder, &unbound), &p).is_err());
    let unknown = READER.replace(
        "input = \"documents\"",
        "input = \"documents\"\nextra = \"documents\"",
    );
    assert!(
        refusal(evaluate(&with_document(&folder, &unknown), &p).unwrap_err())
            .0
            .contains("`extra:`")
    );
    let truth = READER.replace("input = \"documents\"", "input = true");
    assert_eq!(
        at(
            &truth,
            evaluate(&with_document(&folder, &truth), &p).unwrap_err()
        ),
        "true"
    );
    let wrong = evaluate(
        &with_document(&folder, READER),
        &params(&[("input", "FileWrite")]),
    );
    assert!(refusal(wrong.unwrap_err()).0.contains("requires FileWrite"));
}

#[test]
fn file_grants_check_their_fields() {
    let folder = Folder::new();
    let p = params(&[("input", "FileRead")]);
    for (change, from, to) in [
        (
            "an unknown field",
            "recursive = true",
            "recursive = true\ncolour = 1",
        ),
        (
            "a write action",
            "[\"read\", \"list\"]",
            "[\"read\", \"remove\"]",
        ),
        ("append", "[\"read\", \"list\"]", "[\"read\", \"append\"]"),
        (
            "a repeated action",
            "[\"read\", \"list\"]",
            "[\"read\", \"read\"]",
        ),
        ("no actions", "actions = [\"read\", \"list\"]\n", ""),
        ("no recursion on a folder", "recursive = true\n", ""),
        ("a missing root", "root = \"data\"", "root = \"absent\""),
        (
            "a lifetime",
            "recursive = true",
            "recursive = true\nlifetime = \"session\"",
        ),
        (
            "an unlimited total",
            "recursive = true",
            "recursive = true\nlimits = { maximum_read_bytes = \"unlimited\" }",
        ),
        (
            "a negative total",
            "recursive = true",
            "recursive = true\nlimits = { maximum_read_bytes = -1 }",
        ),
        (
            "a zero live bound",
            "recursive = true",
            "recursive = true\nlimits = { maximum_entries = 0 }",
        ),
    ] {
        let text = READER.replace(from, to);
        assert!(
            evaluate(&with_document(&folder, &text), &p).is_err(),
            "{change}"
        );
    }
    let file = READER
        .replace("root = \"data\"", "root = \"data/report.csv\"")
        .replace("recursive = true\n", "");
    let evaluated = evaluate(&with_document(&folder, &file), &p).unwrap();
    assert_eq!(
        evaluated.selections.requests[0].file_policy.unwrap().scope,
        Scope::Exact
    );
    let entries = READER.replace("recursive = true", "recursive = false");
    let evaluated = evaluate(&with_document(&folder, &entries), &p).unwrap();
    assert_eq!(
        evaluated.selections.requests[0].file_policy.unwrap().scope,
        Scope::Direct
    );
    let zero = READER.replace(
        "recursive = true",
        "recursive = true\nlimits = { maximum_read_bytes = 0 }",
    );
    let evaluated = evaluate(&with_document(&folder, &zero), &p).unwrap();
    assert_eq!(
        evaluated.selections.requests[0]
            .file_policy
            .unwrap()
            .read_total,
        Some(0)
    );
}

#[test]
fn flags_grant_one_resource_each() {
    let folder = Folder::new();
    let inputs = |flags: Vec<Flag>| Inputs {
        document: None,
        flags,
        working_directory: folder.0.clone(),
    };
    let read = Flag::parse(FlagKind::Read, "input=data/report.csv").unwrap();
    let write = Flag::parse(FlagKind::Write, "output=data/out.json").unwrap();
    let evaluated = evaluate(
        &inputs(vec![read.clone(), write]),
        &params(&[("input", "FileRead"), ("output", "FileWrite")]),
    )
    .unwrap();
    let [reader, writer] = &evaluated.selections.requests[..] else {
        panic!("two requests");
    };
    assert_eq!(reader.file_policy.unwrap().scope, Scope::Exact);
    assert_eq!(
        reader.file_policy.unwrap().actions,
        Actions::READ.union(Actions::INSPECT)
    );
    assert_eq!(
        writer.root.as_deref(),
        Some(folder.0.join("data/out.json").as_path())
    );
    assert_eq!(
        writer.file_policy.unwrap().actions,
        Actions::CREATE.union(Actions::REPLACE)
    );
    assert_eq!(writer.maximum, usize::MAX);
    assert_eq!(
        evaluated.plan.entries[0].origin,
        Origin::Flag { option: "--read" }
    );
    assert_eq!(
        evaluated.plan.entries[1].limits[0].origin,
        LimitOrigin::Profile
    );
    let tree = Flag::parse(FlagKind::Read, "input=data").unwrap();
    let evaluated = evaluate(&inputs(vec![tree]), &params(&[("input", "FileRead")])).unwrap();
    assert_eq!(
        evaluated.selections.requests[0]
            .file_policy
            .unwrap()
            .actions,
        Actions::ALL_READ
    );
    assert!(Flag::parse(FlagKind::Read, "input").is_err());
    assert!(Flag::parse(FlagKind::Read, "=x").is_err());
    let twice = evaluate(
        &inputs(vec![read.clone(), read.clone()]),
        &params(&[("input", "FileRead")]),
    );
    assert!(twice.is_err());
    let missing = Flag::parse(FlagKind::Read, "input=data/none.csv").unwrap();
    assert!(evaluate(&inputs(vec![missing]), &params(&[("input", "FileRead")])).is_err());
    let mut both = with_document(&folder, READER);
    both.flags.push(read);
    assert!(evaluate(&both, &params(&[("input", "FileRead")])).is_err());
}

#[test]
fn two_labels_bound_to_one_grant_share_it() {
    let folder = Folder::new();
    let text = READER.replace(
        "input = \"documents\"",
        "input = \"documents\"\npreview = \"documents\"",
    );
    let evaluated = evaluate(
        &with_document(&folder, &text),
        &params(&[("input", "FileRead"), ("preview", "FileRead")]),
    )
    .unwrap();
    assert_eq!(
        evaluated.selections.requests[0],
        evaluated.selections.requests[1]
    );
    assert_eq!(evaluated.plan.entries[1].label, "preview");
}

#[test]
fn other_kinds_map_to_their_existing_requests() {
    let folder = Folder::new();
    let text = "schema = 2\nprofile = \"local-v1\"\n[bindings]\nout = \"terminal\"\ncells = \"memory\"\nnow = \"time\"\nwork = \"workers\"\nsettings = \"env\"\n\
        [grants.terminal]\nkind = \"console\"\nactions = [\"write\"]\n\
        [grants.memory]\nkind = \"state\"\nlimits = { maximum_cells = 64 }\n\
        [grants.time]\nkind = \"clock\"\n\
        [grants.workers]\nkind = \"task\"\n\
        [grants.env]\nkind = \"environment\"\nnames = [\"HOME\"]\n";
    let evaluated = evaluate(
        &with_document(&folder, text),
        &params(&[
            ("out", "Console"),
            ("cells", "State"),
            ("now", "Clock"),
            ("work", "TaskAuthority"),
            ("settings", "Rava.Environment.EnvironmentGrant"),
        ]),
    )
    .unwrap();
    let r = &evaluated.selections.requests;
    assert_eq!((r[0].kind, r[0].maximum), (Kind::Console, usize::MAX));
    assert_eq!((r[1].kind, r[1].maximum), (Kind::State, 64));
    assert_eq!((r[2].kind, r[2].maximum), (Kind::Clock, 1));
    assert_eq!((r[3].kind, r[3].maximum), (Kind::TaskAuthority, 6));
    assert_eq!(evaluated.selections.environments["env"].names, vec!["HOME"]);
    assert_eq!(
        evaluated.selections.environments["env"].maximum_bytes,
        64 << 10
    );
    let console = text.replace("actions = [\"write\"]\n", "");
    assert!(
        evaluate(
            &with_document(&folder, &console),
            &params(&[("out", "Console")])
        )
        .is_err()
    );
}

#[test]
fn console_grants_list_read_and_write() {
    let folder = Folder::new();
    let p = params(&[("out", "Console")]);
    let console = |actions: &str| {
        evaluate(
            &with_document(
                &folder,
                &format!(
                    "schema = 2\nprofile = \"local-v1\"\n[bindings]\nout = \"terminal\"\n\
                     [grants.terminal]\nkind = \"console\"\nactions = {actions}\n\
                     limits = {{ maximum_write_bytes = 5 }}\n"
                ),
            ),
            &p,
        )
    };
    for (actions, read, write, names) in [
        ("[\"read\"]", true, false, vec!["read"]),
        ("[\"write\"]", false, true, vec!["write"]),
        ("[\"write\", \"read\"]", true, true, vec!["read", "write"]),
        ("[]", false, false, vec![]),
    ] {
        let evaluated = console(actions).unwrap();
        assert_eq!(
            evaluated.selections.console["terminal"],
            crate::console::ConsoleActions { read, write },
            "{actions}"
        );
        assert_eq!(evaluated.plan.entries[0].actions, names, "{actions}");
        assert_eq!(evaluated.selections.requests[0].maximum, 5);
    }
    for refused in ["[\"write\", \"write\"]", "[\"append\"]", "[\"error\"]"] {
        assert!(console(refused).is_err(), "{refused}");
    }
}

#[test]
fn metered_counters_are_stated_finite_or_unlimited() {
    let folder = Folder::new();
    let p = params(&[("random", "Rava.Security.EntropyGrant")]);
    let base = "schema = 2\nprofile = \"local-v1\"\n[bindings]\nrandom = \"entropy\"\n[grants.entropy]\nkind = \"entropy\"\n";
    let missing = format!("{base}limits = {{ maximum_calls = 4 }}\n");
    assert!(
        refusal(evaluate(&with_document(&folder, &missing), &p).unwrap_err())
            .0
            .contains("maximum_entropy_bytes")
    );
    let stated =
        format!("{base}limits = {{ maximum_calls = 4, maximum_entropy_bytes = \"unlimited\" }}\n");
    let evaluated = evaluate(&with_document(&folder, &stated), &p).unwrap();
    assert!(matches!(
        evaluated.selections.security["entropy"],
        crate::security::SecurityRequest::Entropy(_)
    ));
    assert_eq!(
        evaluated.plan.entries[0].broad,
        vec!["an unlimited metered counter"]
    );
    let old_name = format!("{base}limits = {{ maximum_calls = 4, maximum_bytes = 8 }}\n");
    assert!(evaluate(&with_document(&folder, &old_name), &p).is_err());
}

#[test]
fn policy_bounds_are_enforced_before_installation() {
    let folder = Folder::new();
    let p = params(&[("input", "FileRead")]);
    let large = format!("{READER}# {}\n", "x".repeat(1 << 20));
    assert!(evaluate(&with_document(&folder, &large), &p).is_err());
    let deep = format!("{READER}nested = {}1{}\n", "[".repeat(20), "]".repeat(20));
    assert!(evaluate(&with_document(&folder, &deep), &p).is_err());
    let reserved = READER
        .replace("[grants.documents]", "[grants.\"--read input\"]")
        .replace("input = \"documents\"", "input = \"--read input\"");
    assert!(evaluate(&with_document(&folder, &reserved), &p).is_err());
}

#[test]
fn a_descriptor_policy_needs_absolute_roots() {
    let folder = Folder::new();
    let mut inputs = with_document(&folder, READER);
    inputs.document.as_mut().unwrap().base = None;
    assert!(evaluate(&inputs, &params(&[("input", "FileRead")])).is_err());
    let absolute = READER.replace(
        "root = \"data\"",
        &format!("root = \"{}\"", folder.0.join("data").display()),
    );
    let mut inputs = with_document(&folder, &absolute);
    inputs.document.as_mut().unwrap().base = None;
    assert!(evaluate(&inputs, &params(&[("input", "FileRead")])).is_ok());
}

#[test]
fn evaluated_grants_install_and_enforce_their_scope() {
    let folder = Folder::new();
    let inputs = Inputs {
        document: None,
        flags: vec![
            Flag::parse(FlagKind::Read, "input=data/report.csv").unwrap(),
            Flag::parse(FlagKind::Write, "output=data/out.json").unwrap(),
        ],
        working_directory: folder.0.clone(),
    };
    let evaluated = evaluate(
        &inputs,
        &params(&[("input", "FileRead"), ("output", "FileWrite")]),
    )
    .unwrap();
    let mut host = crate::Host::real();
    let grants = host.install_selections(evaluated.selections).unwrap();
    assert_eq!(host.read(grants[0], "").unwrap(), b"a,b\n");
    assert_eq!(host.read(grants[0], "inner"), Err(crate::ReadIssue::Denied));
    assert!(host.save(grants[1], "", b"{}", None).is_ok());
    assert_eq!(
        host.save(grants[1], "report.csv", b"x", None),
        Err(crate::WriteIssue::Denied)
    );
    let zero = READER
        .replace("kind = \"file-read\"", "kind = \"file-write\"")
        .replace("[\"read\", \"list\"]", "[\"create\"]")
        .replace(
            "recursive = true",
            "recursive = true\nlimits = { maximum_write_bytes = 0 }",
        );
    let evaluated = evaluate(
        &with_document(&folder, &zero),
        &params(&[("input", "FileWrite")]),
    )
    .unwrap();
    let grants = host.install_selections(evaluated.selections).unwrap();
    assert_eq!(
        host.save(grants[0], "empty.txt", b"", None)
            .map(|r| r.byte_count),
        Ok(0)
    );
    assert_eq!(
        host.save(grants[0], "full.txt", b"x", None),
        Err(crate::WriteIssue::TooLarge)
    );
}

#[test]
fn the_resolved_policy_stands_alone_with_the_same_requests() {
    let folder = Folder::new();
    let text = READER.replace("input = \"documents\"", "input = \"documents\"\n");
    let mut inputs = with_document(&folder, &text);
    inputs
        .flags
        .push(Flag::parse(FlagKind::Write, "output=data/out.json").unwrap());
    // A document grant whose name a flag's grant would take keeps its name.
    let text = text.replace(
        "[grants.documents]",
        "[grants.write-output]\nkind = \"clock\"\n\n[grants.documents]",
    );
    inputs.document.as_mut().unwrap().text = text;
    let p = params(&[("input", "FileRead"), ("output", "FileWrite")]);
    let first = evaluate(&inputs, &p).unwrap();
    assert!(
        first.document.contains("[grants.write-output-2]"),
        "{}",
        first.document
    );
    let alone = Inputs {
        document: Some(DocumentInput {
            name: "descriptor".into(),
            text: first.document.clone(),
            base: None,
        }),
        flags: Vec::new(),
        working_directory: PathBuf::from("/"),
    };
    let second = evaluate(&alone, &p).unwrap();
    for (a, b) in first
        .selections
        .requests
        .iter()
        .zip(&second.selections.requests)
    {
        assert_eq!(
            (a.kind, &a.root, a.maximum, a.file_policy),
            (b.kind, &b.root, b.maximum, b.file_policy)
        );
    }
}

#[test]
fn a_lifetime_is_whole_seconds_and_delegation_is_refused() {
    let folder = Folder::new();
    let p = params(&[("input", "FileRead")]);
    let timed = READER.replace(
        "recursive = true",
        "recursive = true\nlifetime_seconds = 3600",
    );
    let evaluated = evaluate(&with_document(&folder, &timed), &p).unwrap();
    assert_eq!(evaluated.plan.entries[0].lifetime_seconds, Some(3600));
    assert_eq!(evaluated.selections.lifetimes.get("documents"), Some(&3600));
    assert!(
        evaluated
            .plan
            .render()
            .contains("lifetime  3600 s (policy)")
    );
    // The resolved policy `rava launch` passes on keeps the lifetime.
    let relaunched = evaluate(
        &Inputs {
            document: Some(DocumentInput {
                name: "resolved".into(),
                text: evaluated.document.clone(),
                base: None,
            }),
            flags: Vec::new(),
            working_directory: folder.0.clone(),
        },
        &p,
    )
    .unwrap();
    assert_eq!(relaunched.plan.entries[0].lifetime_seconds, Some(3600));
    let untimed = evaluate(&with_document(&folder, READER), &p).unwrap();
    assert!(untimed.plan.render().contains("lifetime  launch session"));
    assert!(untimed.selections.lifetimes.is_empty());
    for value in ["0", "4294967296", "\"1h\"", "1.5", "-1"] {
        let text = READER.replace(
            "recursive = true",
            &format!("recursive = true\nlifetime_seconds = {value}"),
        );
        assert!(
            evaluate(&with_document(&folder, &text), &p).is_err(),
            "{value}"
        );
    }
    let spelled = READER.replace("recursive = true", "recursive = true\nlifetime = 60");
    assert!(
        refusal(evaluate(&with_document(&folder, &spelled), &p).unwrap_err())
            .0
            .contains("lifetime_seconds")
    );
    let delegated = READER.replace(
        "recursive = true",
        "recursive = true\ndelegation = \"none\"",
    );
    assert!(
        refusal(evaluate(&with_document(&folder, &delegated), &p).unwrap_err())
            .0
            .contains("local-v1")
    );
}

#[test]
fn a_stream_bound_reaches_the_file_policy_and_the_plan() {
    let folder = Folder::new();
    let p = params(&[("input", "FileRead")]);
    let bounded = READER.replace(
        "recursive = true",
        "recursive = true\nlimits = { maximum_stream_bytes = 100 }",
    );
    let evaluated = evaluate(&with_document(&folder, &bounded), &p).unwrap();
    let policy = evaluated.selections.requests[0].file_policy.unwrap();
    assert_eq!(policy.maximum_stream_bytes, Some(100));
    assert!(!policy.bounded_streams);
    assert!(
        evaluated
            .plan
            .render()
            .contains("maximum_stream_bytes: 100 (policy)")
    );
    let plain = evaluate(&with_document(&folder, READER), &p).unwrap();
    assert_eq!(
        plain.selections.requests[0]
            .file_policy
            .unwrap()
            .maximum_stream_bytes,
        None
    );
}

const PROVIDER: &str = "schema = 2\nprofile = \"local-v1\"\n\n[bindings]\nservice = \"mail\"\n\n[grants.mail]\nkind = \"provider\"\noperations = [\"send\"]\nendpoints = [\"https://example.invalid\"]\ncredential_env = \"RAVA_SYNTHETIC_CONFIGURATION\"\n\n[grants.mail.limits]\nmaximum_message_bytes = 1024\ntimeout_nanoseconds = 1000000000\nmaximum_calls = 3\n";

#[test]
fn provider_grants_state_a_call_total() {
    let folder = Folder::new();
    let p = params(&[("service", "ProviderGrant")]);
    let evaluated = evaluate(&with_document(&folder, PROVIDER), &p).unwrap();
    assert_eq!(evaluated.selections.provider_calls.get("mail"), Some(&3));
    assert!(
        evaluated
            .plan
            .render()
            .contains("maximum_calls: 3 (policy)")
    );
    let unlimited = PROVIDER.replace("maximum_calls = 3", "maximum_calls = \"unlimited\"");
    let evaluated = evaluate(&with_document(&folder, &unlimited), &p).unwrap();
    assert!(evaluated.selections.provider_calls.is_empty());
    assert!(
        evaluated.plan.entries[0]
            .broad
            .contains(&"an unlimited metered counter")
    );
    let missing = PROVIDER.replace("maximum_calls = 3\n", "");
    assert!(
        refusal(evaluate(&with_document(&folder, &missing), &p).unwrap_err())
            .0
            .contains("limits.maximum_calls")
    );
}

fn web(grant: &str) -> String {
    format!(
        "schema = 2\nprofile = \"local-v1\"\n[bindings]\nweb = \"web\"\n[grants.web]\nkind = \"http-client\"\n{grant}"
    )
}
const WEB: &str = "origins = [\"https://api.example.com\"]\nschemes = [\"https\"]\nmethods = [\"GET\", \"HEAD\"]\nactions = [\"request\", \"receive-body\"]\naddress_classes = [\"public\"]\n";

#[test]
fn http_client_grants_refuse_each_omitted_field() {
    let folder = Folder::new();
    let p = params(&[("web", "Rava.HttpClient.HttpGrant")]);
    let evaluated = evaluate(&with_document(&folder, &web(WEB)), &p).unwrap();
    let policy = &evaluated.selections.http["web"];
    assert_eq!(
        policy.methods,
        vec![
            crate::http_policy::Method::Get,
            crate::http_policy::Method::Head
        ]
    );
    assert_eq!(policy.ports, None);
    assert_eq!(evaluated.selections.requests[0].kind, Kind::HttpClient);
    assert_eq!(evaluated.selections.requests[0].maximum, 1);
    for (field, fragment) in [
        ("origins", "origins = [\"https://api.example.com\"]\n"),
        ("schemes", "schemes = [\"https\"]\n"),
        ("methods", "methods = [\"GET\", \"HEAD\"]\n"),
        ("actions", "actions = [\"request\", \"receive-body\"]\n"),
        ("address_classes", "address_classes = [\"public\"]\n"),
    ] {
        let error = evaluate(
            &with_document(&folder, &web(&WEB.replace(fragment, ""))),
            &p,
        )
        .unwrap_err();
        let (message, _) = refusal(error);
        assert!(message.contains(field), "{field}: {message}");
    }
    let any = WEB.replace("[\"https://api.example.com\"]", "\"any\"");
    let (message, _) = refusal(evaluate(&with_document(&folder, &web(&any)), &p).unwrap_err());
    assert!(message.contains("ports"), "{message}");
    assert!(
        evaluate(
            &with_document(&folder, &web(&format!("{any}ports = [443]\n"))),
            &p
        )
        .is_ok()
    );
    let plain = WEB.replace("https://api.example.com", "http://api.example.com");
    assert!(evaluate(&with_document(&folder, &web(&plain)), &p).is_err());
    let wrong_port = format!("{WEB}ports = [8443]\n");
    assert!(evaluate(&with_document(&folder, &web(&wrong_port)), &p).is_err());
    let cidr = WEB.replace(
        "address_classes = [\"public\"]",
        "address_cidrs = [\"10.0.0.0/8\"]",
    );
    assert!(evaluate(&with_document(&folder, &web(&cidr)), &p).is_ok());
}

#[test]
fn http_credentials_bind_to_https_origins_the_grant_allows() {
    let folder = Folder::new();
    let p = params(&[("web", "Rava.HttpClient.HttpGrant")]);
    let credential = |origin: &str| {
        format!(
            "{WEB}credentials = [{{ origin = \"{origin}\", methods = [\"GET\"], paths = [\"/v1/\"], header = \"authorization\", prefix = \"Bearer \", credential_env = \"APP_API_TOKEN\" }}]\n"
        )
    };
    let evaluated = evaluate(
        &with_document(&folder, &web(&credential("https://api.example.com"))),
        &p,
    )
    .unwrap();
    let rendered = evaluated.plan.render();
    assert!(
        rendered.contains(
            "  adds      `authorization` from $APP_API_TOKEN to https://api.example.com (GET; /v1/)"
        ),
        "{rendered}"
    );
    assert!(
        evaluate(
            &with_document(&folder, &web(&credential("https://other.example.com"))),
            &p
        )
        .is_err()
    );
    let plain = credential("http://api.example.com")
        .replace(
            "origins = [\"https://api.example.com\"]",
            "origins = [\"http://api.example.com\"]",
        )
        .replace("schemes = [\"https\"]", "schemes = [\"http\"]");
    let (message, _) = refusal(evaluate(&with_document(&folder, &web(&plain)), &p).unwrap_err());
    assert!(message.contains("http"), "{message}");
}

#[test]
fn an_http_credential_cannot_reach_the_program_through_another_grant() {
    let folder = Folder::new();
    let grant = format!(
        "{WEB}credentials = [{{ origin = \"https://api.example.com\", header = \"authorization\", prefix = \"Bearer \", credential_env = \"APP_API_TOKEN\" }}]\n"
    );
    // An environment grant selecting the credential's variable.
    let environment = format!(
        "{}[grants.env]\nkind = \"environment\"\nnames = [\"APP_MODE\", \"APP_API_TOKEN\"]\n",
        web(&grant).replace("[bindings]\n", "[bindings]\nsettings = \"env\"\n")
    );
    let p = params(&[
        ("web", "Rava.HttpClient.HttpGrant"),
        ("settings", "Rava.Environment.EnvironmentGrant"),
    ]);
    let error = format!(
        "{:?}",
        evaluate(&with_document(&folder, &environment), &p).unwrap_err()
    );
    assert!(error.contains("HTTP client credential"), "{error}");
    let unrelated = environment.replace(", \"APP_API_TOKEN\"]", "]");
    assert!(evaluate(&with_document(&folder, &unrelated), &p).is_ok());
    // A secret slot reading the credential's variable.
    let secret = format!(
        "{}[grants.keys]\nkind = \"secret\"\nslots = [{{ name = \"token\", purpose = \"secret\", credential_env = \"APP_API_TOKEN\", encoding = \"utf8\", uses = [] }}]\ncreate = []\nlimits = {{ maximum_live_handles = 8, maximum_live_bytes = 4096, maximum_operations = 100, maximum_password_operations = 0, maximum_in_flight = 4 }}\n",
        web(&grant).replace("[bindings]\n", "[bindings]\nkeys = \"keys\"\n")
    );
    let p = params(&[
        ("web", "Rava.HttpClient.HttpGrant"),
        ("keys", "Rava.Security.SecretGrant"),
    ]);
    let error = format!(
        "{:?}",
        evaluate(&with_document(&folder, &secret), &p).unwrap_err()
    );
    assert!(error.contains("HTTP client credential"), "{error}");
}

#[test]
fn a_site_flag_equals_its_document_form_in_the_plan() {
    let folder = Folder::new();
    let p = params(&[("web", "Rava.HttpClient.HttpGrant")]);
    let flag = Flag::parse(FlagKind::Site, "web=https://api.example.com").unwrap();
    let flagged = evaluate(
        &Inputs {
            document: None,
            flags: vec![flag],
            working_directory: folder.0.clone(),
        },
        &p,
    )
    .unwrap();
    let document = web(
        "origins = [\"https://api.example.com\"]\nschemes = [\"https\"]\nports = [443]\n\
         methods = [\"GET\", \"HEAD\", \"POST\", \"PUT\", \"PATCH\", \"DELETE\", \"OPTIONS\"]\n\
         actions = [\"request\", \"send-body\", \"receive-body\"]\naddress_classes = [\"public\"]\n",
    );
    let written = evaluate(&with_document(&folder, &document), &p).unwrap();
    let flagged_policy = flagged.selections.http.values().next().unwrap();
    assert_eq!(flagged_policy, &written.selections.http["web"]);
    let (a, b) = (&flagged.plan.entries[0], &written.plan.entries[0]);
    assert_eq!(
        (&a.resource, &a.actions, &a.details, &a.limits),
        (&b.resource, &b.actions, &b.details, &b.limits)
    );
    assert!(
        flagged
            .plan
            .render()
            .contains("  methods   GET, HEAD, POST, PUT, PATCH, DELETE, OPTIONS")
    );
    assert!(
        Flag::parse(FlagKind::Site, "web=https://api.example.com/path")
            .and_then(|flag| evaluate(
                &Inputs {
                    document: None,
                    flags: vec![flag],
                    working_directory: folder.0.clone(),
                },
                &p,
            ))
            .is_err()
    );
}

#[test]
fn protected_destinations_join_the_pinned_table_in_the_plan() {
    let folder = Folder::new();
    let p = params(&[("web", "Rava.HttpClient.HttpGrant")]);
    let text = web(WEB).replace(
        "profile = \"local-v1\"\n",
        "profile = \"local-v1\"\nprotected_destinations = [\"10.0.0.0/8\", \"vault.internal\"]\n",
    );
    let evaluated = evaluate(&with_document(&folder, &text), &p).unwrap();
    let protected = &evaluated.selections.protected;
    assert_eq!(protected.names, vec!["vault.internal".to_owned()]);
    assert!(protected.address("10.1.2.3".parse().unwrap()));
    // Every credential endpoint of the pinned table, whatever class it falls in.
    for address in [
        "169.254.169.254",
        "fd00:ec2::254",
        "169.254.170.2",
        "169.254.170.23",
        "fd00:ec2::23",
        "168.63.129.16",
        "100.100.100.200",
        "192.0.0.192",
        "::ffff:168.63.129.16",
    ] {
        assert!(protected.address(address.parse().unwrap()), "{address}");
    }
    let rendered = evaluated.plan.render();
    assert!(
        rendered.contains("protected destinations, refused under every grant:"),
        "{rendered}"
    );
    assert!(rendered.contains("vault.internal"), "{rendered}");
    assert!(rendered.contains("169.254.169.254"), "{rendered}");
    assert!(rendered.contains("168.63.129.16"), "{rendered}");
    let wrong = text.replace("\"vault.internal\"", "\"not a name\"");
    assert!(evaluate(&with_document(&folder, &wrong), &p).is_err());
}

#[test]
fn the_description_names_an_http_grant_and_its_actions() {
    let description = description::Description::new(
        "0.0.3",
        "main",
        false,
        &[("web".into(), "Rava.HttpClient.HttpGrant".into())],
        |_| None,
    );
    let grant = &description.grants[0];
    assert_eq!(grant.kind, "http-client");
    assert_eq!(grant.selectors, ["origin", "any origin"]);
    assert_eq!(grant.actions, ["request", "send-body", "receive-body"]);
}

fn db(grant: &str) -> String {
    format!(
        "schema = 2\nprofile = \"local-v1\"\n[bindings]\nstore = \"store\"\n[grants.store]\nkind = \"database\"\n{grant}"
    )
}
const DB: &str = "driver = \"sqlite-v1\"\nroot = \"data\"\ndatabases = [\"orders.db\"]\nactions = [\"read\", \"write\"]\n";

#[test]
fn database_grants_refuse_each_omitted_field_and_resolve_their_folder() {
    let folder = Folder::new();
    let p = params(&[("store", "Rava.Database.DatabaseGrant")]);
    let evaluated = evaluate(&with_document(&folder, &db(DB)), &p).unwrap();
    let policy = &evaluated.selections.databases["store"];
    assert_eq!(policy.root, folder.0.join("data"));
    assert!(policy.actions.read && policy.actions.write && !policy.actions.create);
    assert_eq!(policy.single(), Some("orders.db"));
    assert_eq!(evaluated.selections.requests[0].kind, Kind::Database);
    let rendered = evaluated.plan.render();
    assert!(rendered.contains("database grant `store`"), "{rendered}");
    assert!(rendered.contains("  databases orders.db"), "{rendered}");
    assert!(
        rendered.contains("maximum_live_leases: 8 (profile)"),
        "{rendered}"
    );
    for (field, fragment) in [
        ("driver", "driver = \"sqlite-v1\"\n"),
        ("root", "root = \"data\"\n"),
        ("databases", "databases = [\"orders.db\"]\n"),
        ("actions", "actions = [\"read\", \"write\"]\n"),
    ] {
        let error =
            evaluate(&with_document(&folder, &db(&DB.replace(fragment, ""))), &p).unwrap_err();
        let (message, _) = refusal(error);
        assert!(message.contains(field), "{field}: {message}");
    }
    for wrong in [
        DB.replace("sqlite-v1", "postgresql17-v1"),
        DB.replace("orders.db", "orders.db-journal"),
        DB.replace("\"data\"", "\"data/report.csv\""),
        format!("{DB}limits = {{ maximum_live_leases = 65 }}\n"),
        format!("{DB}limits = {{ maximum_waiters = 257 }}\n"),
        format!("{DB}limits = {{ pool_reuse = 1 }}\n"),
        format!("{DB}limits = {{ maximum_tables = 1 }}\n"),
    ] {
        assert!(
            evaluate(&with_document(&folder, &db(&wrong)), &p).is_err(),
            "{wrong}"
        );
    }
    let any = DB.replace("[\"orders.db\"]", "\"any\"");
    let limits = format!("{any}limits = {{ maximum_waiters = 0, maximum_storage_bytes = 0 }}\n");
    let evaluated = evaluate(&with_document(&folder, &db(&limits)), &p).unwrap();
    let policy = &evaluated.selections.databases["store"];
    assert_eq!(policy.limits.waiters, Some(0));
    assert_eq!(policy.limits.storage_total, Some(0));
    assert!(
        evaluated.plan.entries[0]
            .broad
            .contains(&"any database in the folder")
    );
}

#[test]
fn the_description_names_a_database_grant_and_its_actions() {
    let description = description::Description::new(
        "0.0.3",
        "main",
        false,
        &[("store".into(), "Rava.Database.DatabaseGrant".into())],
        |_| None,
    );
    let grant = &description.grants[0];
    assert_eq!(grant.kind, "database");
    assert_eq!(grant.actions, ["read", "write", "create", "migrate"]);
}
