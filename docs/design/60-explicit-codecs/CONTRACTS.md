# Design 60 — Exact operation and representation contract

**Status:** Part of [Design 60](../60-explicit-codecs.md), implemented in Rava 0.0.2. This
annex defines the library surface.
Mathematical `X<A,B>` means ordinary Rava `X of (A, B)`.

## 1. Carriers and existing identities

```text
ValueCodec<R,T,E> = {
  decode: Function(from: R) -> Outcome<T,E> requires [],
  encode: Function(value: T) -> Outcome<R,E> requires []
}

CodecPathSegment = Field(String) | Element(Index)
CodecContext = { path: List<CodecPathSegment> }

NodeKind = Null | Boolean | Number | String | List | Object
NodeMismatch = { expected: NodeKind, actual: NodeKind }
TreeLimitKind = Nodes | Depth | StringBytes | NumberBits
TreeLimit = { kind: TreeLimitKind, maximum: Nat, observed: Nat }
TreeLimits = {
  maximum_nodes: Nat,
  maximum_depth: Nat,
  maximum_string_bytes: Nat,
  maximum_number_bits: Nat
}
FieldIssue = Required | NullDisallowed | UnknownField
           | WrongKind(NodeMismatch)
           | DuplicateFields(DuplicateKey<String>)
           | FractionalNumber | NegativeNumber
           | LimitExceeded(TreeLimit)

FieldFailure = Failure<FieldIssue,CodecContext>
```

`FieldFailure` is a transparent alias. `Failure` is the Design 55 record,
not another wrapper. Empty path denotes the root. A field segment contains the
exact scalar key; an element segment contains a zero-based Index. Paths run from
root to leaf. A field called `a.b` is one Field segment, distinct from fields
`a` then `b`. The path has no escaping syntax and supplies no byte/source range.

The following **existing** carriers and operations retain their exact identities:

```text
DataTree = { root: DataNode }
DataNode = NullNode | BoolNode(Bool) | NumberNode(FiniteDecimal)
         | StringNode(String) | ListNode(List<DataNode>)
         | ObjectNode(Dictionary<String,DataNode>)
Codec<T> = { decode: Function(node: DataNode) -> Outcome<T,SchemaIssue> requires [] }
TreeSchema = {
  name: String, version: String,
  check: Function(tree: DataTree) -> Outcome<Unit,SchemaIssue> requires []
}
SchemaIssue = Mismatch(SchemaDiagnostic)
SchemaDiagnostic = { location: String, expected: String, actual: String }
```

Existing `decode node(as:, from:)` and `validate tree(value:, against:)` remain
Core operations. Only `validate tree` creates the existing `ValidatedTree`
certificate. New record construction cannot create `Validated<T,r>`,
`ValidatedTree`, Json, FiniteDecimal or a host grant. `FiniteDecimal.value`
already exposes the exact Number, so this design adds no numeric projection.

## 2. Operation records

All new signatures below have empty effects and no new source-level generic
constraint. Existing ownership restrictions also apply as specified below.
They are available on both supported arm64 targets and both engines. The owning
modules are explicitly imported `Rava.Codec` and `Rava.Json`, admitted through
Design 56's standard catalog. Existing Core resolution
and project modules are preserved.

Every operation evaluates arguments once in written order. Caller parameters
are the only configuration source; there is no environment access, grant,
resource close, cancellation protocol, external commit or retry. Immutable
inputs may share storage. Affine inputs/captures retain language ownership;
generic signatures confer no extra copy/equality/transfer ability. All partial
internal construction is released on an imperfect result or R011 fault. Host
execution budgets govern callback work and managed allocations separately from
declared input admission. Native bridge validation preserves the same outcome
and fault distinctions. Public labels, cases, ordering and bounds participate
in the library's compatibility rules.

`constrain codec` and `validate representation` admit T only when it contains no
affine owner, including through records, variants and collections: the former
reuses T after a check and the latter discards it. Apply the existing loss-capable generic-operation rule during specialization and core ownership
verification; do not add a copy/drop trait or infer permission from the generic
signature. Their implementation acceptance includes rejection of an affine T
specialization. The TreeSchema adapter below has the same restriction because
it discards the decoded T. Reusable codec/checker closures cannot capture Stream
owners under that same existing contract. Cell captures remain task-local, and
no pure callback may invoke their State operations. `decode value` and
`encode value` only forward their input/result; ordinary transfer restrictions
continue to govern those invocations. None of these operations closes or
silently discards a resource received through a custom callback.

### Rava.Codec — composition

