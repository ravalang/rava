# Design 71 — Mathematics and statistics

**Status:** Implemented as `Rava.Mathematics` (42 operations) and `Rava.Statistics` (12), with
the decisions [Design 118](118-stdlib-after-rc3.md) records: kernel codes 238–278 on the
schema-2 bridge in place of the blocks proposed here; `natural sum` and `natural product` as
ordinary Rava over the Nat operators of [Design 117](117-nat-arithmetic-and-nested-patterns.md),
which also added decision 3's `as integer` and `+` and `*` on two Nats (superseding that
exclusion below); an MPFR oracle in place of the decimal oracle of the annex's §11; and a
compensated `approximate arc tangent` for two arguments. Capability VAL-04.
Governing records: SPECIFICATION R009–R011, R015, R023, R041, R073 and R076;
LIBRARY §1–2; STANDARD-LIBRARY (the `Rava.<Domain>` convention and ordinary
wrappers); [Design 53 §4](53-values-and-cost-contracts.md) for exactness, Float64 and cost;
[Design 55](55-failure-and-evidence-contracts.md) for reason families and
evidence; [Design 56](56-bundled-standard-library.md) for delivery;
[Design 75](75-shared-foundations-of-the-bundled-library.md) for the mechanisms
the bundled library shares (bridge naming and admission, kernel codes, bridge
schema 3, the bridge dependency manifest, execution budgets, labels, names and
catalog dependencies); [Design 61](61-native-integration.md) for the native dependency admitted
here; [Design 62](62-package-identity-and-resolution.md) for module naming. The fourteen-field
record of every operation, the Float64 tables, the algorithms, the Rava bodies and the bridge
entries are in the [operations annex](71-mathematics-and-statistics/OPERATIONS.md).

## The problem

Rava has exact `Int` and `Number`, a checked `Nat`, and an opaque `Float64` with
three operations. A program that needs an integer quotient, a greatest common
divisor, a square root, a logarithm, a median or a standard deviation cannot
write it, or writes it badly. Four gaps:

1. **Integer division does not exist.** `/` on two `Int` values returns
   `Outcome of Number because ArithmeticIssue`, an exact rational when it is
   perfect. A quotient with remainder is a loop of subtractions.
