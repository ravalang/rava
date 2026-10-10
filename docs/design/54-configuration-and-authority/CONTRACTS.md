# Design 54 — Detailed startup and configuration contracts

**Status:** Part of [Design 54](../54-configuration-and-authority.md), implemented in
Rava 0.0.2. The owning standard-library modules are imported explicitly
(`Rava.Arguments`, `Rava.Environment`).

## Arguments

`Arguments` is an opaque immutable value with ordered byte strings. It is data,
not authority, and may be copied, captured and transferred between tasks. It has
no public storage projection, no environment access and no executable-path field.
Argument indexes are zero-based Index values. Supported native targets supply
their Unix `argv` bytes unchanged; admission requires no UTF-8 conversion.
Equality compares the ordered byte values exactly and costs O(total bytes +
count); there is no ordered comparison. Default rendering exposes only argument
and byte counts. Callers obtain payload values through the explicit operations.

| Operation | Signature and meaning |
| --- | --- |
| `arguments` | `(from: List<Bytes>) -> Outcome<Arguments, ArgumentIssue> requires []`. Creates an ordinary snapshot for composition/testing; preserves order, empties and duplicates. Checks the same bounds as launch capture. |
| `argument bytes` | `(from: Arguments) -> List<Bytes> requires []`. Returns the ordered lossless values. Immutable payload buffers may be shared; list construction is linear in argument count. |
| `argument strings` | `(from: Arguments) -> Outcome<List<String>, ArgumentIssue> requires []`. Strict UTF-8 decoding in order; InvalidEncoding identifies the first invalid argument. No partial String list is returned. Success preserves empty strings; no normalization, shell splitting, expansion or quote processing occurs. |

The closed `ArgumentIssue` variants are `TooMany`, `TooLarge`,
`ContainsNul(Index)` and `InvalidEncoding(Index)`. The first three apply to
construction; conversion can produce only InvalidEncoding. Arguments follow
the Unix argument invariant: a value contains no zero byte. The constructor
rejects embedded NUL, identifying the first affected argument; it never truncates
the value or creates a synthetic snapshot unavailable through native launch.
An individual value admits at most 1,048,576 bytes;
a snapshot admits at most 4,096 arguments and 1,048,576 aggregate payload bytes.
These bounds match current String storage capacity while limiting list overhead.
Check the count first, stopping at the 4,097th argument; then check lengths and
their aggregate with checked arithmetic; finally scan values in order for NUL
before copying. These checks define precedence when several failures apply.
Empty arguments consume a count slot; empty snapshots are valid. Every constructor uses these same semantic
bounds. A stricter embedding or execution-memory budget can reject admission as
an engine limit, preserving R011's separate fault category.

Conversion takes O(total bytes + count), allocates at most the output payload
plus bounded list/managed-value overhead, and uses execution-memory accounting.
Repeated conversions repeat that work; no invisible retained conversion cache is
required. A constructor's invalid UTF-8 Bytes remain valid Arguments.

Native launch exceeding argument bounds fails before entry with `E_LAUNCH` and
status 1; evidence contains counts/limits, not payloads. Source construction gives
the typed ArgumentIssue. Non-Unix targets must specify their lossless native
representation before adding support; UTF-16 Windows arguments are not silently
converted into this Unix-byte target contract.

## Entry and forwarding algorithm

Compiler entry metadata is an ordered list of
`{label, nominal_type, source: arguments | grant}`. Exactly zero or one entry
parameter may have nominal type Arguments; aliases preserve this identity.
Every other parameter must remain a supported capability kind. User-defined
types called Arguments do not qualify. Two argument parameters are a source
entry error. Generic entries and arbitrary Int/String entry parameters retain
their existing rejection. The argument label is not a reserved spelling.

Grant mappings are validated against only the grant subset. Mapping the argument
label is an extra mapping error. With no Arguments parameter, a nonempty forwarded
list is `E_LAUNCH`; an empty list remains valid. No manifest is needed for an
arguments-only entry. Native/source/reference launch all build the same ordered
entry-value vector. The runtime replaces its current one-grant-per-parameter
assumption with this checked metadata; the verified core validates it independently.

For `run` and `reference`:

1. Parse tool options and exactly one source selector (FILE or `--manifest PATH`).
2. Before a selector, `--` makes the immediately following token the literal
   FILE selector. Retain the existing literal-path mode; only a following `--`
   starts the newly supported application argument suffix.