| Exact signature | Meaning, failure, empty input and cost |
| --- | --- |
| `decode value<R,T,E>(from: R, using: ValueCodec<R,T,E>) -> Outcome<T,E>` | Invoke decode once with `from`; return its exact outcome. No extra validation, wrapping or failure. Constant wrapper work plus callback work/storage. Empty/absent carriers mean what this codec declares. |
| `encode value<R,T,E>(value: T, using: ValueCodec<R,T,E>) -> Outcome<R,E>` | Invoke encode once with `value`; return its exact outcome. Same cost/absence rules. |
| `compose codecs<R,M,T,E>(first: ValueCodec<R,M,E>, second: ValueCodec<M,T,E>) -> ValueCodec<R,T,E>` | Construct pure closures. Decode calls first then second; encode calls second then first. Stop on the first imperfect outcome; preserve E exactly. Creation is constant closure work; calls sum invoked callback costs and retain the intermediate until consumed. Both codecs must use the same E; an explicit typed mapping reconciles different families. |
| `constrain codec<R,T,E>(using: ValueCodec<R,T,E>, checking: Function(value: T) -> Outcome<Unit,E> requires []) -> ValueCodec<R,T,E>` | Decode then check; encode checks before calling encode. Check runs exactly once on each direction that reaches it. Imperfect checks propagate E and suppress subsequent work. Creation is constant; call cost sums invoked operations. This does not manufacture a Validated type. |
| `validate representation<R,T,E>(value: R, using: ValueCodec<R,T,E>) -> Outcome<Unit,E>` | Decode once. Perfect becomes perfect Unit; imperfect preserves E. Allocation/validation cost equals decoding, including construction of T; T becomes unreachable after success except for storage shared elsewhere. No implicit cache, certificate or second decode. |

Each public codec documents a profile name and version, admitted domain values,
wire shape, any normalization and the equality relation used by its laws.
These are authored operation documentation, not a runtime registry or nominal
type identity. A TreeSchema adapter supplies its existing `name` and `version`
explicitly. Design 59 records these declarations and examples alongside checked
signatures; Design 62 owns package identity.

### Rava.Codec — typed tree fields

| Exact signature | Meaning and failure ordering |
| --- | --- |
| `record fields(from: DataNode, allowing: List<String>) -> Outcome<Dictionary<String,DataNode>,FieldFailure>` | Check allowed names for duplicates in list order first, using checked-dictionary equality semantics; return DuplicateFields at the repeated name. Then require ObjectNode (null gives NullDisallowed; another kind gives WrongKind(Object,actual)). Visit object keys in scalar order and reject the first undeclared name as UnknownField. Perfect returns all original associations. Empty allow-list admits only an empty object. |
| `required field(named: String, in: Dictionary<String,DataNode>) -> Outcome<DataNode,FieldFailure>` | Exact key lookup. Missing gives Required at Field(name); present returns the unchanged node, including NullNode. Empty key is valid. Optional lookup uses existing `extract value for key from dictionary`, whose result is Option<DataNode>. |
| `decode string(from: DataNode) -> Outcome<String,FieldFailure>` | StringNode returns exact scalars, including empty/NUL/noncharacters. NullNode gives NullDisallowed; any other node gives WrongKind(String,actual). No normalization, coercion or Text conversion. |
| `decode boolean(from: DataNode) -> Outcome<Bool,FieldFailure>` | BoolNode returns its Bool; null gives NullDisallowed; other kinds give WrongKind(Boolean,actual). False is perfect false. |
| `decode number(from: DataNode) -> Outcome<Number,FieldFailure>` | NumberNode returns FiniteDecimal.value exactly; null gives NullDisallowed; other kinds give WrongKind(Number,actual). |
| `decode integer(from: DataNode) -> Outcome<Int,FieldFailure>` | Apply number kind checks, then require reduced denominator one. FractionalNumber otherwise; arbitrarily large integral values remain exact within execution budgets. |
| `decode natural(from: DataNode) -> Outcome<Nat,FieldFailure>` | Apply integer checks, then reject values below zero as NegativeNumber. Zero succeeds. Thus a negative fraction reports FractionalNumber first. |
| `at codec field<E>(named: String, failure: Failure<E,CodecContext>) -> Failure<E,CodecContext>` | Prefix Field(name) to the existing path, keeping the exact reason. Does not change a nested reason's own context. |
| `at codec element<E>(at: Index, failure: Failure<E,CodecContext>) -> Failure<E,CodecContext>` | Prefix Element(index) in the same way. The caller supplies the actual index; the helper observes no collection. |
| `check tree limits(value: DataTree, within: TreeLimits) -> Outcome<Unit,FieldFailure>` | Deterministic preorder admission described below. Perfect Unit means the supplied immutable tree fits these four bounds. No callback executes. A limit failure carries the first exceeded bound and current typed path. |

