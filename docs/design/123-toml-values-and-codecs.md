# Design 123 — TOML values and explicit codecs

Implemented as part of [Design 118](118-stdlib-after-rc3.md)'s third group, after CSV
([Design 122](122-csv-values-and-codecs.md)). [Designs 52](52-text-and-unicode-contracts.md),
[53](53-values-and-cost-contracts.md), [55](55-failure-and-evidence-contracts.md) and
[60](60-explicit-codecs.md) govern text, cost, failures and codecs. YAML and XML are separate
packages.

## Values and operations

Add `Rava.Toml` with three operations, following the CSV/Codec composition:
`parse toml(from: String)` returns `Outcome of TomlDocument because TomlIssue`;
`render toml(value: TomlDocument)` returns `Outcome of String because TomlIssue`;
`toml codec()` returns `Codecs.ValueCodec of (String, TomlDocument, TomlIssue)`.
The first two bridge kernels use codes 326 and 327 on schema 2. The codec remains
ordinary Rava. No host grant, file access or new syntax is involved.

`TomlDocument` has `fields: Dictionary of String to TomlValue`. `TomlValue` is
an ordinary recursive variant with StringValue(String), IntegerValue(Int),
FloatValue(Float64), BoolValue(Bool), TemporalValue(TomlTemporal),
ArrayValue(List of TomlValue), and TableValue(Dictionary of String to TomlValue).
The root is always a table. There is no null or implicit String conversion.

`TomlTemporal` distinguishes OffsetDateTime, LocalDateTime, LocalDate and LocalTime,
each carrying its format spelling as String. These are document literals, and
conversion to civil or timeline values is explicit. Public construction is allowed;
rendering validates the chosen temporal kind and value. Parsing publishes canonical
spellings. Local values never acquire an ambient time zone.

`TomlIssue` is Syntax(Index) or InvalidValue(TomlValueProblem). Syntax identifies
the zero-based source Unicode-scalar position. TomlValueProblem has `at`, a List
of Codecs.CodecPathSegment, and `reason`, a TomlValueIssue. Path steps are Field(String) and
Element(Index), starting at the document root. Reasons are IntegerRange and
InvalidTemporal. Render traverses tables in scalar-key order and arrays in index
order, and reports the first invalid value. Evidence names the field path without
copying the invalid value. Duplicate keys and invalid/redefined tables are syntax
failures; no entry silently replaces another. A calendar-invalid temporal accepted
by the backend grammar returns InvalidValue at its field path during parsing too.

## Format and canonical text

