# Design 60 — Explicit codecs

**Status:** Implemented in Rava 0.0.2 (`Rava.Codec` and `Rava.Json`). It builds on
Designs [52](52-text-and-unicode-contracts.md),
[54](54-configuration-and-authority.md) and
[55](55-failure-and-evidence-contracts.md); the modules are delivered as Design
[56](56-bundled-standard-library.md) bundled modules.

## Problem and existing authority

Applications need to turn external data into their own records and variants,
validate domain invariants, and encode those values without exposing private
representation. The existing `Core.Codec<T>` decodes `DataNode` and fixes its
reason to `SchemaIssue`; it supplies neither encoding nor an arbitrary row
carrier. JSON has checked parsing and rendering but keeps its root private.

Retain [R013–R015, R025–R028, R045–R046, R049 and R059](../spec/v0.1/SPECIFICATION.md)
and the [library contracts](../spec/v0.1/LIBRARY.md). In particular, keep
`Codec<T>`, `TreeSchema`, `ValidatedTree`, `SchemaIssue`, `FiniteDecimal.value`
and all existing operations unchanged.

## Decisions and shape

### 1. Compose explicit functions using the existing type system

Add `Rava.Codec.ValueCodec<R,T,E>`, an ordinary record:

```rava
type ValueCodec with any Representation, Value, Reason has
  decode of Function(from of Representation) ret (Outcome of Value because Reason) requires []
  and encode of Function(value of Value) ret (Outcome of Representation because Reason) requires []
```

The caller supplies both functions. `decode value(from:, using:)` and
`encode value(value:, using:)` invoke the corresponding function exactly once.
`compose codecs(first:, second:)` composes decoders forwards and encoders
backwards, stopping on the first imperfect result with its exact reason.
`constrain codec(using:, checking:)` checks a decoded value and checks before
encoding. `validate representation(value:, using:)` runs decoding and discards
only a perfect value. Exact signatures are in the
[contract annex](60-explicit-codecs/CONTRACTS.md).

The codec itself certifies no law. Its author documents admitted values,
representation profile and version, and supplies round-trip tests. For every
admitted value `v`, `decode(encode(v))` succeeds with the same value. Successful
decoding followed by encoding preserves the representation's documented
equivalence: exact JSON values, possibly reordered object keys. A codec that
rounds, inserts defaults or discards fields must declare that normalization and
its narrower law explicitly. Pure callbacks can still exhaust execution budgets.

### 2. Reuse tree schemas and add only the JSON bridge

Keep `DataNode` as the existing JSON-shaped value carrier. Add two operations
in `Rava.Json`: `json tree(from: Json) -> DataTree` and
`make json(from: DataTree) -> Json`. They cross Json's checked private boundary;
ordinary root construction/projection remains forbidden. Both preserve exact
values. `make json` orders every object's keys by scalar sequence, because
Dictionary's public semantics are unordered. The original Json retains its own
insertion-order rendering. No serialization/parser round trip is used internally.

Legacy integration is explicit ordinary code: adapt `decode(from:)` to
`Core.Codec.decode(node:)`, and provide a `TreeSchema.check(tree:)` that invokes
the decoder. `validate tree` remains the creator of `ValidatedTree`. Mapping a
richer reason into the closed `SchemaIssue` requires an explicit mapper; callers
needing the complete typed reason use `validate representation` or decoding.
There is no second schema certificate or schema language.

### 3. Make field policy and failures observable

Closed records reject unknown fields; declared fields are read and validated in
the codec author's written order. Missing required fields fail. Optional fields
use `Option<DataNode>`; a present `NullNode` remains present. A nullable field
uses an explicitly authored `Option<T>` codec, so an optional nullable field uses
`Option<Option<T>>`. Defaults apply only where the codec declares missing-field
normalization. Empty strings, zero and false are ordinary present values.