Field helpers produce root-relative paths. Scalar decoders start with an empty
path; the record/list decoder prefixes their failure with the actual field/index
exactly once. `required field` already supplies its field segment, so callers
propagate that failure unchanged. `record fields` supplies the offending field
for UnknownField and DuplicateFields, and root for a kind failure.

Cost parameters are `n` object fields, `s` allowed names, `E` scalar equality
cost, `C` scalar ordering cost and `b` numeric bit length. Existing dictionary
lookup takes up to `n` equality comparisons and linear temporary storage.
Allowed-name duplicate detection may take `O(s² E)`; checking all object names
may take `O(nsE)` plus `O(n log n C)` sorting and linear scratch. Decode of a
record with `s` independent lookups can take `O(nsE)`. This design promises no
constant-time hash access. Scalar kind selection and String/Number sharing have
constant wrapper work; integer/natural conversion costs `O(b)` storage/work
apart from existing normalized-number accounting. Path prefix allocates one
spine node and shares the tail. Limits traversal is described in section 5.

Int/Nat field decoding requires exact denominator/sign inspection and checked
construction of the corresponding numeric type. Existing FiniteDecimal.value
already supplies Number; it is unchanged. Where ordinary Rava cannot express
the remaining exact conversion, a narrow compiler-matched library bridge supplies
that mechanism with these same semantics and costs. This adds no approximation,
rounding policy or general numeric reflection operation.

### Rava.Json — checked bridge

| Exact signature | Meaning, failure and cost |
| --- | --- |
| `json tree(from: Json) -> DataTree` | Return the public DataNode values of the validated document. Public dictionary semantics are unordered. Eager validation/traversal is linear in logical nodes plus string/numeric data examined; descendants may share immutable storage. Small selected descendants can retain shared input; extraction does not promise to copy a subtree. |
| `make json(from: DataTree) -> Json` | Build a checked Json by recursively ordering object keys by exact scalar sequence and preserving list order. No Outcome reason exists for a valid typed DataTree: its strings, FiniteDecimals and unique-key dictionaries are representable JSON value kinds. Depth/node/number-spelling/render limits and allocation exhaustion remain current R011 faults. Validate before publication; release partial allocations on failure. Cost is linear traversal plus the sum of `O(k log k C)` per k-field object, output storage and bounded sort scratch. |

Both bridge boundaries verify the actual runtime shape before exposing/publishing
values. Invalid native representation is an execution fault; it cannot become
a user-constructible Json root or a declared schema mismatch. No parse/render
text buffering is part of either bridge. They may share validated descendants,
while the canonical object order of newly built Json remains observable.

For `original = parse json("{\"z\":2,\"a\":1}")` after handling its Outcome,
`render json(original)` is `{"z":2,"a":1}`. After
`make json(json tree(original))`, ordinary rendering is `{"a":1,"z":2}`.
The two Json values compare equal, and both canonical renderings agree. String
escape spelling, insignificant whitespace and number spelling were already
discarded by parsing; exact numeric value is retained.

## 3. Record, list, variant and numeric profiles

The default closed-record profile first runs `record fields`. After that, the
decoder invokes field decoders in a fixed documented declaration order, stopping
at the first failure; no other field decoder runs afterward. Structural unknown
fields therefore precede required/domain field validation. Lists decode from
left to right and stop at the first imperfect item. A completed prefix is not
returned as a perfect record/list. Applications needing all field failures
author a separately named collection operation with explicit bounds.

| Representation | Optional nullable field result |
| --- | --- |
| Field absent | `perfect absent` |
| Field present as NullNode | `perfect (present absent)` |
| Field present with a valid value | `perfect (present (present value))` |
| Field present with invalid kind/value | `imperfect typed_reason` |

An optional nonnullable field maps only absence to absent; present null fails.
Required nullable fields accept null and reject absence. Defaulted decoding
maps absence to the declared default and encoding emits that value; this is
normalization and cannot satisfy representation identity on an absent input.
Invalid present values never trigger defaults. Dictionaries encoded from an
entry list use `checked dictionary` before `ObjectNode`; its DuplicateKey is
wrapped without inventing a previous value. A Dictionary that has already
applied last-value literal semantics cannot recover overwritten duplicate data.
Wire JSON duplicates are rejected during `parse json`, before any tree exists.

