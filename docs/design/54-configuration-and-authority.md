# Design 54 — Configuration and authority

**Status:** Implemented in Rava 0.0.2: `Rava.Arguments` and argument forwarding,
and `Rava.Environment` with the Environment effect of language 0.0.2. It defines
configuration and authority for applications, libraries, builds and launches. The
[contract annex](54-configuration-and-authority/CONTRACTS.md) supplies the exact
launch, argument, environment and migration rules.

## Problem and governing contracts

Applications need arguments and validated configuration without acquiring the
launcher's entire environment or allowing a dependency to configure its own
permissions. The current launcher accepts capability parameters only. Its
`--` separator escapes a source filename; it does not forward application
arguments. Adding startup inputs without separating these meanings would change
existing invocations and blur configuration with authority.

Retain [R049/R053/R065/R076](../spec/v0.1/SPECIFICATION.md) and
[Design 30](30-provider-authority-and-transport.md): pure module initialization,
explicit launch grant mappings, opaque handles, host-owned credentials, bounded
tasks and fixed callback effect sets. This design extends the capability-only
entry rule with one immutable argument input. It revises R053 for environment
access in language 0.0.2; language 0.0.1 retains its existing effect set.

## Decisions

### 1. Four owners and four configuration boundaries

| Boundary | Origin and precedence | Absence and authority |
| --- | --- | --- |
| Build | Explicit command and host-selected toolchain; project manifest/lock supply declared inputs. Existing `RAVA_CLANG`/`RAVA_RUNTIME_LIB` select build tools under their current rules. | Missing required inputs fail before publication. Build authority belongs to the invoking host. Application grants neither authorize nor execute build steps. |
| Launch | Explicit manifest and `--grant label=name`; host policy can narrow or refuse requests. Runtime controls are captured once from explicit embedding settings, otherwise existing documented environment settings, otherwise release defaults. | Each capability label requires exactly one compatible mapping. No selected request means no installed authority. Invalid supplied settings fail; defaults apply only to absence. |
| Application | Composition code selects and validates typed sources. Canonical order is defaults, explicitly selected configuration files, selected environment values, then application arguments. | Each field declares required, optional or defaulted status. Present empty/zero/false values remain present. Missing required values produce application configuration failure. |
| Library | Explicit parameters, options records, functions and capability handles supplied by the caller. | An omitted optional value follows that operation's documented rule. Libraries do not discover files, environment, services or credentials through import/initialization. |

There is no implicit `.env`, home-directory configuration, ancestor search or
application table in `rava.toml`. An application can implement a different source
order explicitly and document it. Validate every supplied source before merging;
a malformed low-priority value is an error even when another source overrides it.
Unknown fields and duplicate scalar assignments within one source are errors in
the ordinary closed-record configuration contract. File paths use explicit
FileRead capabilities; naming a file does not create access.

### 2. Entry arguments are values supplied by the launcher

Permit one entry parameter whose nominal type is `Arguments`, at any declared
label, alongside the existing capability parameters. The launcher supplies it
automatically; `--grant` applies only to capability parameters. No arguments
means an empty snapshot. Entries without this parameter retain their behavior
and reject nonempty application arguments rather than discard them.

`Arguments` retains the ordered argument bytes on the two qualified Unix targets,
excluding executable name, tool options and the forwarding separator. Its pure
operations expose lossless bytes and strict UTF-8 strings. String conversion
returns a typed failure identifying the first invalid argument, preserving the
original snapshot. Tests can construct this ordinary immutable data. The host
remains the only creator of grants.

```text
rava run program.rava -- --format json input.json
rava reference --manifest rava.toml --grant files=input -- --help
./program --manifest deployment.toml --grant files=input -- --help
```

After a source selector, `--` starts forwarding; everything after it belongs to
the application unchanged. Before a selector it retains filename-escaping
behavior. The annex defines the two-separator case and native launch behavior.
Main result rendering and exit semantics remain unchanged here; console streams,
application exit values and command-line option parsing have separate domain
contracts.

### 3. Environment access is a selected, revocable snapshot

Add opaque `EnvironmentGrant`, selected through the existing launch mapping,
with an explicit list of variable names and a total byte allowance. The host
captures only those names once per installed named grant. Repeated lookups observe
that snapshot; later process-environment changes do not alter running work.
The public operation is:

```text
environment value(named: String, using: EnvironmentGrant)
  -> Outcome<Option<String>, EnvironmentIssue> requires [Environment]
```

Absent allowed names return `perfect absent`; present empty values return
`perfect present ""`. Invalid encoding and denied access have distinct typed
reasons. Lookup checks grant lifetime before returning data. Copies share
revocation and storage. There is no enumeration, ambient fallback or mutation
operation. Provider credential resolution retains Design 30; credential bytes
remain outside Rava values. A declared provider credential name cannot also be
exposed by an environment grant in that launch manifest.

Environment values explicitly released to application code become ordinary
String values; the grant is not a general information-flow tracking mechanism.
Routine argument/configuration diagnostics retain names, positions and reason
codes, excluding argument values, environment values and credential contents.

### 4. Extend effects through explicit language revisions

Use the existing labels for their established behavior: file access, networking,
clocks, entropy, console I/O, Cells and task scheduling. Pure argument inspection
and validated configuration merging require no effect. Introduce `Environment`
for reading host-owned environment snapshots. Subprocess creation, signalling
and waiting require a separately designed `Process` effect and Process authority;
they do not acquire permission through Console, State or Task.

The eight-label bounds of `process sequentially`, `process until imperfect`,
`run tasks` and `run until imperfect` remain exact. They cannot accept callbacks
requiring Environment or Process. Callers can read selected configuration before
a batch and capture the resulting immutable values. An expanded callback surface
needs an explicit migration (Design 63); effect polymorphism is not implied.
Rules and query callbacks remain pure, including their query schedules.

### 5. Preserve authority across packages, tests and native code

Configuration records, paths, URLs and dependency installation convey data, not
grants. Hosts select or attenuate authority; libraries pass the supplied handles
through ordinary functions. Test replacements use those same function and record
interfaces. Design 59's runner may issue deterministic test grants through an explicit
host boundary; source tests cannot construct grants or turn on fake host success
through an environment variable. Design 61 native adapters enforce the same boundary.

Build scripts and generated inputs remain unavailable until Design 65 define their
separate invocation, declared inputs/outputs and host authorization. Runtime
grants are not inherited by a build, nor are build permissions embedded in an
executable. Existing compiler invocations of Clang retain their current host
authority and tool selection.

## Ownership, lifecycle and cost

The host captures bounded arguments, runtime settings and selected environment
before entry execution; all mappings and schemas are validated before acquiring
application resources. Launch failure releases every resource already acquired.
Ordinary argument snapshots are immutable transferable values; environment
handles share host lifetime and revocation. Revocation prevents future reads and
releases host-held snapshot bytes when no operation retains them. Values already
returned to the application remain ordinary owned values.

Argument capture is linear in argument count and bytes. Environment capture is
linear in explicitly selected names and retained bytes, with bounded lookup
storage. The annex fixes admission bounds and conversion costs. Copies preserve
immutable sharing and participate in normal execution-memory accounting.

## Consequences and tests

| Area | Implementation change |
| --- | --- |
| Specification/catalog and manifest validation | Add argument contracts and the environment request; record the R053 language revision and explicit source/profile migration. |
| Compiler/core and native metadata | Classify entry parameters as arguments or grants; validate nominal identity, count and effect masks; preserve labels and source spans. |
| Host/runtime/reference/codegen | One bounded launch-input model, host environment snapshots, revocation, byte preservation and matching native/reference results. |
| CLI/LSP/docs/tests | Forward application arguments, preserve filename escaping, expose new signatures and contextual launch/configuration diagnostics. |
| Design 63/Design 61/Design 59/Design 65 | Resource and callback extensions, native trust, test-host authority and separate build permissions. |

Tests cover every source/precedence combination, absence versus empty,
invalid shadowed configuration, byte-exact argument forwarding, both separator
positions, invalid UTF-8, entry/grant mismatches, snapshot stability, revocation,
credential exclusions, limits, resource cleanup and native/reference parity.
Negative tests reject forged grants, ambient library reads and callbacks exceeding
the original effect bounds. The annex gives the complete matrix and activation
dependencies. This note designs startup/configuration authority; detailed CLI
option parsers, console ownership, general secret APIs, subprocesses and build
execution follow their mapped domain contracts.