The annex defines `FieldIssue`, typed field/index paths and
`Failure<FieldIssue,CodecContext>`. Domain validation keeps its own typed reason,
normally under a domain variant alongside field failures. Malformed JSON and
duplicate wire keys stay `JsonIssue` from parsing; structural decoding begins
only after a perfect parse. A declared imperfect result, a missing field and
JSON null cannot substitute for one another.

Dictionary construction from a list of fields uses existing `checked dictionary`
before duplicates disappear. Variant profiles explicitly select public tag
strings and payload codecs. Their default envelope is exactly `case` and
`value`; even a nullary case carries `value: null`. A decoder defined in a type's
owning module can call its private constructor and export the codec deliberately.
Outside code gains only the public encoded representation. Grants, secrets,
functions, Cells and resource handles acquire no general encoding operation.

### 4. Keep domain adaptation and authority explicit

Configuration acquisition and precedence remain Design 54 operations. Validate
every supplied source, including overridden values, before merging; then decode
the merged record with required/default policies. A configuration patch uses a
distinct codec with optional members while retaining unknown-field rejection.

A database design selects its own row and parameter carriers. A
`ValueCodec<Row,Account,RowIssue>` can reuse Account validation and scalar
conversions; rows need not become Json or DataNode. Driver decimal, binary,
timestamp, null and duplicate-column semantics belong to that adaptation.
Connections, queries, transactions, grants and settlement remain with Designs 63
and 61 and the database design.

## Ownership, lifecycle, cost and disclosure

All operations here are pure. Inputs originate in caller values or previously
authorized acquisition. Values and captured functions retain ordinary immutable
sharing, affinity and task-transfer rules. No import reads configuration or
creates resources. Failed decoding returns no partially constructed record;
non-affine input remains available; affine values follow the checked callback's
transfer/borrow contract. Changing a codec creates a new value, leaving
existing captures intact. Persisted representation changes require a new named
profile version and an explicit migration policy.

JSON/tree conversion is eager and accounts for traversal, numeric work, retained
input and output storage. The bridge retains the JSON format's hard limits and R011 execution faults. The optional `check tree limits` operation supplies lower,
caller-chosen admission bounds with typed limit failures. It bounds tree data,
not arbitrary callback work. Equality scans and repeated field lookup keep their actual costs; the annex
specifies their worst cases.

Default diagnostics disclose operation/type/case identities, node kinds, indices
and bounded counts. Field names, values, schema names supplied at runtime and
domain payloads are protected unless their typed projector registers a safe
field. A typed path is not a source span. Projectors use Design 55's shared model
and limits; they neither serialize the failed value nor rerun validation.

## Consequences and deliberately separate work

| Area | Change |
| --- | --- |
| `Rava.Codec` | Ordinary ValueCodec composition, field/path helpers, bounded tree admission, exact Int/Nat field decoding, operation records and examples. |
| `Rava.Json`, checked runtime boundary | Two value-preserving Json/tree bridge operations, canonical object ordering, both engines. |
| Library reference, catalog, Design 56 delivery | Exact new exports/imports; retain Core.Codec and tree schema identities. |
| Design 59 metadata | Signatures, profile documentation, typed projectors, source-linked examples and conformance cases. |
| Database and configuration designs | Consume codec/validation contracts while owning their respective carrier and source policies. |

Reflection/derivation and new traits are separate language decisions. Streaming
and I/O need Design 63; alternate formats need their own format profiles. Database drivers and
network runtimes need their existing domain designs. This cut adds no implicit
Text flattening, approximate-number encoding or externally operated service.

## Tests

The test matrix covers typed callback composition; preservation
of legacy codec/schema behavior; null/missing/empty distinctions; first-error
ordering; duplicate/unknown fields; private records and tagged variants; exact
numbers and scalar strings; reversible laws; configuration and row composition;
limits, cleanup, redaction and native/reference equality. Profile-specific
normalization remains a codec author's explicit decision.