The default variant profile is a closed object with exactly `case: String` and
`value: DataNode`. Authors list exact public tags, for example `"Active"` with a
record payload and `"Disabled"` with NullNode. Unknown tags fail in the domain's
typed variant; a known nullary tag with nonnull payload fails. Tags need not
match private Rava constructor spellings. Visibility is enforced while compiling
the ordinary decoding/encoding functions. Adding/removing tags or changing a
payload changes that profile's data contract.

NumberNode already contains an exact finite decimal. Integral `1`, `1.0` and
`1e0` decode to the same Int; negative zero decodes to zero. Large integers remain
exact. Nonintegral input never rounds to Int/Nat. Encoding Number calls existing
`finite decimal(value:)`; `1/3` returns its existing NonTerminatingNumber unless
the author supplies a separately named rational-object/string profile. Finite
decimal numeric expansion and exact arithmetic retain bit-sensitive costs.
Float64/NaN/infinity have no implicit codec. Encoding Text requires an explicit
tree codec retaining metadata, or an explicitly lossy plain-text operation.
String equality/order and key matching use exact scalars without normalization.

## 4. Typed validation, legacy adaptation and laws

An application can declare `AccountIssue = Field(FieldFailure) |
Policy(Failure<AccountPolicyIssue,CodecContext>) | Json(JsonIssue)`. This is an
example domain union, not a new standard type. Every conversion explicitly
matches the lower Outcome and constructs its declared cause. A parse failure
stays JsonIssue; a successfully decoded field may still fail domain policy.
`?` applies only after situation types agree. A codec returning
`Outcome<Account,E>` never implies an Assessment or a rule-issued Validated.

Legacy adapter algorithms use existing constructs:

1. Bind a new `decode(node: DataNode)` function that calls the ValueCodec decoder
   with `from: node`, retaining perfect values and mapping imperfect E through an
   explicitly supplied `Function(reason: E) -> SchemaIssue requires []`.
2. Construct `Core.Codec { decode: adapter }` in ordinary source. The mapping can
   lose rich typed context because SchemaIssue's existing payload is fixed;
   callers choose this adapter explicitly and document their safe projection.
3. Bind `check(tree: DataTree)` to invoke that Core.Codec on `tree.root`, return
   perfect Unit on success and retain the exact SchemaIssue on failure. Construct
   `TreeSchema { name: ..., version: ..., check: checker }`. Call `validate tree`
   to obtain the existing certificate. Replacing the underlying tree requires
   revalidation exactly as today.
4. To adapt an existing Core.Codec into ValueCodec, wrap its node-labelled decoder
   with a from-labelled function and supply an explicit encoder returning
   `Outcome<DataNode,SchemaIssue>`. Decoding alone cannot infer encoding.

Law obligations apply to declared admitted values and successful operations:

- Domain round trip: `decode(encode(v)) = perfect(v)` for every encodable admitted
  `v`, using the author's stated observation relation for types without equality.
- Representation normalization: `encode(decode(r)) = perfect(N(r))` for every
  decodable `r`; specify N, and require `N(N(r)) = N(r)`. Strict codecs use identity
  under representation equality. Closed JSON codecs preserve Json equality;
  canonical key order does not alter that equality.
- Closure: a successful decode yields an encodable admitted value. If a custom
  codec intentionally has a wider decode domain, document it as a one-way
  conversion and do not qualify it as reversible.
- Composition: codec one encodes every Middle value emitted by codec two; inverse
  laws compose only with that domain compatibility. An incompatible pair can
  still be constructed and returns its declared failure when reached.
- Schema checking: validation and decoding agree because validation invokes that
  exact decoder. No independent schema description drifts from it.

The compiler checks types, effects and visibility. Ordinary callback records
can violate these laws or diverge, so conformance is the author's responsibility.
The library never treats a freely constructed codec or profile string as proof.

## 5. Admission, faults and disclosure

`TreeLimits` is caller-supplied and has no ambient/default values. All four fields
accept zero. Traverse root-first, then list order and scalar-key object order.
At each node check: node count, depth, aggregate raw UTF-8 bytes, then number
bits. Root depth is zero and root counts as one node. Empty list/object has no
child; maximum_nodes zero rejects every tree. Object key bytes are charged as part of the associated child's StringBytes
stage, after that child's node count and depth checks, so a key-byte failure
points at that Field. Charge the key first, then that child's StringNode content
if any, reporting the first byte-bound violation. StringNode charges its entire String. Other node tags add zero string
bytes. Bytes are unescaped UTF-8; limits do not estimate serialized escapes.