2. **A count cannot enter arithmetic.** `size` returns `Nat`; `Nat` has
   comparison but no `+`, `-`, `*` or `/` (the compiler reports "`plus` needs Int
   or Number; Nat does not provide it") and no conversion to `Int`.
   `total / count` cannot be written.
3. **Float64 is a dead end.** `approximate` takes a `Number` in; `approximate
   add` and `approximately equal` are the only operations on the result; nothing
   brings a value back to exact arithmetic, orders it, or applies a function to
   it. `rava run` renders a returned `Float64` as the word `Float64`.
4. **Statistics stop at `total`, `average`, `minimum` and `maximum`.** Median,
   the most frequent values, variance and quantiles are missing, and so is the
   policy vocabulary (population or sample, interpolation) that makes them well
   defined.

The workaround for the first gap without these modules:

```rava
def quotient(dividend of Int, divisor of Int) ret Int =
  let result be repeat with state be (0, dividend)
    when state.right < divisor
      is true then
        finish with state.left
      is false then
        next with (state.left + 1, state.right - divisor)
  return result

def main() ret Int =
  return call quotient(dividend: 17, divisor: 5)
```

It prints `3`, takes work proportional to the quotient rather than to its bit
length, is wrong for a zero or negative divisor, and has to be repeated in every
program.

## Decisions

**1. Two bundled modules, `Rava.Mathematics` and `Rava.Statistics`.**
`Rava.Mathematics` owns operations on one or two numbers: exact integer and
rational operations, Float64 arithmetic, functions and constants, and the
conversions between exact and approximate. `Rava.Statistics` owns operations over
`List of Number` and `List of Float64`. They are separate because their users,
reason families and cost parameters differ (bit length against list size), and
because a program that rounds money should not admit a quantile vocabulary.
Neither owns one principal type, so both take their domain word (Design 75
decision 8); programs shorten at the import (`import Rava.Mathematics as Math`),
and the examples do. Both follow `Rava.String`: ordinary `public` declarations in
`stdlib/Rava/Mathematics.rava` and `stdlib/Rava/Statistics.rava`, admitted
through `[standard].modules`.

`Rava.Mathematics` depends on no catalog module. `Rava.Statistics` depends on
`Rava.Mathematics`, whose `round to integer` its bodies call, and on `Rava.List`,
whose `prepend` builds the result of `most frequent values` (Design 75
decision 9). The `Rava.List` dependency removes a cost multiple. Without it the
only prepend a Rava body can write is `concatenate lists(left: [value], right:
modes)`, three cells per call (Design 70 decision 2), and `Rava.Statistics`
cannot call `_rava_list_prepend` itself, because only `Rava.List`'s source may
(Design 75 decision 1). `Rava.List` has no dependencies and no kernels, so
admitting `Rava.Statistics` adds one Rava module to the closure.

**2. Kernel only where the language cannot express the operation; Rava
everywhere else.** Following the library architecture, an operation is a runtime kernel behind
the closed bridge for exactly one of four reasons, named per operation in the
annex: it reads a private representation (the reduced numerator and denominator
of a `Number`, the bits of a `Float64`); its work depends on operand bit length
and a Rava body would be a loop of managed big-integer operations (division,
gcd, powers, integer square root, rounding to an integer); its carrier has no
language arithmetic (every Float64 operation, because Float64 has no `+`,
equality or order in the language); or its result type states a totality a
Rava body cannot prove (`natural sum`, `natural product` and `least common
multiple`, whose only Rava spellings pass through `as natural` or `/` and would
carry an `imperfect` arm that no input reaches). Absolute value, sign, natural
difference, whole-number conversion, rounding to a multiple and every exact
statistic are ordinary Rava definitions in the module source; the annex gives
each body.

**3. `as integer(value: Nat) -> Int` joins the Core prelude beside `as natural`;
`Rava.Mathematics` supplies exact `Nat` arithmetic.** `as integer` is the lossless
inverse of `as natural`, has no failure, and is the only addition to Core in this
note. It belongs in Core because `as natural`, `index` and `position` live there
and a count must reach arithmetic without importing a mathematics module. It is
a prelude intrinsic (the wrapper's value, shared) recorded in LIBRARY §2 and
R009 under R076, and is listed under Changes to earlier records.
[Design 70](70-collections-and-algorithms.md) stepped its counters through
`index` and `as position` until the addition landed, and
[Design 72](72-string-and-bytes-completion.md) leaves the widening to this note;
both take `as integer` unchanged. `Rava.Mathematics` adds `natural sum(of: Nat,
and: Nat) -> Nat` and `natural product(of: Nat, and: Nat) -> Nat` as kernels
(decision 2) and `natural difference(of: Nat, minus: Nat) -> Outcome of Nat
because RangeIssue` as a Rava definition: `as natural` of the integer difference,
whose `RangeIssue.Negative` is the real `3 − 5` case, reported exactly as `as
natural` reports a negative `Int`.

**4. Integer operations exclude failure through their input types where they
can, and use `ArithmeticIssue` where they cannot.** `integer square root(of: Nat)
-> Nat` and `integer power(base: Int, exponent: Nat) -> Int` have no failure
outcome because their types exclude the negative domain. `greatest common
divisor` and `least common multiple` return `Nat` because they are magnitudes,
with `gcd(0, 0) = 0`, `gcd(x, 0) = |x|` and `lcm(0, x) = 0`. `divide
integers(dividend:, divisor:, policy:)` returns `Outcome of IntegerDivision
because ArithmeticIssue`, reusing Core's family, and takes an explicit
`DivisionPolicy`: `TowardZero` (the remainder has the dividend's sign), `Floor`
(the remainder has the divisor's sign) or `NonNegativeRemainder` (the remainder
is in [0, |divisor|)). The first two are Core's `RoundingMode` words applied to
the quotient; `NonNegativeRemainder` is the policy no rounding mode names,
because it depends on the divisor's sign, and it is named for the one thing the
policy decides, as `NearestTiesEven` and `ZeroPosition` are. There is no default
policy: the three disagree exactly where programs get integer division wrong. A
literal divisor still passes through an `Outcome`: `count / 2` is `Outcome of
Number because ArithmeticIssue` under R010, and `divide integers(dividend: count,
divisor: 2, policy: Floor)` is no different, because the type cannot see the
literal. `Rava.Statistics` halves a count through a private `half(of: Int) ->
Int` written over `round to integer`, so that its source reads as what it means
instead of repeating the idiom. `absolute integer` returns `Int` so that
arithmetic continues, and `as natural` is there when a `Nat` is wanted. `integer
square root` keeps the established name although its carrier is `Nat`, which is
the type that excludes its negative domain. `integer sign` and `number sign`
return the variant `Sign = Negative | Zero | Positive` rather than −1, 0, 1, so
that a sign is matched, not multiplied.

**5. Rational operations expose the reduced representation and round with the
existing `RoundingMode`.** `numerator(of:)` and `denominator(of:)` return the
coprime pair with a positive denominator, as R009 defines the value; `numerator`
is `Int` and `denominator` is `Nat` because it is a magnitude, as `greatest
common divisor` is, and `as integer` brings it into arithmetic. `number power(base:,
exponent: Int)` returns `Outcome of Number because ArithmeticIssue`, imperfect
only for a zero base with a negative exponent. `whole number(value: Number)`
returns `Outcome of Int because WholeNumberIssue`, imperfect with
`FractionalNumber` when the denominator is not one; it is a declared failure, not
absence, because the caller asserted integrality, as `as natural` asserts
non-negativity. `round to integer(value:, mode: RoundingMode)` returns `Int`, and
`round to multiple(value:, multiple:, mode:)` returns `Outcome of Number because
RoundingIssue`, imperfect with `NonPositiveMultiple`; both use Core's four modes
unchanged, and a fifth mode is deliberately not added. Conversions take the label
`value:`, as Core's `as number`, `as natural` and `approximate` do and Design 75
decision 7 states.

**6. Every operation whose result is Float64 is named `approximate <name>`, and
the Float64 family is total: real-domain violations produce the IEEE 754 value,
and the typed failure sits at the exact boundary.** LIBRARY §2 and Design 53 §4
keep Float64 opaque "with explicitly approximate operations", and Core's
`approximate add` and `approximately equal` carry the marker in the name. This
note applies that rule to every row: `approximate subtract(of:, minus:)`,
`approximate multiply(left:, right:)`, `approximate divide(dividend:, divisor:)`,
`approximate negate(of:)`, `approximate absolute(of:)`, `approximate compare(left:,
right:)`, the fifteen functions and two constants of decision 7, and in
`Rava.Statistics` `approximate total` beside exact `total`. A reader tells the
family from the name. Operator-named operations (`add`, `subtract`, `multiply`,
`divide`, `compare`) take `left`/`right` as Core's `approximate add` does, or the
role labels Design 75 decision 7 admits where the order matters (`minus`,
`dividend`, `divisor`); phrase-named operations over two operands (`natural
sum`, `greatest common divisor`, `approximate hypotenuse`) take `of`/`and`, so
that the call reads as the phrase: the hypotenuse of three and four; unary ones
take `of:`.

LIBRARY §2 already gives `Float64` "the standard non-finite values" through
`approximate add` (`MAX + MAX` is `+∞` today) and makes `approximately equal`
false for NaN. The arithmetic here produces infinities and NaN exactly as
binary64 round-to-nearest-even does, and every function in decision 7 returns
the IEEE result outside its real domain: `approximate square root` of a negative
is NaN, `approximate natural logarithm` of zero is `−∞`. Design 53 §4 says
"division by zero and invalid numeric domains remain typed operation failures"
and, three sentences later, that a new transcendental operation "must declare its
domain, nonfinite behavior and error bound". This note amends Design 53 §4 for
Float64, in the words given under Changes to earlier records: domain failures
stay typed on `Int`, `Nat` and `Number`; a Float64 operation is total on
binary64 and declares the IEEE 754 non-finite result it returns outside its real
domain, a value and not a declared failure; and `exact number` is the typed
boundary where a non-finite value becomes `NonFiniteIssue`. On the exact
carriers every domain failure here is an `Outcome` (`divide integers`, `number
power`, `whole number`, `round to multiple`, `exact number`). The reason for the Float64 half is
composition: NaN and the infinities are already `Float64` values, they propagate
through `approximate add` today, and an `Outcome` on six functions would force
every formula to unwrap between steps without adding information the value does
not carry. This is also the R011 reading for Float64, recorded with the rule so
that the next Float64 design does not decide it again: no Float64 operation has
an input it cannot answer, and the one place a non-finite value cannot go, exact
arithmetic, has a typed outcome. The alternative, `Outcome of Float64 because
FloatDomainIssue` on the six real-domain functions, is named in the exclusions.

The exact boundary is `exact number(value: Float64) -> Outcome of Number because
NonFiniteIssue`, `NonFiniteIssue = NotANumber | PositiveInfinity |
NegativeInfinity`. A finite binary64 is a dyadic rational and converts without
loss; matching this outcome is how a program classifies a value, and there is no
second classification operation. Core's `approximate` keeps `FloatIssue.Overflow`
for the other direction: its case is a range overflow, this family's cases are
the non-finite states, and extending a Core family is outside this note. Because
Float64 has no language order, `approximate compare(left:, right:)` returns
`Option of Comparison`, `Comparison = Less | Equal | Greater`, absent when either
operand is NaN and `Equal` for negative and positive zero. `Comparison` is owned
by `Rava.Mathematics` because this note is the first to need an ordering result;
Design 70 claims no such type, and a later design that needs it imports this
module or moves it to Core by its own decision without changing its cases.

**7. Fifteen Float64 functions and two constants, computed by the `libm` crate
0.2.16, bit-identical on both qualified targets and both engines.** `approximate
square root`, `approximate cube root`, `approximate exponential`, `approximate
natural logarithm`, `approximate binary logarithm`, `approximate decimal
logarithm`, `approximate power`, `approximate sine`, `approximate cosine`,
`approximate tangent`, `approximate arc sine`, `approximate arc cosine`,
`approximate arc tangent`, `approximate arc tangent of ratio` and `approximate
hypotenuse`, plus `approximate pi()` and `approximate euler number()`, the
nearest binary64 values. Rust `std`'s `f64` methods other than `sqrt` call the
target's C library (Apple libm on macOS, glibc on Linux), so the same program
could produce different bits on the two qualified targets, and Design 53 §4
forbids claiming identity without a qualifying algorithm. The runtime therefore
calls `libm` 0.2.16 (MIT, 164,243 bytes, released 7 December 2025, present in
the local registry cache, so no download): a pure Rust port of the FreeBSD msun
routines with CORE-MATH's correctly rounded `cbrt`, whose only aarch64
instruction paths are `sqrt` (`fsqrt`), `fma` and `rint`, all correctly rounded
operations, so the path taken cannot change a bit. Rust 1.96.0 never contracts
floating-point expressions, and both qualified targets are aarch64 with NEON, so
the reproducibility policy is bit identity across macOS arm64, Linux arm64 GNU,
native and reference execution, part of the public contract for those two
targets and re-qualified before a third. `approximate square root` and
`approximate cube root` are correctly rounded by construction (`fsqrt`; the
CORE-MATH `cbrt`), 0.5 ulp against the exact real result, and that is a promise.
For the other thirteen functions the crate documents no bound beyond its msun
origins, and a sampled fixture cannot prove a maximum, so the public obligation
is the maximum error measured on the fixture of decision 13, whose hash is in
the acceptance record, and 1 ulp is the acceptance threshold, not a promise: a
function measured above 1 ulp is withheld and the measurement goes to the
acceptance record for a separate decision, rather than relaxing the threshold.
The crate enters the paired runtime as a pinned bridge dependency, with its row
in the bridge dependency manifest (decision 13, Design 75 decision 4), under
the project's notice and provenance rules; it is part of the trusted implementation, not a Design 61 external
package adapter, and takes no Design 61 build action.

**8. Exact statistics are exact and written in Rava.** `Rava.Statistics` adds
`median`, `most frequent values`, `variance` and `quantile` over `List of
Number`; the mean stays Core `average`, and extrema stay `minimum` and
`maximum`. `median` of an even count is the exact average of the two middle
values. `most frequent values` (the mode: Design 75 decision 8 prefers the
plain phrase, and Core already uses "mode" for rounding) returns `List of
Number`: every value with the highest count, ascending, empty for empty input; a
list because multimodal data is ordinary, and the plural says so. `variance(in:, policy:
VariancePolicy)` takes `Population` (divide by n) or `Sample` (divide by n − 1),
with no default because the two answer different questions. `quantile(in:, at:
Number, policy: QuantilePolicy)` takes a point in [0, 1] and one of `Linear`
(Hyndman–Fan type 7: position h = (n − 1)·point, interpolated exactly), `Lower`
(the value at ⌊h⌋), `Higher` (the value at ⌈h⌉) or `NearestRank` (the value at
rank ⌈point·n⌉, or the first for point 0). The label is `policy`, the word
`DivisionPolicy` and `VariancePolicy` already use for a choice among defined
rules; a third word for the same concept is not introduced. The operation is
named for what its argument is: the ninetieth percentile is `quantile(in: xs,
at: 0.9, policy: Linear)`. There is no
exact standard deviation, because a square root is not a rational: a program
converts the exact variance with `approximate` and applies `approximate square
root`, and that conversion is where the approximation becomes visible. Lists of
`Int` convert with a query and `as number`, because one module cannot declare
two `median`s over different carriers (one name, one carrier).

**9. Approximate statistics are kernel operations with fixed algorithms.**
`Rava.Statistics` adds `approximate total`, `approximate average`, `approximate
variance`, `approximate standard deviation`, `approximate median`, `approximate
quantile`, `approximate minimum` and `approximate maximum` over `List of
Float64`, each the twin of a Core or exact operation. Sums use Neumaier
compensated summation in list order (Design 53 fixes traversal order for
approximate reductions); the result is the running sum alone when it is
non-finite and the compensated sum otherwise, so an overflowed sum is the IEEE
sum and never a spurious NaN from `∞ − ∞` in the compensation. Variance is
two-pass, mean first; the standard deviation is the `libm` square root of the
variance. Median and quantile first scan for NaN and return NaN before any sort,
then stable-sort a copy under IEEE `<` with the two zeros equal, so the sort only
runs on a totally ordered slice. The even-count midpoint and the `Linear`
interpolation are computed exactly on the exactly converted neighbours and
converted once with round-to-nearest-even: one rounding, and no overflow, because
the exact value lies between finite neighbours; an infinite neighbour gives the
IEEE sum. A NaN element makes every result NaN; infinities propagate as IEEE
defines. They are kernels because Float64 has no language arithmetic and because
the algorithm fixes the bits.

**10. Absence and failure never share a meaning.** Empty input is absent for
`median`, `variance`, `quantile`, `approximate average`, `approximate variance`,
`approximate standard deviation`, `approximate median`, `approximate quantile`,
`approximate minimum` and `approximate maximum` ("empty average and extrema are
absent", Design 53 §4); zero for `approximate total` ("empty sum is zero"); the
empty list for `most frequent values`. A `Sample` variance of fewer than two values is absent:
not enough data is absence, not a caller error. A point outside [0, 1] is a
caller error, `QuantileIssue.PointOutsideUnitInterval`, checked before any
traversal, so `quantile` returns `Outcome of (Option of Number) because
QuantileIssue`: the outer layer answers "was the request valid", the inner "was
there data". Zero divisors are
`ArithmeticIssue.DivisionByZero`; non-finite values entering exact arithmetic
are `NonFiniteIssue`; a non-positive multiple is `RoundingIssue`; a fractional
value where an integer was asserted is `WholeNumberIssue`. Every family is closed
and nullary, so default evidence discloses only identities and never a value.

**11. Every cost is stated in bit length or list size, and budgets are faults.**
Let `b` be the larger operand bit length, `M(b)` the multiplication cost of
`num-bigint` 0.4.8 (at most quadratic), `n` the list size and `C(b)` one rational
comparison (a cross multiplication, `O(M(b))`). Integer division and gcd are
`O(b²)`. `integer power` with `|base| ≥ 2` has a result of at least
`exponent × (b − 1) + 1` bits, so the kernel faults before any multiplication
when that lower bound exceeds the `integer bit length` budget (1,048,576 by
default, `RAVA_MAX_BITS`), and otherwise faults before each square or multiply
exactly as ordinary `*` does today (when `bits(x) + bits(y)` exceeds the budget
plus one) and at publication when the product exceeds the budget. The first
check and the publication check report `integer bit length`; the check before a
square or multiply reports `integer multiplication work bits`, exactly as
ordinary `*` does.
`2^1048575` therefore succeeds with 1,048,576 bits, `2^1048576` and `3^1048576`
fault before any multiplication, and `3^662000` (1,049,246 bits) passes the
first check and faults at its last multiplication with no oversized product
formed. `number power` applies the same two stages to the numerator, then the
denominator, with `|exponent|`, and a powered coprime pair stays coprime, so no
gcd follows. `least common multiple` forms only its result, `(|of| / gcd) ×
|and|`, so it faults exactly when the result exceeds the `integer bit length`
budget and never on a product of the operands. Exact statistics sort in
`O(n log n · C(b))` with linear sort scratch and then walk with constant spine
work per element; `most frequent values` prepends each tying value with
`Rava.List`'s `prepend`, one cell sharing the tail, and never appends. The
adversarial input for `variance` is a list whose denominators do not share
factors: let `B` be the bit length of the reduced sum of the list, at most
`b + log₂ n` for a common denominator and up to `n · b` when the denominators
are pairwise coprime; the mean, every deviation `xᵢ − m` and its square reach
`B` and `2B` bits, so `variance` costs `O(n · M(B))`, and its exhaustion is an
`integer bit length` fault at the first sum, deviation or square whose reduced
value exceeds the budget, inside `average` or the second pass, with inputs
intact. `median` and `quantile` never form the sum: their one average or
interpolation works on two elements and the point, at most
`2b + bits(at) + log₂ n` bits.

Both modules' kernels count their work in the ticks of the step table in [Design 70 annex §9](70-collections-and-algorithms/OPERATIONS.md#9-runtime-representation-and-work);
this note defines no ticks of its own. Reading a List of `n` elements is
`3n + 1` ticks, building a record of `f` fields `f + 2`, and building a variant
or allocating an `Int` 1. A `Float64` or `Nat` is an `Int` inside a one-field
record, so building one costs four ticks: one for the `Int` and three for the
record. Reading the integer or binary64 inside a value the kernel already holds
is not ticked, and neither is big-integer or binary64 arithmetic inside a
kernel: the integer budgets and the per-operation costs bound it. A
`Rava.Mathematics` kernel charges at most seven ticks (`divide integers`: two
`Int` values, the two-field `IntegerDivision` record and `perfect`); `natural
sum` charges four. A Float64 statistics kernel reads its list once, `3n + 1`
ticks, holds the `n` element handles as `8n` bytes of temporary collection
storage, runs every pass over those handles, and charges at most six ticks for
its result (`approximate quantile`: the `Float64`, `present` and `perfect`).
These ticks are the published cost of each operation and count toward the
execution-step budget when a host sets one. Every kernel here is linear or
`n log n` in its list, so under Design 75 decision 5 none has a per-call work
maximum: a call accepts any list within the `collection entries` ceiling
(1,048,576 elements) and the memory budgets, and polls task cancellation every
65,536 ticks. The exact statistics are Rava bodies, not kernels: the Core
collection operations they call and their own records count execution steps.

Float64 `median` and `quantile` reserve a second `8n`-byte vector of binary64
values for the sort, `16n` bytes of temporary collection storage in all, against
the managed heap budget (64 MiB by default, `RAVA_MAX_HEAP_BYTES`) before
sorting in `O(n log n)`, so a list too large faults on `collection temporary
storage` with the heap budget's limit evidence and inputs intact. The other
Float64 statistics are `O(n)` with constant scratch beyond the handles. No
operation retains input storage in its result beyond ordinary immutable sharing.
Exceeding a budget is an execution fault with the existing limit evidence, never
an `Outcome` (R011).

**12. The bridge entries follow Design 75.** Kernel operations are direct calls
to `_rava_mathematics_<operation>` and `_rava_statistics_<operation>` under
Design 75 decision 1. `Rava.Mathematics` has 35 kernels and `Rava.Statistics`
8, in the blocks Design 75 decision 2 allocates to this note (provisionally
211–245 and 246–253), in the annex's table order. Every entry has `lowering`
`kernel`, `visibility` `public`, and empty `effects`, `generics` and
`constraints`. The type entries are the module types that kernel signatures
reach, as `Rava.String`'s are: `DivisionPolicy`, `IntegerDivision`, `Comparison` and
`NonFiniteIssue` in `Rava.Mathematics`, and `VariancePolicy`, `QuantilePolicy`
and `QuantileIssue` in `Rava.Statistics`. `Sign`, `WholeNumberIssue` and
`RoundingIssue` appear only in Rava bodies, so the module source alone declares
them. No type is opaque, no kernel signature names another module's type, and
the note adds no module profile. The annex §12 gives complete entries.

**13. Pinned dependencies, no download, and an independent oracle.**
`libm = "=0.2.16"` (decision 7) and `num-integer = "=0.1.47"` become direct
dependencies of `rava-runtime`. `num-integer` is already in `Cargo.lock`
transitively through `num-bigint` and supplies the `Integer` (`gcd`, `div_rem`,
`div_floor`) and `Roots` (`sqrt`) traits the kernels call; its MIT/Apache notice
is the existing `num-*` notice. The kernels also call `num-bigint` 0.4.8,
`num-traits` 0.2.19 and `num-rational` 0.4.2 (`BigRational`,
`Ratio::new_raw`), which are already direct dependencies of `rava-runtime`.
Design 75 decision 4 adds the `num-bigint` and `num-traits` rows to
`stdlib/bridge-dependencies.json`; this note adds three, digests of the cached
`.crate` files:

```json
{ "name": "libm", "version": "0.2.16", "url": "https://static.crates.io/crates/libm/libm-0.2.16.crate", "bytes": 164243, "sha256": "b6d2cec3eae94f9f509c767b45932f1ada8350c4bdb85af2fcab4a3c14807981" }
{ "name": "num-integer", "version": "0.1.47", "url": "https://static.crates.io/crates/num-integer/num-integer-0.1.47.crate", "bytes": 23502, "sha256": "7ce2d95d4b3734dc35aa2f45e1aa22cd416814592a4f9d9205e11affd5b8e10b" }
{ "name": "num-rational", "version": "0.4.2", "url": "https://static.crates.io/crates/num-rational/num-rational-0.4.2.crate", "bytes": 28159, "sha256": "f83d14da390562dca69fc84082e73e548e1ad308d24accdedd2720017cb37824" }
```

The `num-integer` and `num-rational` digests equal their `Cargo.lock`
checksums. `libm` is not yet in `Cargo.lock`, so its row is admitted when the
pin lands. This note supplies the exact pins and identities for the workspace and runtime `Cargo.toml`
rows and the `Cargo.lock` entry. Reference values come from a fixed fixture,
`tools/verification/fixtures/float64-functions.json`, written once by
`tools/verification/numeric_oracle.py` from Python's `decimal` module at 400
digits and `fractions.Fraction` for the exact operations (no third-party
package), and compared bit for bit by the campaign, so that qualification is a
comparison, not a recomputation.

## Shape

The public types, in the module that owns them:

```rava
domain Rava.Mathematics

public type Sign is either
  Negative
  or Zero
  or Positive

public type DivisionPolicy is either
  TowardZero
  or Floor
  or NonNegativeRemainder

public type IntegerDivision has
  quotient of Int
  and remainder of Int

public type WholeNumberIssue is either
  FractionalNumber

public type RoundingIssue is either
  NonPositiveMultiple

public type Comparison is either
  Less
  or Equal
  or Greater

public type NonFiniteIssue is either
  NotANumber
  or PositiveInfinity
  or NegativeInfinity
```

```rava
domain Rava.Statistics
import Rava.List as Lists
import Rava.Mathematics as Math

public type VariancePolicy is either
  Population
  or Sample

public type QuantilePolicy is either
  Linear
  or Lower
  or Higher
  or NearestRank

public type QuantileIssue is either
  PointOutsideUnitInterval
```

The public operations, 55 in all: 1 in Core, 42 in `Rava.Mathematics`, 12 in
`Rava.Statistics`. Signatures use the contract notation of Design 52's annex;
`X<A,B>` is source `X of (A, B)`.

| Module | Operations |
| --- | --- |
| Core | `as integer(value: Nat) -> Int` |
| Rava.Mathematics, naturals | `natural sum(of: Nat, and: Nat) -> Nat` · `natural product(of: Nat, and: Nat) -> Nat` · `natural difference(of: Nat, minus: Nat) -> Outcome<Nat,RangeIssue>` |
| Rava.Mathematics, integers | `absolute integer(of: Int) -> Int` · `integer sign(of: Int) -> Sign` · `divide integers(dividend: Int, divisor: Int, policy: DivisionPolicy) -> Outcome<IntegerDivision,ArithmeticIssue>` · `greatest common divisor(of: Int, and: Int) -> Nat` · `least common multiple(of: Int, and: Int) -> Nat` · `integer power(base: Int, exponent: Nat) -> Int` · `integer square root(of: Nat) -> Nat` |
| Rava.Mathematics, rationals | `absolute number(of: Number) -> Number` · `number sign(of: Number) -> Sign` · `numerator(of: Number) -> Int` · `denominator(of: Number) -> Nat` · `number power(base: Number, exponent: Int) -> Outcome<Number,ArithmeticIssue>` · `whole number(value: Number) -> Outcome<Int,WholeNumberIssue>` · `round to integer(value: Number, mode: RoundingMode) -> Int` · `round to multiple(value: Number, multiple: Number, mode: RoundingMode) -> Outcome<Number,RoundingIssue>` |
| Rava.Mathematics, Float64 arithmetic | `approximate subtract(of: Float64, minus: Float64) -> Float64` · `approximate multiply(left: Float64, right: Float64) -> Float64` · `approximate divide(dividend: Float64, divisor: Float64) -> Float64` · `approximate negate(of: Float64) -> Float64` · `approximate absolute(of: Float64) -> Float64` · `approximate compare(left: Float64, right: Float64) -> Option<Comparison>` · `exact number(value: Float64) -> Outcome<Number,NonFiniteIssue>` |
| Rava.Mathematics, Float64 functions | `approximate square root(of: Float64)` · `approximate cube root(of:)` · `approximate exponential(of:)` · `approximate natural logarithm(of:)` · `approximate binary logarithm(of:)` · `approximate decimal logarithm(of:)` · `approximate power(base: Float64, exponent: Float64)` · `approximate sine(of:)` · `approximate cosine(of:)` · `approximate tangent(of:)` · `approximate arc sine(of:)` · `approximate arc cosine(of:)` · `approximate arc tangent(of:)` · `approximate arc tangent of ratio(numerator: Float64, denominator: Float64)` · `approximate hypotenuse(of: Float64, and: Float64)`, all `-> Float64` · `approximate pi() -> Float64` · `approximate euler number() -> Float64` |
| Rava.Statistics, exact | `median(in: List<Number>) -> Option<Number>` · `most frequent values(in: List<Number>) -> List<Number>` · `variance(in: List<Number>, policy: VariancePolicy) -> Option<Number>` · `quantile(in: List<Number>, at: Number, policy: QuantilePolicy) -> Outcome<Option<Number>,QuantileIssue>` |
| Rava.Statistics, approximate | `approximate total(in: List<Float64>) -> Float64` · `approximate average(in:) -> Option<Float64>` · `approximate variance(in:, policy: VariancePolicy) -> Option<Float64>` · `approximate standard deviation(in:, policy:) -> Option<Float64>` · `approximate median(in:) -> Option<Float64>` · `approximate quantile(in:, at: Number, policy: QuantilePolicy) -> Outcome<Option<Float64>,QuantileIssue>` · `approximate minimum(in:) -> Option<Float64>` · `approximate maximum(in:) -> Option<Float64>` |

All operations have the empty effect set, evaluate their arguments once in
written order, preserve their inputs, and return fully initialized immutable
values. None takes a grant, opens a resource, reads configuration or has a
commit state. The [annex](71-mathematics-and-statistics/OPERATIONS.md) holds the
fourteen-field record for each operation, the Float64 domain and non-finite
table, the algorithms and error bounds, the Rava bodies of every non-kernel
operation, and the bridge entries.

Limits, with the numbers: `integer power` and `number power` fault on `integer
bit length` before any multiplication when `exponent × (b − 1) + 1` exceeds the
budget (1,048,576 by default) and before any product whose operand bits sum
beyond the budget plus one; `round to integer` and `round to multiple` inherit
`round number`'s ceiling of `bits / 4` decimal places (they use zero places); a
`quantile` point is checked against [0, 1] before any element comparison or
sort; list sizes are bounded by the existing managed value budget (262,144
values by default) and the managed heap budget (64 MiB by default), each with a
host setting, and by the `collection entries` ceiling; every Float64
statistics call holds `8n` bytes of element handles, and Float64 median and
quantile reserve another `8n` bytes for the sort, all as temporary collection
storage against the managed heap budget, released before returning; exact
`variance` is bounded by the `integer bit length` budget on intermediates of up
to `2B` bits (decision 11); `exact number` of a finite value constructs at most
a 53-bit numerator and a `2^1074` denominator.

## Examples

Each program imports the two modules. The four programs, the workaround of the problem section
and a harness for the test values that Rava bodies decide were first checked in a package whose
manifest maps
`Rava.Mathematics`, `Rava.Statistics` and `Rava.List` to project modules (a
project domain spelled `Rava.X` stays a project module while the standard one
is not admitted). The stand-in modules declare the types and the exact
signatures of the Shape table and carry the annex §10 bodies unchanged. Three
things are not the real module: `as integer`, which Core does not have yet, is a
private function of each module; every kernel has a stand-in body; and
`Rava.List`'s `prepend` is written over `concatenate lists`. `rava check
--manifest rava.toml` reported no diagnostics, and
`rava reference --manifest rava.toml --entry <Domain>.main` runs each program.

What the run decides:

- **Rava bodies and Core decide** the outputs of Success, Absence, the
  workaround and the harness, which prints the exact-statistics, quantile,
  natural-difference, rounding, whole-number and sign values of tests 1, 4
  and 7. The division values of the harness and of Failure's `share` come from
  the `divide integers` stand-in, a faithful one over `/` and `round to integer`
  for small operands, as are the stand-ins for `round to integer`, `numerator`,
  `denominator`, `natural sum` and `natural product`.
- **Stand-ins decide** everything else, so the run cannot confirm it. The
  other kernel stand-ins return an argument or a constant: Failure prints `not a
  number` only because the stand-in `exact number` always answers `NotANumber`,
  and Triangle's stated output is the value the decisions give with the real
  kernels. A `Float64` prints as the word `Float64`, so no Float64 bit is
  checked here; the campaign of decision 13 checks them.

**Success: an exact report with one explicit approximation step.**

```rava
domain Success
import Rava.Mathematics as Math
import Rava.Statistics as Statistics

type Report has
  count of Nat
  and mean of Option of Number
  and median of Option of Number
  and frequent of List of Number
  and variance of Option of Number
  and deviation of Outcome of (Option of Float64) because FloatIssue
  and rounded of Outcome of Number because Math.RoundingIssue

def deviation(of variance of Option of Number) ret Outcome of (Option of Float64) because FloatIssue =
  when variance
    is present with value then
      when call approximate(value: value)
        is perfect with approximate then
          return perfect with present with call Math.approximate square root(of: approximate)
        is imperfect with reason then
          return imperfect with reason
    is absent then
      return perfect with absent

def main() ret Report =
  let amounts be [3.5, 1.0, 2.0, 1.0, 2.0]
  let variance be call Statistics.variance(in: amounts, policy: Statistics.VariancePolicy.Population)
  return Report {
    count: call size(of: amounts),
    mean: call average(in: amounts),
    median: call Statistics.median(in: amounts),
    frequent: call Statistics.most frequent values(in: amounts),
    variance: variance,
    deviation: call deviation(of: variance),
    rounded: call Math.round to multiple(value: 9.53, multiple: 0.05, mode: RoundingMode.NearestTiesEven)
  }
```

Output: `Success.Report { count: 5, mean: present(19/10), median: present(2),
frequent: [1, 2], variance: present(21/25), deviation: perfect(present(Float64)),
rounded: perfect(191/20) }`. The deviation holds the binary64 nearest to √0.84;
9.53 lies nearer 9.55 than 9.50. `deviation` keeps the two meanings apart: an
absent variance is `perfect with absent`, and a variance beyond the binary64
range is `imperfect with FloatIssue.Overflow`, visible to the caller rather than
folded into absence. The manifest admits both modules:

```toml
[standard]
modules = ["Rava.Mathematics", "Rava.Statistics"]
```

**Absence: not enough data.**

```rava
domain Absence
import Rava.Statistics as Statistics

type Sparse has
  median of Option of Number
  and sample of Option of Number
  and ninetieth of Outcome of (Option of Number) because Statistics.QuantileIssue
  and quarter of Outcome of (Option of Number) because Statistics.QuantileIssue

def main() ret Sparse =
  let nothing be []
  let single be [4.25]
  let scores be [10.0, 40.0, 20.0, 30.0]
  return Sparse {
    median: call Statistics.median(in: nothing),
    sample: call Statistics.variance(in: single, policy: Statistics.VariancePolicy.Sample),
    ninetieth: call Statistics.quantile(in: nothing, at: 0.9, policy: Statistics.QuantilePolicy.Linear),
    quarter: call Statistics.quantile(in: scores, at: 0.25, policy: Statistics.QuantilePolicy.Linear)
  }
```

Output: `Absence.Sparse { median: absent, sample: absent, ninetieth:
perfect(absent), quarter: perfect(present(35/2)) }`. One observation cannot be
divided by n − 1; the empty ninetieth percentile was a valid request with no
data; on the sorted scores h = 0.75 interpolates between 10 and 20.

**Declared failure, handled locally.**

```rava
domain Failure
import Rava.Mathematics as Math

type Split has
  each of Int
  and remaining of Int

def share(total of Int, among count of Int) ret Outcome of Split because ArithmeticIssue =
  when call Math.divide integers(dividend: total, divisor: count, policy: Math.DivisionPolicy.Floor)
    is perfect with division then
      return perfect with Split { each: division's quotient, remaining: division's remainder }
    is imperfect with reason then
      return imperfect with reason

def describe(value of Float64) ret String =
  when call Math.exact number(value: value)
    is perfect with exact then
      return "finite"
    is imperfect with reason then
      when reason
        is Math.NonFiniteIssue.NotANumber then
          return "not a number"
        is Math.NonFiniteIssue.PositiveInfinity then
          return "positive infinity"
        is Math.NonFiniteIssue.NegativeInfinity then
          return "negative infinity"

def main() ret String =
  let root be when call approximate(value: -1.0)
    is perfect with negative then
      yield call Math.approximate square root(of: negative)
    is imperfect with reason then
      return "cannot approximate -1"
  when call share(total: -7, among: 0)
    is perfect with split then
      return "shared"
    is imperfect with reason then
      return call describe(value: root)
```

Output: `not a number`. `share` with `among: 0` is `imperfect with
ArithmeticIssue.DivisionByZero`; with `among: 2` it is `perfect with Split {
each: -4, remaining: 1 }` under `Floor`, and would be `each: -3,
remaining: -1` under `TowardZero` (the harness prints both divisions). The square root of −1 is NaN, a value until it
meets exact arithmetic.

**The Float64 families together: arithmetic, functions, comparison and
classification.**

```rava
domain Triangle
import Rava.Mathematics as Math

type Triangle has
  hypotenuse of Outcome of Number because Math.NonFiniteIssue
  and ordering of Option of Math.Comparison
  and negated of Outcome of Number because Math.NonFiniteIssue
  and residual of Float64

def main() ret Option of Triangle =
  let three be when call approximate(value: 3.0)
    is perfect with value then
      yield value
    is imperfect with reason then
      return absent
  let four be when call approximate(value: 4.0)
    is perfect with value then
      yield value
    is imperfect with reason then
      return absent
  let hypotenuse be call Math.approximate hypotenuse(of: three, and: four)
  let squares be call approximate add(left: call Math.approximate multiply(left: three, right: three), right: call Math.approximate multiply(left: four, right: four))
  let root be call Math.approximate square root(of: squares)
  let angle be call Math.approximate arc tangent of ratio(numerator: three, denominator: four)
  let ratio be call Math.approximate divide(dividend: three, divisor: four)
  let residual be call Math.approximate subtract(of: call Math.approximate tangent(of: angle), minus: ratio)
  return present with Triangle {
    hypotenuse: call Math.exact number(value: hypotenuse),
    ordering: call Math.approximate compare(left: hypotenuse, right: root),
    negated: call Math.exact number(value: call Math.approximate negate(of: call Math.approximate absolute(of: hypotenuse))),
    residual: residual
  }
```

Output with the real kernels: `present(Triangle.Triangle { hypotenuse:
perfect(5), ordering: present(Rava.Mathematics.Comparison.Equal), negated:
perfect(-5), residual: Float64 })`. Three, four and five are exact in binary64,
`approximate hypotenuse` and `approximate square root` of 25 return 5 exactly,
and the residual `tan(atan2(3, 4)) − 0.75` is a value within a few ulp of zero
whose exact bits the campaign records for both targets.

## Deliberately not in this cut

- **Typed failures on the six real-domain functions** (`approximate square
  root`, the three logarithms, `approximate arc sine`, `approximate arc
  cosine`). Decision 6 records the amendment of Design 53 §4 and the reason;
  the alternative is `Outcome of Float64 because FloatDomainIssue` on those six.
- **`+` and `*` on `Nat`.** R010 fixes the operators to `Int` and `Number`;
  admitting `Nat` is a language change under R076 and would leave `-`
  asymmetric. (Design 117 later made that change for `+` and `*`.) `as integer` makes `call as integer(value: count) + 1` writable
  today, and `natural sum` and `natural product` keep a `Nat` result where one
  is wanted.
- **A fifth rounding mode (`NearestTiesAway`).** It changes Core's
  `RoundingMode` and the existing `round number` kernel; nothing here needs it,
  and the monetary domain that does can propose it with its currency policy.
- **A constant-cost classification of Float64.** It would answer the same
  four-way question as `exact number` with a second vocabulary; the finite case
  of `exact number` is bounded and cheap.
- **Float64 spellings: parsing and formatting.** Design 72 owns them as a later
  cut in `Rava.String`, beside its spelling grammar and `NumberBase`, once this
  note's Float64 profile and bounds are fixed; this note gives that cut `exact
  number` as its exact input.
- **Complex numbers, hyperbolic functions, gamma and error functions.** No
  program in the evidence base needs them, and each adds a function whose bound
  must be measured separately.
- **Overloaded statistics on `List of Int`.** Bundled Rava functions cannot
  share a name across carriers; a query with `as
  number` converts.
- **A `most frequent values` over Float64.** It needs an equality policy for
  NaN and signed zero that no other operation here establishes.
- **Weighted statistics, covariance, correlation, histograms and quantile
  sets.** They compose from the operations here or belong to numerical packages
  (VAL-07).
- **Float64 rounding operations** (`floor`, `ceiling` on Float64). Convert with
  `exact number`, round exactly, convert back; the two conversions state the
  precision loss explicitly.
- **A shifted or Welford variance.** The two-pass algorithm keeps its true bound
  in the annex, including the mean-error term; a better-conditioned algorithm is
  a separate decision once a program needs it.
- **Random sampling and distributions.** VAL-06 owns the Random authority.
- **Interval or arbitrary-precision floating point.** Design 53 keeps Float64 as
  the only approximate carrier.
- **New syntax.** Every operation is a labelled call and every type a record or
  variant; nothing here needs a form the grammar lacks.

## Changes to earlier records

Change 2 is made: LIBRARY §2 and R010 have `as integer`. Change 1's sentence is not yet in
Design 53 or LIBRARY §2, although `Rava.Mathematics` follows it.

1. **[Design 53](53-values-and-cost-contracts.md) §4, Float64 domains.** The
   sentence "division by zero and invalid numeric domains remain typed
   operation failures" becomes: "Division by zero and invalid numeric domains
   remain typed operation failures on `Int`, `Nat` and `Number`. A Float64
   operation is total on binary64 and declares, per operation, the IEEE 754
   non-finite result it returns outside its real domain, which is a value and
   not a declared failure; `exact number` is the typed boundary where a
   non-finite value becomes `NonFiniteIssue`." The same sentence joins the
   Float64 paragraph of LIBRARY §2. It is the R011 reading for Float64; the
   reason is in decision 6 and the alternative in the exclusions. With one
   condition: NaN and the infinities print visibly once Float64 spellings exist (Design 72's later
   cut), never as the bare word `Float64`.
2. **LIBRARY §2 and SPECIFICATION R009, under R076: the Core `as
   integer(value: Nat) -> Int`.** LIBRARY §2's numeric primitive table gains
   the row, and R009 gains one sentence, with an R076 revision note: `as
   integer` is the lossless conversion from `Nat` to `Int`. The reason is in
   decision 3. The conversion stays explicit at every use; no implicit widening.

## Consequences

| Location | Change |
| --- | --- |
| `docs/spec/v0.1/LIBRARY.md` §2, `SPECIFICATION.md` R009, `docs/design/53-values-and-cost-contracts.md` §4 | The two changes above. |
| `docs/spec/v0.1/STANDARD-LIBRARY.md` | New sections for `Rava.Mathematics` and `Rava.Statistics`: types, operation tables, absence, failure, the `approximate` naming rule and the Float64 domain policy, limits and the `libm` identity. |
| `stdlib/Rava/Mathematics.rava`, `stdlib/Rava/Statistics.rava` | New module sources: the types above, kernel wrappers and the annex §10 bodies. |
| `stdlib/modules.json` | Two entries; `Rava.Statistics` depends on `Rava.Mathematics` and `Rava.List`. |
| `stdlib/bridge-signatures.json` | The `Rava.Mathematics` and `Rava.Statistics` module entries of decision 12 and annex §12. |
| `stdlib/bridge-sources.json` | `crates/rava-core/src/mathematics.rs` and `crates/rava-runtime/src/mathematics.rs`. |
| `stdlib/bridge-dependencies.json` | The `libm`, `num-integer` and `num-rational` rows of decision 13. |
| `crates/rava-core/src/collections.rs`, new `crates/rava-core/src/mathematics.rs` | 43 `CollectionOp` variants in the two blocks and the descriptor tables for both modules in the shape of `strings.rs`; the `as integer` prelude operation. |
| `crates/rava-compiler/src/elaboration/primitives.rs`, `normalize/prelude.rs` | `as integer` signature and lowering (the wrapper's value). |
| `Cargo.toml` (workspace), `crates/rava-runtime/Cargo.toml`, `Cargo.lock` | `libm = "=0.2.16"` (default features; `arch` on, no `force-soft-floats`) and `num-integer = "=0.1.47"` as direct dependencies; both already in the local registry cache, so no download. |
| New `crates/rava-runtime/src/mathematics.rs` | The 43 kernels, run in the collection family with the ticks of decision 11: the two-stage power check, Neumaier summation with the non-finite rule, the NaN scan and sort-scratch accounting, the exact midpoint and interpolation. |
| `crates/rava-reference`, `crates/rava-codegen` | Dispatch of the two blocks through the shared kernels; no separate implementation. |
| The diagnostic catalog | Projectors for `WholeNumberIssue`, `RoundingIssue`, `NonFiniteIssue` and `QuantileIssue` (identities only). No new budget resource: the kernels raise `integer bit length`, `integer multiplication work bits`, `collection entries`, `collection temporary bytes`, the managed value and heap budgets and `execution step`, and the Rava bodies add `rational intermediate work bits` through Core arithmetic. |
| `tools/verification/numeric_oracle.py` (new), `tools/verification/fixtures/float64-functions.json` (new), `qualify_stdlib.py` | The oracle and fixture of decision 13 and the annex §11; the campaign's bit comparison and per-function maximum-ulp report. |
| Third-party notices | `libm` 0.2.16 MIT notice and provenance in the release payload. |
| `examples/packages/mathematics-check/` | The check package with the stand-in modules removed: the four example programs, the workaround and the harness, with `[standard] modules = ["Rava.Mathematics", "Rava.Statistics"]`. |
| `examples/standard/mathematics/` | The per-operation programs of the tests below, with recorded output. |

## Tests

Each test names the decision it checks. Every case runs on both engines and both
targets; Float64 cases record the SHA-256 of the concatenated result bits per
target, so identity is a comparison of two hashes. Each test is a set of Rava
programs under `examples/standard/mathematics/`, one per operation, which are
the executable examples the annex's verification field promises.

1. **Naturals (2, 3).** `as integer` of 0, 1 and 2¹⁰⁰ equals the `Int`; `as
   natural` then `as integer` is the identity on every non-negative `Int`;
   `natural sum` and `natural product` agree with `Int` arithmetic on (0, 0),
   (1, 2⁶⁴) and (2¹⁰⁰, 2¹⁰⁰); `natural difference` of (5, 3) is 2, of (3, 3) is
   0, of (3, 5) is `imperfect with RangeIssue.Negative`.
2. **Integer division (4).** For every policy and every sign combination of
   dividend and divisor with magnitudes in {1, 2, 3, 7, 2⁶⁴, 2⁶⁴ + 1}:
   `quotient × divisor + remainder = dividend` and the remainder satisfies the
   policy (`TowardZero`: the dividend's sign or zero; `Floor`: the divisor's
   sign or zero; `NonNegativeRemainder`: in `[0, |divisor|)`); `(-7, 2)` is
   `(-4, 1)` under `Floor`, `(-3, -1)` under `TowardZero`, `(-4, 1)` under
   `NonNegativeRemainder`, and `(-7, -2)` is `(3, -1)`, `(3, -1)`, `(4, 1)`; a
   zero divisor is `DivisionByZero` for every policy and every dividend,
   including zero.
3. **Magnitudes and powers (4, 11).** `gcd(0, 0) = 0`, `gcd(-12, 18) = 6`,
   `lcm(0, 5) = 0`, `lcm(4, 6) = 12`, `lcm(-4, 6) = 12`; `lcm(2^600000 · 3,
   2^600000 · 5)` succeeds with 600,004 bits although the operands' product
   would exceed the budget, and `lcm(2^600000, 3^400000)` (a 1,233,986-bit
   result) faults on `integer multiplication work bits` at the `*` pre-check,
   before its one multiplication, as `*` would; `integer power` with base 0, ±1 and
   any exponent, `0^0 = 1`, `2^1000` against the oracle; `integer square root`
   of 0, 1, 2, 2⁶⁴ − 1, 2⁶⁴ and 10¹⁰⁰ equals ⌊√n⌋ from the oracle; `2^1048575`
   succeeds with 1,048,576 bits; `2^1048576` and `3^1048576` fault with a
   multiplication counter of zero; `3^661000` (1,047,661 bits) succeeds and
   `3^662000` faults on `integer multiplication work bits` at its last
   multiplication with no product beyond the budget formed; in every fault case the inputs are unchanged and the heap is
   at its pre-call level; `number power` of `(1/3)^1048576` faults before any
   multiplication on the denominator's first-stage bound, the numerator ±1
   having skipped both stages.
4. **Rational operations (5).** `numerator`/`denominator` of 0.1, −3/2 and 4
   are (1, 10), (−3, 2), (4, 1), the second of each pair a `Nat`; `number
   power` of `(2/3)^-3` is 27/8,
   `(-2/3)^-3` is −27/8 with denominator 8, `0.0^0` is 1, `0.0^-1` is
   `DivisionByZero`; `whole number` of 4/2 is 2 and of 1/3 is
   `FractionalNumber`; `round to integer` of ±2.5 and ±3.5 under all four modes
   matches `round number` with zero places; `round to multiple` of 9.53 by 0.05
   is 191/20, by 0.25 is 19/2, by 0.0 and by −0.05 is `NonPositiveMultiple`.
5. **Float64 arithmetic and conversion (6).** Subtraction, multiplication,
   division and negation on the pairs (1, 3), (MAX, MAX), (1, 0), (0, 0),
   (−0, 0), (∞, ∞), (NaN, 1) equal the oracle's binary64 results bit for bit,
   with `approximate subtract(of: 1, minus: 3)` = −2 and `approximate
   divide(dividend: 1, divisor: 0)` = +∞ fixing the label roles; `approximate
   compare` gives `Equal` for (−0, +0), absent whenever NaN is present, and
   agrees with the sign of the exact difference otherwise; `exact number` of 0.1
   is 3602879701896397/2⁵⁵, of 2⁻¹⁰⁷⁴ is that exact rational, of MAX is that
   exact integer, of −0.0 is 0, and of each non-finite value is its case;
   `approximate` then `exact number` is the identity on every binary64-exact
   `Number`.
6. **Functions, bounds and identity (7, 13).** For each of the fifteen
   functions: the C99 Annex F special cases (zeros, infinities, NaN, exact
   powers, `approximate power(x, 0)`, `approximate power(1, NaN)`); the
   fixture's 20,000 inputs per function compared bit for bit, with the measured
   maximum ulp error recorded in the acceptance record, exactly 0.5 for
   `approximate square root` and `approximate cube root`, and within the 1 ulp
   acceptance threshold for the other thirteen; the two-target result hashes
   equal; native and reference hashes equal; `approximate pi()` and
   `approximate euler number()` equal `0x400921FB54442D18` and
   `0x4005BF0A8B145769`.
7. **Exact statistics (2, 8, 10).** Median of odd and even counts, including
   duplicates and negatives; `median` of `[10, 40, 20, 30]` is 25; `most
   frequent values` of `[1, 2, 2, 3, 3]` is `[2, 3]`, of `[3, 1, 2]` is
   `[1, 2, 3]`, of `[5, 4, 5]` is `[5]` and of the empty list is `[]`;
   population and sample variance of `[1, 2, 3, 4]` are 5/4 and 5/3; sample
   variance of one value is absent; every policy at 0, 1/2, 0.9 and 1 on
   `[10, 20, 30, 40]` against hand values (`Linear` at 0.9 is 37 and at 0.25 is
   35/2, `Lower` 30, `Higher` 40, `NearestRank` at 0.5 is 20 and at 0 is 10);
   points −0.1 and 1.1 are `PointOutsideUnitInterval` before any element
   comparison or sort (an element-comparison counter proves it); the empty list
   is `perfect with absent` for every policy; an `Int` list converted by query
   agrees with `average`.
8. **Approximate statistics (9, 10).** `approximate total` of `[1e16, 1, −1e16]`
   is exactly 1, of `[+∞, 1.0]` is +∞, of `[1e308, 1e308]` is +∞, of
   `[1e308, 1e308, −1e308, −1e308]` is +∞ (once the running sum overflows it
   stays infinite, as IEEE addition does), of `[+∞, −∞]` is NaN, and of the
   empty list is +0.0; `approximate average` and `approximate variance` of
   `[+∞, 1.0]` are +∞ and NaN; well-conditioned lists of 1, 2, 64 and 4,096
   values spanning 2⁻⁵⁰ to 2⁵⁰ satisfy the annex's bounds against the oracle;
   `approximate variance` of `[2^53, 2^53 + 2]` is 2 against an exact 1 and
   satisfies the annex's bound with its mean-error term; a NaN element makes
   every result NaN; `approximate median` of `[−0.0, 0.0]` and of
   `[0.0, −0.0]` is +0.0, of `[MAX, MAX]` is MAX, of `[−MAX, MAX]` is +0.0, of
   `[−∞, MAX]` is −∞; `approximate quantile` `Linear` at 0, 1/2 and 1 on
   `[−MAX, MAX]` is −MAX, +0.0 and MAX; `approximate minimum` of `[0.0, −0.0]`
   is +0.0 (first of equals); empty input is absent; the handles and the sort
   vector are charged as `collection temporary bytes` and released, and with
   `RAVA_MAX_HEAP_BYTES` set so that a list of `n` values fits but fewer than
   `16n` further bytes remain, `approximate median` faults on that resource with
   the heap budget's limit evidence and inputs intact.
9. **Cost (11).** Work counters for gcd and division grow at most quadratically
   in bit length over 64, 1,024, 16,384 and 262,144 bits; `integer power` work
   grows with result bits, not with the exponent's magnitude; exact `median` on
   n = 64, 128, 256, 512 shows `n log n` comparisons plus the walks the annex
   states; `most frequent values` on n distinct values does n one-cell prepends
   and no spine walk, its spine allocation growing linearly over n = 64, 128, 256,
   512; `variance` of 64 values `1/pₖ` over the first 64 primes shows the
   intermediate bit length growing with `B` (the reduced sum's denominator is
   the 64-prime product) while the same 64 values over one denominator stay at
   `b + 6` bits, and with `RAVA_MAX_BITS` set to 2,048 the 4,096 values `1/k`
   for `k` from 1 to 4,096 (reduced sum denominator of 5,922 bits) fault on
   `integer bit length` inside `average` with inputs intact; Float64 `median`
   shows the `8n`-byte handle reservation and one `8n`-byte sort reservation;
   no operation retains the input in its result graph. Ticks: each
   `Rava.Mathematics` kernel's ticks match decision 11 (seven for `divide
   integers`, four for `natural sum`); with `RAVA_MAX_VALUES` and
   `RAVA_MAX_HEAP_BYTES` raised, `approximate quantile` and `approximate total`
   over 1,048,576 values return with exactly `3n + 1` traversal ticks plus
   their result's, and no work fault; with `RAVA_MAX_STEPS` below that count
   the call faults on `execution step` with inputs intact.
10. **Bridge and delivery (1, 12, 13).** Design 75 tests 1–4 and 8 run over
    this note's entries, rows and modules. In addition: `Rava.Statistics`'s
    source calling `_rava_list_prepend` directly is refused; a project function
    named `_rava_mathematics_approximate_sine` is an ordinary function; the 43
    entries validate with their codes in the two blocks, `lowering` `kernel`
    and `visibility` `public`, and the type entries are exactly the seven of
    decision 12; admitting `Rava.Statistics` alone admits `Rava.Mathematics`
    and `Rava.List`; the build fails when the `libm`, `num-integer` or
    `num-rational` row disagrees with `Cargo.lock`; the extracted release runs
    the four example programs after the source directory is removed.
11. **Reproducibility (Examples).** The same programs, in `examples/packages/mathematics-check/`
    with the real modules admitted, print the stated outputs of all four
    examples, Failure and Triangle included, on both engines and both targets.
