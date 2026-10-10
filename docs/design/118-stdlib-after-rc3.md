# Design 118 — Standard-library evolution after 0.0.2-rc-3

## Status and starting point

Implemented after Rava 0.0.2-rc-3 on macOS arm64. This note records the order in which the
bundled library grew after that release and the decisions taken while implementing it:
`Rava.List`, `Rava.Mathematics`, `Rava.Statistics`, `Rava.Binary`, `Rava.Pattern`, `Rava.Url`,
`Rava.Http`, the CSV and TOML codecs, `Rava.Files`, `Rava.Console` and `Rava.Time`. It leaves the
operation contracts of Designs 70, 71, 73, 74, 100 and 101 in place except where it says so.

At 0.0.2-rc-3 the catalog contained twelve modules:

| Area | Released modules and foundations |
| --- | --- |
| Text and data | `Rava.String` (45 operations), `Rava.Bytes` (11), `Rava.Text` (2), `Rava.Codec`, `Rava.Json` |
| Application inputs and failures | `Rava.Arguments`, `Rava.Environment`, `Rava.Failure` |
| Resources and work | `Rava.IO`, `Rava.Work` |
| Randomness and security | `Rava.Random`, `Rava.Security` |

Core additionally supplies immutable List, Set and Dictionary values, queries,
exact arithmetic, typed outcomes, time values, file operations, tasks and native
document facilities. Module count alone therefore understates the available library.
[Design 117](117-nat-arithmetic-and-nested-patterns.md) delivered Nat addition,
multiplication, `as integer` and nested patterns, and [Design 72](72-string-and-bytes-completion.md)
the String, Bytes and Text completion.

## Implementation sequence

| Order | Increment | Purpose and readiness |
| --- | --- | --- |
| 1 | `Rava.List` | Efficient construction and reusable traversal. [Design 70](70-collections-and-algorithms.md) specifies fifteen operations; its compiler-bridge readiness is reconciled with rc-3 below. |
| 2 | Mathematics, then statistics | Integer quotient/remainder, rounding and numeric functions, then list statistics. [Design 71](71-mathematics-and-statistics.md) supplies the operations; exact/approximate distinctions are retained and assumptions superseded by Design 117 removed. Statistics uses List. |
| 3 | Binary encodings | Hex/base64 and explicit binary widths, signedness and byte order ([Design 119](119-binary-encodings.md)), built on Bytes and IO. |
| 4 | Patterns, URLs and formats | Bounded patterns ([Design 73](73-bounded-patterns.md), reconciled by [Design 120](120-pattern-runtime-reconciliation.md)), URLs and protocol values ([Design 74](74-urls-and-protocol-values.md), reconciled by [Design 121](121-url-and-http-runtime-reconciliation.md)), and CSV and TOML ([Designs 122](122-csv-values-and-codecs.md) and [123](123-toml-values-and-codecs.md)). |
| 5 | Files, console and time | Filesystem operations ([Design 101](101-paths-and-filesystem-operations.md), implemented by [Design 124](124-filesystem-implementation.md)), console and exit status ([Design 125](125-console-and-exit-implementation.md)), and clocks and calendars ([Design 100](100-clocks-calendars-and-timers.md), implemented by [Design 126](126-clocks-calendars-implementation.md)). |

This is a priority order for the library work, rather than a dependency between every row.
HTTP clients, databases, compression and other official packages keep their own designs.
Vector, Queue, PriorityQueue and Bitset remain later collection increments with their own costs
and acceptance.

## First increment

Deliver `Rava.List` with Design 70's fifteen operations:

- Construction and order: `prepend`, `reverse`, `flatten`, `integers`.
- Selection: `first items`, `items after first`, `first item`, `last item`,
  `first matching`, `first index`.
- Composition: `paired items`, `separated pairs`, `chunks`.
- Accumulation: `accumulate`, `accumulated states`.