3. After a selector, `--` starts the application suffix immediately. Copy every
   remaining OS argument exactly once, including further `--` tokens.
4. Tool-looking arguments in that suffix, including `--json`, `--grant` and
   `--help`, reach the application. Tool-looking arguments before it keep their
   existing tool meaning. Native forwarding uses `Command` arguments, never a
   shell-built command string.

Thus `rava run -- -input.rava -- --help` selects literal `-input.rava` and supplies
one application argument `--help`. `rava run program.rava -- -- --help` supplies
two arguments: `--` and `--help`. Commands other than run/reference retain their
existing filename separator semantics and reject extra positional operands.
If the escaped filename itself is `--`, that token is the selector: the first
following separator starts forwarding. Regression fixtures must show identical
meaning for every formerly accepted delimiter invocation; newly accepted argument
suffixes extend cases that previously rejected extra positional operands.

A built executable keeps `--manifest` and `--grant` as launch options before its
first `--`; the suffix is application data. No suffix means no application data.
Ordinary main-result rendering remains the current launcher policy. Future
console/exit contracts must explicitly decide application stdout and exit codes;
an integer main result does not silently become a process exit status here.

## Selected environment

Manifest request:

```toml
[grants.settings]
kind = "environment"
names = ["APP_MODE", "APP_ENDPOINT"]
maximum_bytes = 65536
```

Names are unique case-sensitive ASCII matches of `[A-Za-z_][A-Za-z0-9_]*`, at most
128 bytes each; 1–256 names are required. `maximum_bytes` is a required positive
integer, at most 1,048,576. The allowance counts the sum of present value payload
bytes, excluding names; names have their independent bound. Unknown fields,
duplicates, invalid names, empty name sets and overlap with any `credential_env`
in this manifest fail schema validation. Existing grant schemas are unchanged.

After complete mapping/schema validation, the host installs each selected named
request once. Capture only named values, including absence; do not enumerate the
process environment. Inspect each value against the remaining allowance before
copying. Excess total payload fails that grant's installation with `E_GRANT`
before entry; diagnostics give the request/name/limit, excluding value bytes.
Invalid UTF-8 is retained as a per-name InvalidEncoding state without a lossy
String. Multiple mappings of the same request share a captured snapshot.

`EnvironmentIssue` is the closed family `Denied`, `InvalidName`,
`InvalidEncoding`. The lookup operation validates live host/kind/generation first,
then name syntax, then selection membership. Revoked/foreign/wrong-kind grants
and unselected names give Denied; malformed names give InvalidName only after a
valid handle. Allowed absent names give `perfect absent`; allowed empty names
give `perfect present ""`; valid present values give their exact String; invalid
encoding gives `imperfect InvalidEncoding`. The payload is not part of the error.
Lookup is O(name length + log selected-name-count), plus O(value bytes) if copying
into the managed heap is required. Per-runtime immutable sharing may avoid repeat
copies without changing these upper bounds.

The new Environment effect represents access to a host-owned snapshot. Grant
sharing follows the existing host approval, lifetime and task-transfer checks;
it does not change Cell/stream isolation. No source attenuation primitive is
introduced here. An embedding host may create a narrower grant from a snapshot,
with fewer names and no larger allowance, sharing parent revocation. Expansion
requires fresh host authorization and a new snapshot. Existing returned Strings
remain accessible after revocation.

Providers retain their existing `credential_env` references, one-time resolution,
MissingCredential/InvalidConfiguration behavior and zeroizing host storage.
Source checking, builds and lock generation validate references without resolving
them. General environment grants intentionally release selected non-secret
configuration into source values; credentials use the provider/secret boundary.
No arbitrary credential export or automatic secret discovery is introduced here;
secrets are Design 64.

## Application records and precedence

The application composition function constructs its own typed configuration
record using ordinary Rava functions, records, Option and Outcome. The standard
does not require an untyped universal configuration map or runtime DI container.
Each field documents its source names, decoding, required/optional/defaulted
status, constraints and whether it may appear in diagnostic evidence.

The canonical merge order is low-to-high: declared defaults; explicitly supplied
file snapshots in their written order; explicitly selected environment inputs;
parsed application arguments. A caller-supplied finished options record goes
directly to the receiving library; the library performs no further merge.
Application-specific order is declared in its composition function and help/docs.

