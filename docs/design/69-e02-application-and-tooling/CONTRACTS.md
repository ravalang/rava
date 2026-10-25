# Design 69 — Activation and integration contracts

**Status:** Part of [Design 69](../69-e02-application-and-tooling.md). Designs 54, 55, 59
and 60 retain the exact public operation signatures, behavior and bounds. These
bindings complete their implementation interfaces.

## Module ownership

| Module and source under stdlib/Rava | Public surface | Standard dependencies |
| --- | --- | --- |
| Rava.Failure / Failure.rava | Ordinary Failure<E,C>, fields reason and context | None |
| Rava.Arguments / Arguments.rava | Opaque Arguments; ArgumentIssue; three functions | None |
| Rava.Codec / Codec.rava | Nine nominal types; FieldFailure alias; 15 functions | Rava.Failure |
| Rava.Json / Json.rava | json tree; make json | None |

None means no additional Standard source dependency; existing Core resolution
remains. Rava.Codec imports Rava.Failure as Failures and aliases FieldFailure to
Failures.Failure<FieldIssue,CodecContext>. The nine Codec types are ValueCodec,
CodecPathSegment, CodecContext, NodeKind, NodeMismatch, TreeLimitKind, TreeLimit,
TreeLimits and FieldIssue. Their exact layouts and all 17 Codec/Json functions
are in [Design 60](../60-explicit-codecs/CONTRACTS.md).

```rava
domain Rava.Failure

public type Failure with any E, C has
  reason of E
  and context of C
```

The Arguments module owns these exact pure signatures:

```text
arguments(from: List<Bytes>) -> Outcome<Arguments,ArgumentIssue>
argument bytes(from: Arguments) -> List<Bytes>
argument strings(from: Arguments) -> Outcome<List<String>,ArgumentIssue>
ArgumentIssue = TooMany | TooLarge | ContainsNul(Index) | InvalidEncoding(Index)
```

[Design 54](../54-configuration-and-authority/CONTRACTS.md) fixes ordering,
limits and failure precedence. No public generic Diagnostic/project operation
is added. Constructor/field access remains ordinary Rava. Each of the 20 new
functions and 16 existing String functions receives a complete Design 59 operation
block and at least one executable example. Codec profile/law evidence remains
separate from freely constructed ValueCodec records.

## Closed bridge and opaque admission

Replace the single-module signature document with this bridge schema 2 shape.
Both bridge-signatures.json and the enclosing generated bridge.json advance
their bridge_schema to 2. Catalog, source-list and lock schema numbers retain
their existing independent meanings.

```text
{ bridge_schema: 2,
  modules: [{module: String, operations: [Operation], types: [BridgeType]}] }
Operation = { code: Integer, intrinsic: String, name: String,
              parameters: [{label: String, type: String}],
              result: String, effects: [] }
```

Operation fields retain schema 1's checked canonical type spelling. Existing
record/variant BridgeType rows retain their fields. Add one closed opaque row,
exactly `{kind:"opaque",name:"Rava.Arguments.Arguments",binding:"KernelArguments"}`.
Only the matching toolchain defines this row's runtime role and storage contract.
Modules sort by domain, operations by code and types by qualified name. Reject
unknown/duplicate fields, domains, codes, bindings and invalid/mismatched types.
The four modules with private operations are Arguments, Codec, Json and String.
Failure has an empty operations list and owns the concrete record dependency row
described below. Generic public codec composition gains no intrinsic registration.

| Code | Module | Intrinsic | Private signature, all pure |
| --- | --- | --- | --- |
| 117–132 | Rava.String | Existing names | Existing 16 signatures, unchanged |
| 133 | Rava.Arguments | _rava_arguments_arguments | (from: List<Bytes>) -> Outcome<Rava.Arguments.Arguments,Rava.Arguments.ArgumentIssue> |
| 134 | Rava.Arguments | _rava_arguments_argument_bytes | (from: Rava.Arguments.Arguments) -> List<Bytes> |
| 135 | Rava.Arguments | _rava_arguments_argument_strings | (from: Rava.Arguments.Arguments) -> Outcome<List<String>,Rava.Arguments.ArgumentIssue> |
| 136 | Rava.Codec | _rava_codec_integral_number | (value: Number) -> Option<Int> |
| 137 | Rava.Codec | _rava_codec_check_tree_limits | (value: DataTree, within: Rava.Codec.TreeLimits) -> Outcome<Unit,Rava.Failure.Failure<Rava.Codec.FieldIssue,Rava.Codec.CodecContext>> |
| 138 | Rava.Json | _rava_json_json_tree | (from: Json) -> DataTree |
| 139 | Rava.Json | _rava_json_make_json | (from: DataTree) -> Json |

Serialized signatures use these fully qualified canonical names. Expand aliases
before descriptor comparison. The Rava.Failure module owns exactly this concrete
bridge dependency row, using the existing record row shape:

```text
{ kind: "record",
  name: "Rava.Failure.Failure<Rava.Codec.FieldIssue,Rava.Codec.CodecContext>",
  fields: [{name:"reason",type:"Rava.Codec.FieldIssue"},
           {name:"context",type:"Rava.Codec.CodecContext"}] }
```