NumberBits limits each number's normalized numerator magnitude bits plus positive
denominator bits. Zero numerator has zero bits and denominator one has one bit.
Sign consumes no numeric bit. `observed` is the exact count at the first checked
boundary, which may exceed maximum by more than one; it never implies traversal
of the remaining suffix. A number-bit failure records that number's bits.

Traversal visits at most the failing prefix or the complete input; work is
linear in visited nodes and examined string/numeric storage, plus per-object
key sorting. Sorting scratch is linear in that object's fields. The host budget
can fail before a typed lower limit is reached, including during sorting. When
multiple limits fail at a node, the fixed check order chooses the reason. The
operation shares immutable input and keeps only traversal/sort scratch and the
returned failure path. It does not reserve future encoder/callback execution.

Check limits after parsing and before domain decoding, and before publishing
encoded trees through the Json bridge when an application needs lower bounds.
Already-parsed input has incurred parser work; byte admission belongs before
parse to the acquisition caller. A user encoder may allocate before its output
can be checked. The JSON format retains hard ceilings of 1 MiB input/rendered output,
128 nested containers, 16,384 nodes, 4,096-character numeric spellings and absolute
decimal exponent 4,096, plus current managed/native scratch budgets. These hard
format/execution limits remain faults rather than FieldIssue variants.

FieldFailure's explicit projector preserves reason/case, operation identity when
supplied, safe NodeKind values, path segment kinds, Index values and limit counts.
Field String contents, DuplicateKey.key, arbitrary runtime profile names, input
values and domain payloads are protected by default. An author can register
static schema field names for disclosure through its typed projector; membership
in a freely supplied allow-list does not make a name trusted. Missing exact
source origins remain absent. All sinks apply Design 55's 64-fact/128-edge/eight-
level/32-KiB bounds and preserve the root reason when evidence is omitted.

## 6. Test cases

| ID | Required result |
| --- | --- |
| C01 composition | Decoder order first/second; encoder second/first; stop after first failure; typed E unchanged; no hidden predicate rerun. |
| C02 validation | Constrain checks once after decode/before encode; failures prevent following work; validation returns Unit and drops only successful T. |
| C03 legacy | Existing narrative-codec and narrative-tree-validation examples keep results; Core.Codec arity/labels/SchemaIssue and certificates stay compatible; explicit adapters work. |
| C04 bridge | Nested JSON equality, exact big decimals, arrays and Unicode survive both bridges; reconstruction scalar-sorts keys; existing literal rendering keeps insertion order. |
| C05 private boundaries | Source/core/native rejection of forged Json/FiniteDecimal/ValidatedTree; private records/variants encode only through owner-exported callbacks; copied standard names confer no privilege. |
| C06 presence | All four optional-nullable states, required nullable, absent default, invalid supplied default candidate, empty/zero/false and empty object/list. |
| C07 fields | Allowed-name duplicate before kind checks, parser duplicate before decode, escaped-key duplicates, checked dynamic field construction, scalar-first unknown field, declared-order field failure, indexed first list failure. |
| C08 numbers/text | `1/3`, huge integer, fraction-to-integer rejection, negative Nat, numeric zero, decomposed strings, NUL, unpaired escape rejection at parser, explicit Text and Float64 policies. |
| C09 variants/laws | Public tag/private constructor mapping, unknown tag, wrong/nullary payload, decode/encode laws and normalization idempotence, incompatible composition failure. |
| C10 configuration | Validate malformed low-priority sources before merge; missing source members allowed in patch; closed merged record required checks; no codec-acquired grants. |
| C11 database adaptation | Local Row carrier with exact Int/Bytes/null maps through shared domain validation without Json; duplicate column policy and driver-specific values remain explicit database-design obligations. |
| C12 limits/faults | All four zero/exact/one-over bounds, nested/shared subtrees counted by occurrence, deterministic multiple-limit precedence, escaping expansion, hard format faults and unchanged inputs/cleanup. |
| C13 evidence | A key containing a secret/control sequence is hidden in every sink; static approved field names project safely; typed path never masquerades as original-source coordinates; bounded omissions retain reason. |
| C14 cost/delivery | Native/reference parity; node/key/numeric work and scratch measured over doubling sizes, qualified target installation and full repository gate at implementation. |

Declared profile/version, costs, schema/codec law and safe projector fields become
the operation's Design 59 metadata inputs.