Validate each supplied source completely before selecting values. A source error
remains a failure even if its fields would be overridden. Later files may
override earlier files, but duplicate scalar assignments inside one source fail.
Repeated list options require an explicit list/append parser contract; they are
not implicitly merged. Explicit absence in an override is a field-specific
operation, not conflated with an absent source key. Only after merging are missing
required fields rejected and cross-field constraints checked. Default values and
empty strings are never interpreted as permission to access external resources.

Sources retain their safe origin: explicit default, file source/revision/byte
span, selected environment name, or zero-based argument index. Diagnostics use
the common source/evidence model; values remain excluded unless the operation's
approved disclosure contract permits them. Application configuration failures
are typed application causes; CLI launch/schema failures are tool diagnostics;
execution exhaustion remains an R011 fault. Design 55 supplies the common evidence
representation and rendering contract.

## Activation and dependencies

| Boundary | Required decision/change |
| --- | --- |
| R053 language revision | Environment is registered under language 0.0.2, including syntax/typing/core/native validation, masks, tooling and interface hashing. Language 0.0.1 retains eight labels; no unversioned ninth bit exists. |
| Entry compatibility | Extend the entry rule for Arguments explicitly. Preserve zero-parameter/grant-only entries, existing mappings, manifest-relative roots, checks/builds without resource acquisition and main result behavior. |
| Standard modules / Design 62 | Assign explicit module identity/import binding for Arguments and EnvironmentGrant before their source APIs are enabled; preserve existing project/Core resolution. |
| Design 63 resource composition | Preserve all four old callback bounds. Specify a distinct expanded/versioned API and conversion rules before accepting Environment/Process jobs. Decide console lifecycle, cancellation, subprocesses and exit results separately. |
| Design 55 failures | Register E_LAUNCH and the new source/typed reason evidence through the shared catalog; keep payload redaction and original file-byte locations. |
| Design 61 native boundary | Admit environment lookup/argument adapters with target-specific byte ownership and cleanup; trusted native code receives no implicit package authorization. |
| Design 59 tests | Runner supplies test hosts, selected snapshots and grants explicitly; source-level substitutes use the same typed operation interfaces. |
| Design 65 builds | Declare selected toolchain/native/generated inputs, build permissions, outputs and cache identity; no application-grant reuse or import-triggered build effects. |

Existing runtime environment controls and build-tool overrides keep their current
names and defaults. An embedding host's explicit configuration excludes fallback
reads for the supplied setting; absent settings use the documented existing
environment/default order. Capture runtime settings before module initialization
and inherit the immutable configuration in tasks. Existing invalid runtime
settings retain their established diagnostic/exit policy until an explicit
migration says otherwise.

## Test matrix

| Area | Required cases |
| --- | --- |
| Compatibility | Existing standalone/package/native invocations, zero/grant-only main, literal dash-leading filenames, existing grant failures and build-tool overrides unchanged. |
| Entry | Arguments-only/mixed entries, arbitrary label/alias, duplicate argument parameter, forged same-name type, missing/extra/wrong-kind mappings, nonempty input to old main. |
| Byte forwarding | Empty list and empty element, whitespace/quotes/Unicode, invalid UTF-8, constructor NUL rejection and failure precedence, dash-leading values, both separator positions, extra separators, 4,096/4,097 entries and payload-boundary bytes. |
| Environment | Absent versus empty, invalid encoding, selected/unselected/invalid names, name and total-byte bounds, duplicates/unknown fields, credential overlap, unchanged snapshot after host mutation. |
| Lifetime/privacy | Shared named mapping, revoke/foreign handles, host attenuation, unchanged already-returned data, snapshots released, no value/secret in diagnostics or Debug. |
| Configuration | Each precedence pair, multiple file order, invalid shadowed input, unknown/duplicate fields, required/optional/defaulted values, empty/zero/false, cross-field rejection, retained source origin. |
| Effects/isolation | Missing Environment declaration, pure rule/query rejection, old callback rejection, pre-batch config capture accepted, forged grants rejected in source/core/native metadata. |
| Launch rollback | A later grant installation fails after an earlier acquisition; no retained descriptors, snapshots, credentials or live work after failure; no application body executed. |
| Parity/cost | Same Arguments/typed results in native/reference engines; one snapshot per selected named grant, bounded allocations, linear argument capture/conversion and recorded host limits. |
| Build/test boundaries | check/build/lock resolve no credentials or app inputs; source/test dependency cannot enable grant creation or build hooks; explicit test-host fixtures cover failures without external services. |