Rava.Codec owns its ordinary closed FieldIssue, CodecContext, CodecPathSegment,
NodeKind, NodeMismatch, TreeLimitKind, TreeLimit and TreeLimits rows. Existing
Core DuplicateKey<String>, List and numeric dependencies retain their identities.
Build-time validation closes that dependency graph explicitly. These ABI rows
describe the existing source declarations; they do not duplicate editable
public operation documentation.

Preserve a structured nominal origin/declaration key and ordered normalized type
arguments through specialization, checked core metadata and native registration.
Alias FieldFailure resolves to the exact Failure instantiation above. A generated
display name such as RavaDataN is only presentation and cannot establish that
identity. Independent core/native checks compare the structured identity, actual
referenced argument types and the complete substituted layout. A same-shaped
project record, another Failure specialization, a wrong-bundle Standard type or
reordered generic arguments is rejected. Descriptor strings are parsed as the
closed canonical type format, never compared to a user-controlled display name.

Code 136 returns present exactly when the reduced denominator is one, otherwise
absent; numeric work/allocation is charged without rounding. Public decode integer
maps absence to FractionalNumber. Decode natural then uses existing as natural
and explicitly maps its negative result. Remaining field/composition/path helpers
use ordinary source. Preserve old Json literal/interpolation primitives and their
insertion-order behavior; the new bridges perform the defined eager validation
and canonical object sorting without parsing/rendering an intermediate String.

Direct-call admission requires exact Standard origin, source and bundle digests,
module and operation. Existing private function-value restrictions remain. Copied
source, name prefixes, project aliases and shadowing confer no admission. The
bridge symbol hashes the complete schema and all descriptor/kernel/dispatch
inputs. Library/runtime mismatches fail before execution.
Emit the paired bridge-symbol reference for any admitted opaque Arguments type
or entry descriptor as well as for private operations, including an entry which
simply returns its Arguments value and executes no private call.

The verified Arguments source uses existing syntax:

```rava
domain Rava.Arguments
public alias Arguments to KernelArguments
```

Only that exact source receives KernelArguments. Its internal nominal key differs
from the alias key, preventing recursive expansion; imported aliases retain one
nominal identity. Add append-only metadata role Arguments = 37; roles 0–36 keep
their meanings. Its normalized private record has exactly one field, values of
List<Bytes>. This internal field never appears in a public interface. Runtime
storage owns those immutable ordered Bytes through the same accounted
constructor/capture path. Source, core and native checks reject
structural construction, storage projection, ordered comparison and forged roles.
Equality costs O(count + bytes); copying/capture/task transfer follow immutable
sharing. Rendering exposes counts only. Public interfaces, metadata, locks,
hover and docs expose the public opaque identity without kernel spelling/storage.
No Arguments name is added to implicit Core.

## Selected entry and launch inputs

The compiler supplies one selected-entry descriptor to all execution consumers:

```text
Entry = { function, parameters: [EntryParameter] }
EntryParameter = { label, nominal_type, source: Arguments | Grant(kind), span }
```

Core independently validates the selected monomorphic function, actual parameter
types, labels, arity and at most one Arguments slot. Source order is preserved.
Library functions with ordinary parameters remain ordinary functions; selected
entry validation applies launch restrictions. Host mappings use only the grant
subset; runtime constructs the complete ordered argument vector. Validate input
admission and mapping/schema before acquisition; later failures settle all earlier
acquisitions and partial value allocations. Argument admission or nonempty input
to a nonaccepting entry uses E_LAUNCH/status 1 in both engines. Mapping/schema
selection retains E_GRANT, source entry-shape rejection retains E_ENTRY, and
typed construction, runtime configuration and R011 errors stay distinct.

Run/reference delimiters follow Design 54, including literal filename `--` and
tool flags in the suffix. All option prepasses share that interpretation. Preserve
OS bytes and forward using Command arguments. Arguments-only launch needs no
manifest; nonempty input to an entry without Arguments fails. Main-result rendering
and exit policy remain unchanged. Check/build/lock capture no application inputs.

Embeddings gain an explicit immutable byte-vector input. Existing entry points
delegate with an empty vector. Explicit inputs never fall back to ambient argv.
Capture precedes module initialization and survives caller-buffer mutation.
OS exec limits can reject a value below Rava's semantic bound; exact maxima are
tested through capture/constructor APIs, with attainable OS launches testing actual
byte parity. Arguments remains unsupported as a test parameter under metadata v1.

## Project creation

```text
rava init DIRECTORY [--name NAME] [--json]
rava init -- -directory
```

Reuse existing color handling, literal-operand rules and usage/status 2. Require
one DIRECTORY and reject extra/unknown/duplicate options. Explicit NAME uses the
existing manifest name rules/limits. Otherwise use the exact nonempty UTF-8
destination basename, with no slugification. An unusable default requires --name.
The source domain is Application, independently of path and display name.
Create exactly these deterministic UTF-8/LF files:

```toml
[project]
name = "<TOML-escaped selected name>"
language = "0.1"
unicode = "16.0.0"
markdown = "commonmark-0.31.2-safe"

[grants]

[modules]
Application = "application.rava"
```

```rava
domain Application

def main() ret Int =
  let scores be [10, 20, 30]
  let total be from scores as score
    keep those where score > 10
    then calculate sum of score
  return total
```

These are rava.toml and application.rava. No lock, grant, dependency, Git/IDE file
or network operation is implicit. Template profile fields use the current
toolchain's existing constants. Validate the manifest/source with the compiler
before publication, without executing the program, Cargo or Clang.

The parent must exist. Resolve and pin its directory once. A symlink used to
select a parent is deliberately resolved there; later replacement cannot redirect
the pinned writes. Require an absent destination leaf, rejecting existing files,
directories including empty ones, symlinks and dangling links. Reject empty/dot/
dot-dot leaves. Exclusively create a sibling stage, write/synchronize/validate,
then use the OS no-replace directory publication operation. Concurrent creation
has one winner. A check followed by ordinary path rename is insufficient.
The narrow audited filesystem helper belongs to the host OS boundary.
Immediately before publication recheck the selected parent pathname against the
pinned parent, and the staging directory/files against their owned identities
and exact validated two-file contents. Synchronize the staged directory itself.
Parent or stage substitution aborts publication; cleanup obeys the same identity
checks. Destination absence is enforced atomically by no-replace publication.

Before publication, cleanup removes only unchanged staging entries owned by this
invocation. If ownership/cleanup cannot be established, preserve the stage and
report its path. After publication, preserve the complete project on parent-sync
or output failure and report published=true. Abrupt interruption can leave a stage;
there is no broad startup cleanup or replacement on retry. Successful publication
includes parent synchronization under the filesystem's existing guarantees.

Creation/validation/publication errors use E_INIT/status 1, with stage/path and
publication evidence in the common renderer. Output failure retains status 74.
Success prints the created paths and explicit check/run commands. JSON receipt:

```text
{ schema: "rava.init", version: 1, status: "created" | "failed",
  published: Bool, directory: String, name: String | null,
  files: [String], stage: String, diagnostics: [Diagnostic] }
```

Stages: selection, staging, writing, validation, publication, synchronization,
output, complete. The final-file list is empty before publication and exactly
[application.rava,rava.toml] afterward. Paths use existing display conventions;
OS operations retain lossless paths. A receipt records creation and its actual
validation, without inventing an external build/test result. Output failure may
prevent a receipt; a writable diagnostic channel retains publication state.

## Metadata and typed test transport

Implement the entire [Design 59 v1 contract](../59-shared-tooling-metadata/CONTRACT.md),
including direct checked declarations/types, opt-in comments, source segments,
private/public views, commands, bounds and deterministic identities. Display
signatures are never parsed into compiler facts. Shared diagnostic identities can
be constructed without a metadata export; see the evidence binding annex.

Every test executes once in its own process with fresh initialization/runtime/
tasks/host. Native/reference share the verified test descriptor and result
projection. Discovery permits only Bool, the exact rule Outcome, and Assessment;
reject generic, affine-result and arbitrary-parameter cases. Missing grants block
the affected test while others continue. An empty selected test set gives
no_tests; a nonempty all-blocked selection retains blocked receipts and fails.

Use the preparation, READY, START, RESULT and settlement protocol in
[TEST-PROTOCOL.md](TEST-PROTOCOL.md). Dedicated child-state and parent-control
pipes remain separate from stdout/stderr. Each frame has an unsigned 32-bit
big-endian byte length followed by UTF-8 JSON. Enforce each channel's transport
cap before allocation and READY's smaller semantic cap after bounded decoding,
as specified in TEST-PROTOCOL.md. The final RESULT payload has this internal shape:

```text
{ schema: "rava.test-result", version: 1, export_digest: Digest,
  test: <Design59 TestReceipt.test>, assertion: "passed" | "failed" | "not_observed",
  diagnostics: [<sanitized schema-4 Diagnostic>] }
```

Strictly reject unknown/duplicate fields, invalid UTF-8/JSON, duplicate or
out-of-phase frames, trailing bytes, missing EOF/result, wrong version/identity
or oversized payload.
The child is the paired runner implementation, not a user-specified executable.
Native result extraction uses verified roles; reference reads the same typed
values. Neither serializes arbitrary program data or parses displayed output.
The parent independently determines final settlement after child/task cleanup
and process reaping; a pass followed by cleanup failure cannot pass the receipt.

Retain Design 59's separately drained 64 KiB stdout/stderr caps, default
30-second execution deadline, allowed explicit timeout range and fault/interruption
distinctions. User environment/input cannot select a trusted test descriptor or
produce a runner pass. Transport diagnostics preserve original spans through the
runner's immutable source identity map, rejecting stale/unmapped byte anchors.

Examples check/execute against their selected immutable graph as public consumers.
They retain exact stripped-comment segment maps and create no source or lock
files. CLI/LSP/JSON consume the same model, with metadata diagnostics separate
from normal compilation. Existing test/report schema versions are independent
of explanation schema 4 and bridge schema 2.