The profile is `rava-toml-1.0`, based on [TOML 1.0](https://toml.io/en/v1.0.0).
Use the already cached, pinned toml_edit 0.20.2 parser and toml_datetime 0.6.11.
The project already uses this parser family for manifests. Runtime admission and
public values follow this note, with the backend covered by independent fixtures.

Integers are signed 64-bit TOML values. Wider public Int values produce IntegerRange
on rendering; numeric overflow in source produces Syntax. Floats use Float64,
including infinity and NaN. Generated NaN is canonical positive quiet NaN. Finite
rendering round-trips binary64, including negative zero; integer-looking floats
include a decimal point. TOML temporal fractions retain nanoseconds and truncate
additional digits, as the format permits. Dates are validated against the Gregorian
calendar, including leap years. Offset spellings remain numeric offsets and have
no timezone identity. Leap-second spellings accepted by the format remain literals;
they do not become POSIX Instants implicitly.

Canonical rendering sorts table keys by Unicode scalar order, quotes every key
and string with TOML basic-string escaping, uses `key = value` lines at the root,
inline tables for nested tables, and bracketed arrays in preserved order. Each root
entry ends with LF. Empty documents render as empty text. Comments, whitespace,
key order, numeric base and equivalent temporal punctuation are normalized.

## Bounds and execution

Keep the existing eager-document ceilings: one MiB source/output, 16,384 logical
values (including the root), 128 container levels, and the runtime's String,
collection, numeric, managed-value and execution budgets. Each array/table obeys
its collection-entry bound independently. Exceeding a format or execution ceiling
is an execution fault. Invalid syntax and unsupported literal values remain typed
outcomes. Byte sizing and all reservation arithmetic are checked.

Before invoking the backend, charge 128 visits per source byte and reserve
512*(source bytes+1)+65,536 bytes for the parser. A constant-space lexical guard
checks combined dotted-key/container depth before the backend can allocate its
recursive tree. Its conservative upper bound counts two levels per header key
(to cover arrays of tables) and two per dotted assignment component, plus actual inline/array levels.
It refuses bounds above 256; every tree admitted at the public 128-level limit
fits this guard, while backend construction and error destruction stay bounded.
Final decoded-tree admission enforces exactly 128 container levels. Strings,
quoted keys, multiline strings, escapes and comments are skipped as lexical
units. The backend retains its additional syntax-specific recursion checks.
Backend parsing is one bounded, indivisible host call; cancellation is polled before
and after it. Subsequent validation, publication and rendering poll by node/byte
visits. Direct cost includes parser work and key ordering; managed tracing remains
separately charged under Design 53. The envelope and stack/depth limits must pass
allocation and adversarial-depth qualification before acceptance.

Rendering validates and sizes the complete tree before output emission, with
managed String admission before copying. Fallible exact vectors and counted
backend storage remain admitted throughout their lifetimes. Execution faults roll
back partial publication; borrowed input values are unchanged.

## Qualification

Use Python tomllib's independent TOML 1.0 implementation for fixed typed-tree and
malformed fixtures; retain exact Rava scalar-position and path witnesses separately.
Exercise tables/dotted keys/arrays of tables, strings/Unicode/escapes, signed integer
bounds, floating exceptional/rounding cases, four temporal kinds, leap dates,
truncation, duplicates and truncated input. Test round trips, codec composition,
exact budgets, malformed public values, cancellation and rollback through the shared
runtime and both engines. Check all bridge layouts, metadata examples and extracted
payload identities.

## Review decisions

The codec law is `parse(render(v)) = normalize(v)` for admitted values. Normalization
sorts table keys, preserves array order and every finite Float64 bit (including
negative zero), canonicalizes all NaNs to positive quiet NaN, canonicalizes temporal
punctuation and truncates fractional digits beyond nanoseconds. Known zero offsets
use `Z`; RFC3339's unknown `-00:00` offset remains `-00:00`. Date/time variants keep
their four distinct kinds. Rendering normalized values is textually idempotent.

Reject a leading BOM at scalar zero. Numeric float overflow has the same Syntax
result for both signs; explicit `inf` and `-inf` remain admitted. A lexical pass
checks overflow tokens before the old parser's asymmetric conversion can occur.
Second 60 is admitted as literal grammar, without certifying a historical leap
second. Independent exact fixtures cover second 60, fractional digits seven
through nine, and truncation beyond nine; Python covers its shared temporal subset.

The path uses Rava.Codec's existing CodecPathSegment directly. Allocation checks
cover successful and rejected trees, late syntax errors, simultaneous backend and
owned trees, and combined dotted/inline depth. The parser allocation envelope is
qualified by 146 retained measurement cases, including
actual allocator peak plus the separate parser stack. There are no dependency downloads.

The first default-stack adversarial test exposed stack exhaustion inside the pinned
parser at 126 array levels. Run only its parse/despan call on a scoped Rust thread
with an admitted eight-MiB stack and 2,048 bytes of thread bookkeeping. The caller
retains its input and meter; Runtime values and host authority never move to that
thread. Fallible thread creation reports an execution allocation fault. Join finishes
before publication. This reserves stack space explicitly instead of depending on
the reference/native caller's stack size. Cancellation is checked immediately before
backend entry and after its result, including syntax and recursion failures. Lexical
skips poll during byte traversal. The default-stack test and actual allocation
campaign qualify this boundary.

Rendering retains incremental owned-tree reservations and releases only completed
handle scratch. It does not rescan descendants at each ancestor. The one retained
storage count after parsing charges every node visit, checks arithmetic and polls
cancellation; its cost is O(nodes), including deep/wide combinations.