Keep the operation signatures, absence/failure rules and ownership matrix in
[Design 70's annex](70-collections-and-algorithms/OPERATIONS.md), except as decision 2 below
amends them. Inputs originate
in caller-owned values; operations return immutable values and preserve declared
sharing or ownership transfer. They use no host authority and have no resource
handle to close themselves. Affine elements follow each operation's individual
contract; discarding or duplicating them must be diagnosed at the public call.
Option represents absence; the declared shape failures remain typed outcomes.
Callbacks retain the declared evaluation order and effect restrictions.

Thirteen operations are ordinary Rava. `prepend` and `reverse` use the compiler
bridge to meet the stated constant construction and linear reversal costs. Use
rc-3's Nat arithmetic/conversion where the old example implementations worked
around their absence. Preserve query and quantifier semantics and the existing
Core operations.

The readiness question was which parts of
[Design 75](75-shared-foundations-of-the-bundled-library.md)'s generic and compiler-lowered
entries remain necessary after the schema-2 generic IO work: the representation and migration,
allocation from the live code table, and preservation of every released operation and its
ownership rules. Decision 1 below answers it for List alone.

## Implementation boundary and acceptance

Affected areas are the List module/catalog, bridge descriptions and admission,
compiler lowering, source documentation, editor discovery, release payload and
focused qualification fixtures. Runtime changes are limited to what the two
constructors actually require; their existing representations remain authoritative.
No new syntax, implicit conversion, public hash profile or network service is in
this increment.

Acceptance covers every operation on empty and non-empty values, shape failures,
written callback order, generic instantiations and the affine-element matrix.
Check that prepend shares its tail and reversal meets the stated allocation bound;
exercise size/budget failures and long inputs without recursive stack growth.
Composition examples should build a list, pair inputs, process chunks and compute
a custom accumulated result through both reference and native execution.

Measurements are recorded from the qualification run. Implementation completion and a new
release candidate are separate checkpoints.

## Implementation decisions

1. **List uses the current schema-2 bridge.** Its generic signatures are already
   supported by the IO/Work implementation. Add codes 236 (prepend) and 237
   (reverse) in the closed, pinned table. They are compiler-only identities:
   normalization builds a list cell or invokes the existing iterative reversal
   helper, and Core refuses either code as a runtime collection instruction. The
   compiler fingerprint covers that lowering. This supersedes Design 70/75's
   proposed schema-3 requirement for these two operations only. New opaque
   collection carriers retain their separate readiness decision.
2. **List ownership and cost corrections.** `chunks` requires
   shareable elements: its zero-size failure returns no input, so admitting owners
   would lose them. `accumulated states` requires shareable elements and state; a
   pure callback cannot close an owned stream or put it in reusable state. This
   supersedes those two affine acceptance rows of Design 70. `accumulate` retains
   ownership-threading state. `flatten` takes O(m + k) work for m outer lists and
   k inner elements; its earlier O(k) bound omitted empty inner lists.

3. **Preserve private nominal types in executable metadata.** Public export
   metadata continues to hide private declarations. Runtime type forms describe
   the actual ordinary record layout, including private generic List helpers.
   The initial chunking test exposed a mismatch between these two uses.
4. **Settle ownership summaries before rejecting a caller.** Core infers callees'
   borrowed parameters to a fixed point before its strict final check. A caller
   whose provisional summary fails can be revisited after its callee is known.
   Every function still passes the original strict ownership check at the fixed
   point. The affine flatten test exercises a caller preceding its helper.

5. **Large traversals and scope tracing.** A first 10,000-item
   reference probe spent minutes in repeated scope tracing. Routine stack/budget
   regression uses 1,024 items, exceeding the default recursive frame allowance;
   the larger probe remains separate performance evidence to resolve. The List
   algorithms' element visits and allocations are linear; current runtime scope
   tracing adds repeated scans of retained immutable state. Design 53 section 3 explicitly separates managed tracing and rendering from
   operation-level costs. Changing the collector affects every existing budget and
   resource lifecycle, so it is its own increment:
   [Design 127](127-immutable-scope-renewal.md).

## Mathematics and statistics reconciliation

The next increment retains Design 71's 42 Mathematics operations and twelve
Statistics operations. `natural sum` and `natural product` use the Nat operators
already delivered by Design 117, so they are ordinary Rava bodies. Remove the
old check package's counting stand-ins for `as integer`; the Core conversion
provides the lossless operation directly.

Allocate Mathematics' remaining 33 kernels at 238–270 and Statistics' eight
kernels at 271–278, in Design 71's table order. These are runtime kernels behind
the current schema-2 bridge. Existing codes, including List's compiler-only
236/237, retain their identities. Mathematics has no module dependency;
Statistics admits Mathematics and List. Exact statistics remain Rava definitions.

The cached `libm` 0.2.16 archive is 164,243 bytes with SHA-256
`b6d2cec3eae94f9f509c767b45932f1ada8350c4bdb85af2fcab4a3c14807981`.
The cached `num-integer` 0.1.47 archive is 23,502 bytes with SHA-256
`7ce2d95d4b3734dc35aa2f45e1aa22cd416814592a4f9d9205e11affd5b8e10b`.
Both match Design 71. Add direct pinned dependencies and manifest rows using
those local archives; this increment needs no dependency download.

Preserve the three explicit integer division policies, exact rational rounding,
bit-budget checks before oversized powers, total IEEE Float64 arithmetic and
typed non-finite conversion failures. Approximate statistics use the specified
compensation, stable ordering and exact rational interpolation before their final
binary64 rounding. The numerical oracle and native/reference comparisons qualify
macOS arm64 in this task; additional platform evidence remains separate.

### Numeric decisions

A review of Design 71 found contradictions in the older numerical and
cost statements. Resolve them as follows, before writing the kernels:

- Approximate summation, average and variance retain the specified IEEE sequence.
  Error bounds assume finite intermediate results and exclude underflow; `[MAX,
  MAX]` averages to infinity and the population variance of `[-2^-538, 2^-538]`
  underflows to zero. Standard deviation rounds the square root of the computed
  variance. Exact statistics remain available when those distinctions matter.
- Invalid quantile points precede empty input and NaN scanning. Empty reductions
  and sample variance/deviation with one element return absence, including a
  singleton NaN. Other reductions propagate NaN. Numeric kernels canonicalize
  generated NaN to positive quiet NaN `0x7ff8000000000000`; negate and absolute
  preserve the payload and apply only their explicit sign operation.
- The numerical oracle must certify rounding with error intervals and refine
  unresolved cases. Correctly rounded sqrt/cbrt require equality; the other
  thirteen functions use a maximum one-ulp error. Native/reference
  results require bit equality separately. Fixed decimal precision alone cannot
  certify every midpoint or full-range argument reduction.
- Exact Float64 conversion may require 1,024 numerator bits or 1,075 denominator
  bits. Interpolation may require more, including 1,076 for the midpoint between
  zero and the least subnormal. Enforce numeric and temporary-memory budgets on
  those intermediates, before returning a value.
- Sort the existing element handles with the runtime's fallible stable merge
  sort and its admitted handle scratch. Read Float64 values through those
  handles; there is no third float vector or hidden standard-library sort buffer.
  Reserve rational work space separately according to operand bit lengths.
- Numeric loops poll cancellation between Euclidean, Newton and power steps;
  sorting and reductions poll between comparisons/elements. Polling itself adds
  no instruction tick. A single backend big-integer arithmetic primitive remains
  indivisible. Fixed constructor ticks describe allocations, not cancellation
  responsiveness or elapsed time.
- Exact-operation costs include input and peak intermediate bit lengths, copying
  returned integers and the actual rational comparison/normalization algorithms.
  Number power publishes its already reduced coprime pair through an internal
  trusted path; general public number allocation continues normalizing inputs.
  LCM checks multiplication work first and publication bits second, after dividing
  by the gcd. Complete-program costs also include managed tracing and rendering.

Use the MPFR 4.2.2 library for fixture generation through a
small Python ctypes adapter. Directed lower/upper evaluations at increasing
precision certify the rounding interval, including full-range argument reduction;
refuse unresolved intervals. This replaces the proposed, unimplemented decimal
series oracle. MPFR is a local qualification tool only: the runtime and release
continue using pinned libm, with no MPFR dependency or download. Record the local
oracle identity and generated fixture hash. Run the large numerical matrix once
against the shared runtime kernel; run public API composition and exceptional
cases through both reference and native execution. Both engines dispatch to that
same qualified kernel, avoiding duplicate large campaigns with identical inputs.

The retained 301,188-case MPFR fixture found that libm 0.2.16 `atan2` exceeds
one ulp: `atan2(0x400921fb54442d18, -1)` differs by about 1.03477 ulp. Keep the
acceptance threshold. Replace only this finite two-argument calculation with
compensated two-component arithmetic: reduce the positive ratio to [0, 1],
reduce above tan(pi/8) with `(r-1)/(r+1)`, sum the alternating atan series in
that interval, then reconstruct the quadrant with a two-component pi constant.
Fifty terms leave a remainder below 2^-130; binary64 compensation retains about
106 significand bits before the final rounding. Exceptional arguments keep
libm's C99 handling. The full retained fixture qualifies the resulting error.

The atan2 review also requires exact common power-of-two normalization before
recovering the division residual. This preserves the compensated calculation for
small subnormal coordinates such as `(18*2^-1074,35*2^-1074)`. Ratios below
`2^-500` retain libm's division/quadrant path: the omitted cubic term is below
`2^-1000` relative to the ratio. Qualification includes signed small-subnormal
pairs, exact common rescalings, and both sides of the actual reduction and tiny
ratio cutoffs. The oracle uses the smallest ulp spacing anywhere in its enclosing
interval and rounds reported error bounds upward. Zero/underflow/overflow and
non-finite results are classified separately, with no invented zero-error bound.

The power kernels inspect borrowed exponent magnitudes. A u64 quotient bound
checks the arbitrary-precision lower-bound inequality without creating a large
product; the observed limit is omitted when it cannot fit in u64. Bases 0 and
±1 use their constant-result/parity rules without copying the exponent. Numeric
scratch is admitted before the remaining arithmetic buffers are allocated.

## Integrated catalog admission

The integrated gate exposed a stale field list in configured catalog admission:
the bridge preimage includes the Pattern, Url and Console `profiles`,
while the semantic reader still accepted only the earlier five-field shape.
Accept both exact schema-2 shapes. A present profiles field is an array of at most
256 records with exactly `engines`, `module`, `profile` and `unicode`; each engine
has exactly `name` and `version`, with the existing object and text bounds. Retain
the existing canonical parsing, metadata accounting and compiled bridge-digest
match. Thus older bridge preimages remain readable, and removing or
changing a profile in a current bridge still changes its required identity.

The expanded all-module catalog exposed repeated linear searches while accounting
for shared compiler allocations. Keep the same retained-byte allowance and the
2,000,000-step storage-work cap. Maintain the fallibly allocated scratch vector
in pointer order and use binary search for repeated identities. Before searching,
charge a count-based logarithmic comparison bound; before inserting, charge the
whole current length plus one, an upper bound on every possible suffix movement.
These bounds keep work independent of allocation addresses. Allocation
identity, once-only charging, capacity admission and reallocation-overlap checks
remain unchanged. Duplicate queries become logarithmic; insertion can still move
a linear suffix and its work remains bounded by the existing cap. Qualification
retains the package importing every module, duplicate-heavy accounting, insertion
orders, and exact/one-byte-short admission.

The complete-program harness prepares its meeting test with the gate's workspace
and all-target selection. A package-only Cargo preparation selected a different
feature union and replaced the compiler while other cases held its frozen hash.
Keep artifact identity checks intact and use one workspace feature union for both
preparations. The harness still executes only its selected meeting test afterward.

The expanded catalog also exceeds Design 116's 16,000,000 prepared-import steps.
Measure both supported language catalogs under a temporary test-only ceiling,
then choose and record a finite allowance with room for project imports. Retain
one shared cursor, all charge rules, and exact-boundary refusal tests. This follows
Design 116's explicit requirement to remeasure and decide when the library grows.
The temporary calibration ceiling is removed before qualification.

Calibration measured 25,613,313 steps for the language 0.0.1 catalog and
32,158,096 for all 24 modules under language 0.0.2. Both packages load and execute.
Set the shared prepared-import allowance to 80,000,000 steps, approximately 2.49
times the larger measurement, retaining Design 116's room for project and
dependency imports. This supersedes only its 16,000,000-step constant. The
worst permitted preparation work grows fivefold; storage, depth, source and
module-count bounds remain unchanged. Keep the all-module regression so future
catalog growth requires another measured decision. The calibration used a
100,000,000-step test-only constant; production qualification uses the single
80,000,000-step constant with no environment override.

The per-module documentation check found unused cross-module imports in URL/HTTP
examples. Each example now imports only its module. The URL percent-decoding
example renders its exact decoded bytes back as `%00%FF%2B`, keeping the zero,
non-UTF-8 byte and literal-plus checks within that module. The separate public
execution corpus continues checking the exact `[0, 255, 43]` byte list. This fixes
example composition for a package admitting one module and its declared dependencies.

The same single-module check found a copied, unused Statistics import and quantile
helper in each of the 42 Mathematics examples. Remove both while preserving every
example assertion. A fast Python preflight now checks every bundled documentation
example's explicit standard imports against that module's declared dependency
closure, before the expensive CLI documentation campaign. Full CLI checks retain
their semantic and metadata assertions.

The live Time fixture must allow OS scheduling delay. Its zero-missed assertion
now selects Burst, whose contract reports zero even for an overdue deadline,
and deliberately waits two milliseconds after starting its one-millisecond
schedule before requesting the tick. It also checks the earlier stopwatch wait
lasted at least one millisecond. Exact Skip counts, deadline equality and overflow
remain checked against the controlled monotonic clock. This corrects a fixture
assumption; the Time implementation and its scheduling contract are unchanged.
