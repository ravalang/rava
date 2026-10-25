# Design 71 — Operation records

**Status:** The operation records of [Design 71](../71-mathematics-and-statistics.md),
implemented. The kernel codes in the tables below are the ones proposed here;
[Design 118](../118-stdlib-after-rc3.md) assigned codes 238–270 (Mathematics) and 271–278
(Statistics) in this table order, and replaced the oracle of §11 with an MPFR oracle.
Signatures are contract notation. `X<A,B>` is source
`X of (A, B)`. Every operation below carries the library's fourteen-field operation
record: section 1 states the eleven fields that all of them share, and the
tables give the three that differ per operation (signature and meaning, absence
and failure, cost) together with kind, provisional code, the reason for a kernel,
and any limit.

## 1. The shared record

| Field | Shared content |
| --- | --- |
| Identity | Owning module as tabled (`Core`, `Rava.Mathematics` or `Rava.Statistics`); capability VAL-04; introduced in language version 0.0.1, with the release recorded in STANDARD-LIBRARY.md; supported profiles macOS arm64 and Linux arm64 GNU, native and reference engines. |
| Signature | Exact labels and types as tabled; effect set `[]`; no generic parameters and no `supports` constraint. Every operation whose result is Float64 is named `approximate <name>` (Design 71 decision 6). |
| Meaning | Arguments evaluate once in written order; the result depends only on the argument values; repeated calls give equal values (bit-equal for Float64); no observable state changes. |
| Origin/configuration | Caller values only. No default, environment, locale, clock, grant or manifest input; no policy is read from anywhere but the labelled argument that names it. |
| Absence | As tabled. Empty lists are valid values of a known element type; no operation treats an empty input as an error. |
| Failure | As tabled; every reason family is closed and nullary. Operations without an `Outcome` result have no declared failure. |
| Execution faults | Exhausting the `integer bit length`, `integer multiplication work bits`, `rational intermediate work bits`, `collection entries`, managed value, managed heap (including its `collection temporary bytes` accounting for element handles and sort scratch) or execution-step budgets (each with a host setting, Design 75 decision 5) is an R011 execution fault with the existing limit evidence; the kernels have no per-call work maximum, and their ticks (Design 71 decision 11) count toward the step budget; inputs are preserved and partial allocations released. An invalid private Float64 or Number representation reaching a kernel is an implementation fault. |
| Authority/privacy | Inapplicable: pure value operations require no grant. Default evidence discloses operation and case identities only; argument values, list contents and results are protected payloads. |
| Ownership/lifecycle | Inputs are immutable and shared; results are new immutable values or shared elements of the input list (`most frequent values`, `median` of odd counts, `quantile` under `Lower`, `Higher` and `NearestRank`); no affine value can occur in a numeric list, so no ownership transfers. |
| Cancellation/commit | Inapplicable: no external work, deadline clock or commitment. |
| Cost | As tabled, with `b` the larger operand bit length (numerator or denominator for a Number), `M(b)` the `num-bigint` 0.4.8 multiplication cost (at most `O(b²)`), `n` the list size, `C(b)` one rational comparison (`O(M(b))`), and `B` the bit length of the reduced exact sum of a list: at most `b + log₂ n` when the denominators share one denominator and up to `n · b` when they are pairwise coprime. Managed tracing is reported separately. |
| Interoperability | Int and Number use the existing tagged big-integer/rational value table; Float64 is the existing opaque binary64 storage; kernel results are validated and published as complete values; native and reference execution call the same Rust kernel, so parity holds by construction and is tested. The database design's private finite-bits hooks are untouched: `approximate` and `exact number` are the public conversions. |
| Compatibility | Names, labels, types, cases, ordering, absence/failure behaviour and the cost statements here are the public API under the language-version rules (R076); the Float64 bit-identity claim is part of the API for the two qualified targets and must be re-qualified before a third; the correctly rounded bound of `approximate square root` and `approximate cube root` is a promise, and for the other thirteen functions the obligation is the maximum error measured on the fixture of section 11 and recorded with its hash in the acceptance record. |
| Verification/docs | Each operation has an executable example: the per-operation program of the design note's tests, recorded under `examples/standard/mathematics/`, together with the four example programs of the note; valid/invalid cases, limit cases, both-engine and both-target evidence and the caller-facing explanation in STANDARD-LIBRARY; the case matrix is in the design note's tests. |

Kind `kernel` means a wrapper in the module source that calls the private bridge
name `_rava_mathematics_<operation>` or `_rava_statistics_<operation>`, with the
reason for the kernel from Design 71 decision 2 stated in the row; kind `Rava`
means the body in section 10 is the definition. Codes are the provisional blocks
[Design 75](../75-shared-foundations-of-the-bundled-library.md) decision 2
allocates to this note, 211–245 for `Rava.Mathematics` and 246–253 for
`Rava.Statistics`, in table order; Design 118 assigned the final codes, keeping the order.

## 2. Core

| Signature | Kind | Meaning | Absence / failure | Cost |
| --- | --- | --- | --- | --- |
| `as integer(value: Nat) -> Int` | prelude intrinsic | The same integer as an `Int`; the inverse of `as natural` on its perfect results. | None. | Constant wrapper work; the value is shared. |

## 3. Rava.Mathematics — naturals

| Signature | Kind / code | Meaning | Absence / failure | Cost |
| --- | --- | --- | --- | --- |
| `natural sum(of: Nat, and: Nat) -> Nat` | kernel 211: totality the language cannot state (a Rava body passes through `as natural`) | Exact sum. | None. | `O(b)`. |
| `natural product(of: Nat, and: Nat) -> Nat` | kernel 212: same reason | Exact product. | None. | `O(M(b))`; the result has at most `2b` bits and is subject to the multiplication budget as `*` is. |
| `natural difference(of: Nat, minus: Nat) -> Outcome<Nat,RangeIssue>` | Rava | `as natural` of the integer difference `of − minus`. | `minus > of`: `imperfect with RangeIssue.Negative`, Core's existing case. `ZeroPosition` and `OutOfRange` are unreachable from this operation, exactly as from `as natural`; callers cover them with `otherwise`. | `O(b)`; one subtraction and one checked conversion. |

## 4. Rava.Mathematics — exact integers

| Signature | Kind / code | Meaning | Absence / failure | Cost and limits |
| --- | --- | --- | --- | --- |
| `absolute integer(of: Int) -> Int` | Rava | `of` when non-negative, otherwise `0 − of`. | None. | `O(b)`; the result shares storage when unchanged. |
| `integer sign(of: Int) -> Sign` | Rava | `Negative` below zero, `Zero` at zero, `Positive` above. | None. | Two comparisons, `O(b)`. |
| `divide integers(dividend: Int, divisor: Int, policy: DivisionPolicy) -> Outcome<IntegerDivision,ArithmeticIssue>` | kernel 213: bit-length work | Quotient and remainder with `quotient × divisor + remainder = dividend`. `TowardZero`: quotient rounded toward zero, remainder has the dividend's sign or is zero (`Integer::div_rem`). `Floor`: quotient rounded toward negative infinity, remainder has the divisor's sign or is zero (`Integer::div_mod_floor`). `NonNegativeRemainder`: remainder in `[0, |divisor|)`; take the floor pair `(q, r)`; when `r < 0`, which is possible only for a negative divisor, the result is `(q + 1, r + |divisor|)`, otherwise `(q, r)`; for `(−7, −2)` the floor pair `(3, −1)` becomes `(4, 1)`, and `4 × (−2) + 1 = −7`. | Zero divisor: `imperfect with ArithmeticIssue.DivisionByZero`, for every policy and dividend, before any work. | `O(b²)` division plus one `O(b)` adjustment; two new values. |
| `greatest common divisor(of: Int, and: Int) -> Nat` | kernel 214: bit-length work | The non-negative gcd; `gcd(0, 0) = 0`; `gcd(x, 0) = |x|`. | None. | `O(b²)`: the gcd of `num-bigint` 0.4.8 through the `num-integer` 0.1.47 `Integer` trait. |
| `least common multiple(of: Int, and: Int) -> Nat` | kernel 215: totality (a Rava body would get `(|of| / gcd) × |and|` back as a `Number`) | `(|of| / gcd(of, and)) × |and|`, the form `Integer::lcm` computes; zero when either operand is zero. The operands' product is never formed. | None. | `O(b²)` gcd and division, then one multiplication whose only product is the result; the `*` pre-check (`bits(x) + bits(y)` beyond the budget plus one) and the publication check, both on `integer bit length`, apply to that product alone, so the operation faults exactly when its result would exceed the budget, never on `|of × and|`. |
| `integer power(base: Int, exponent: Nat) -> Int` | kernel 216: bit-length work | `base` to the `exponent`; `0^0 = 1`; `(−1)^k` alternates. | None. Two-stage limit for `|base| ≥ 2` with `b` the bit length of `|base|`: before any multiplication the kernel faults on `integer bit length` when `exponent × (b − 1) + 1`, formed in arbitrary precision, exceeds the budget (1,048,576 by default); then each square or multiply runs the existing `*` check (fault when `bits(x) + bits(y)` exceeds the budget plus one) and the existing publication check (fault when the product's bits exceed the budget). Bases 0 and ±1 skip both stages. | Square-and-multiply: `O(M(r))` with `r` the result bits; at most `⌈log₂(exponent + 1)⌉` intermediate values, released as they are superseded. |
| `integer square root(of: Nat) -> Nat` | kernel 217: bit-length work | `⌊√of⌋`. The input type excludes the negative domain; the name keeps the established term although the carrier is `Nat`. | None. | Newton iteration (`Roots::sqrt` of `num-integer` 0.1.47, implemented by `num-bigint` as Brent–Zimmermann algorithm 1.13 from an estimate of the top bits): `O(log b)` steps of one `O(b²)` division each, `O(b² log b)`; constant for inputs that fit in 64 bits. |

## 5. Rava.Mathematics — exact rationals

| Signature | Kind / code | Meaning | Absence / failure | Cost and limits |
| --- | --- | --- | --- | --- |
| `absolute number(of: Number) -> Number` | Rava | `of` when non-negative, otherwise `0.0 − of`. | None. | `O(b)`. |
| `number sign(of: Number) -> Sign` | Rava | Sign of the reduced numerator. | None. | `O(b)`. |
| `numerator(of: Number) -> Int` | kernel 218: private representation | The numerator `p` of the reduced form `p/q`, `q > 0`, sign carried by `p`. | None. | `O(b)`: copies `p` into one new `Int` value, because a `Number` holds its pair inside one rational value. |
| `denominator(of: Number) -> Nat` | kernel 219: private representation | The denominator `q ≥ 1` of the reduced form, a magnitude; `as integer` brings it into arithmetic. | None. | `O(b)`: copies `q` into one new integer value inside the `Nat` record. |
| `number power(base: Number, exponent: Int) -> Outcome<Number,ArithmeticIssue>` | kernel 220: bit-length work | `base` to the `exponent`; `0.0^0 = 1`; a negative exponent inverts: the pair is swapped and the sign moved to the numerator so the denominator stays positive. | Zero base with negative exponent: `imperfect with ArithmeticIssue.DivisionByZero`, before any work. | The numerator is powered first, then the denominator, each with `|exponent|` under the two-stage limit of `integer power`, so a fault names the component that reached the limit first; the result is constructed without reduction (`Ratio::new_raw`), valid because the powered pair of a coprime pair is coprime. |
| `whole number(value: Number) -> Outcome<Int,WholeNumberIssue>` | Rava | The numerator when the denominator is one. | Denominator not one: `imperfect with WholeNumberIssue.FractionalNumber`. | Constant plus one comparison. |
| `round to integer(value: Number, mode: RoundingMode) -> Int` | kernel 221: bit-length work | The integer selected by the mode: `TowardZero` truncates, `Floor` and `Ceiling` as named, `NearestTiesEven` to the nearest with ties to the even integer. Equal to `whole number` of `round number` with zero places. | None. | `O(b²)` one division; one new value. |
| `round to multiple(value: Number, multiple: Number, mode: RoundingMode) -> Outcome<Number,RoundingIssue>` | Rava | `round number(value / multiple, 0, mode) × multiple`. | `multiple ≤ 0.0`: `imperfect with RoundingIssue.NonPositiveMultiple`; the zero case is detected by the division's `DivisionByZero`, the negative case by comparison after it. | Two rational operations and one rounding, `O(b²)`; three intermediate values. |

## 6. Rava.Mathematics — Float64

Every Float64 operation is total on binary64, including the non-finite values,
and every result is the round-to-nearest-even binary64 value of the algorithm
named here. No operation reads or changes a rounding mode or floating-point
environment. Results are bit-identical on both qualified targets and both
engines (Design 71 decision 7). Every Float64 operation is a kernel because
Float64 has no language arithmetic; `exact number` additionally reads the
private bits.

### Arithmetic, comparison and conversion

| Signature | Code | Meaning | Absence / failure | Cost |
| --- | --- | --- | --- | --- |
| `approximate subtract(of: Float64, minus: Float64) -> Float64` | 222 | IEEE 754 `of − minus`. | None. | Constant; one new value. |
| `approximate multiply(left: Float64, right: Float64) -> Float64` | 223 | IEEE 754 `left × right`. | None. | Constant. |
| `approximate divide(dividend: Float64, divisor: Float64) -> Float64` | 224 | IEEE 754 `dividend ÷ divisor`; `x ÷ ±0` is `±∞` for nonzero `x` and NaN for zero. | None. | Constant. |
| `approximate negate(of: Float64) -> Float64` | 225 | Sign flipped, including on zero, infinity and NaN. | None. | Constant. |
| `approximate absolute(of: Float64) -> Float64` | 226 | Sign cleared. | None. | Constant. |
| `approximate compare(left: Float64, right: Float64) -> Option<Comparison>` | 227 | `Less`, `Equal` or `Greater` under IEEE ordering; `−0.0` equals `+0.0`; `−∞` is less than every finite value. | Either operand NaN: absent. | Constant. |
| `exact number(value: Float64) -> Outcome<Number,NonFiniteIssue>` | 228 | The exact rational `m × 2^e` of a finite value; `−0.0` gives `0`. Matching this outcome is the classification of a Float64. | NaN: `NotANumber`; `+∞`: `PositiveInfinity`; `−∞`: `NegativeInfinity`. | Constant: decode the integer significand `m` and exponent `e`; shift the trailing zero bits of `m` into `e`; when `e ≥ 0` the pair is `(m · 2^e, 1)`, otherwise `(m, 2^−e)`, built with `Ratio::new_raw` without a gcd, coprime because `m` is odd or `e` is non-negative; at most 53 numerator bits and a power-of-two denominator up to `2^1074`. |

### Functions

`libm` 0.2.16 supplies each routine named in the third column; the origin is the
FreeBSD msun port unless stated. The domain column gives the real domain; outside
it the result is the IEEE value in the fourth column (decision 6's amendment of
Design 53 §4). Bound is the maximum error against the exact real result for
finite inputs, in units in the last place: 0.5 means correctly rounded, a
promise by construction for the two functions that carry it. Bounds for the
other thirteen functions are measured, not proven: 1 is the acceptance
threshold, and the value the API carries is the maximum measured on the fixture
of section 11, recorded per function in the acceptance record.

| Signature | Code | `libm` routine | Real domain and non-finite results | Bound |
| --- | --- | --- | --- | --- |
| `approximate square root(of: Float64) -> Float64` | 229 | `sqrt` (aarch64 `fsqrt`) | `[0, ∞)`; negative gives NaN, `−0.0` gives `−0.0`, `+∞` gives `+∞`, NaN gives NaN. | 0.5 |
| `approximate cube root(of: Float64) -> Float64` | 230 | `cbrt` (CORE-MATH port, correctly rounded) | All reals; infinities and zeros keep their sign; NaN gives NaN. | 0.5 |
| `approximate exponential(of: Float64) -> Float64` | 231 | `exp` | All reals; overflow gives `+∞`, `−∞` gives `+0.0`, underflow gives a subnormal or `+0.0`. | 1 |
| `approximate natural logarithm(of: Float64) -> Float64` | 232 | `log` | `(0, ∞)`; `±0.0` gives `−∞`, negative gives NaN, `+∞` gives `+∞`. | 1 |
| `approximate binary logarithm(of: Float64) -> Float64` | 233 | `log2` | As `approximate natural logarithm`; exact on powers of two. | 1 |
| `approximate decimal logarithm(of: Float64) -> Float64` | 234 | `log10` | As `approximate natural logarithm`. | 1 |
| `approximate power(base: Float64, exponent: Float64) -> Float64` | 235 | `pow` | C99 Annex F.10.4.4: `power(x, ±0) = 1` for every `x` including NaN, `power(1, y) = 1` for every `y` including NaN, a negative base with a non-integer exponent gives NaN, overflow gives `±∞`. | 1 |
| `approximate sine(of: Float64) -> Float64` | 236 | `sin` | All finite reals with exact argument reduction; `±∞` gives NaN. | 1 |
| `approximate cosine(of: Float64) -> Float64` | 237 | `cos` | As `approximate sine`. | 1 |
| `approximate tangent(of: Float64) -> Float64` | 238 | `tan` | As `approximate sine`; no finite binary64 reaches a pole exactly. | 1 |
| `approximate arc sine(of: Float64) -> Float64` | 239 | `asin` | `[−1, 1]`; outside gives NaN; `±∞` gives NaN. | 1 |
| `approximate arc cosine(of: Float64) -> Float64` | 240 | `acos` | `[−1, 1]`; outside gives NaN. | 1 |
| `approximate arc tangent(of: Float64) -> Float64` | 241 | `atan` | All reals; `±∞` gives `±π/2`. | 1 |
| `approximate arc tangent of ratio(numerator: Float64, denominator: Float64) -> Float64` | 242 | `atan2` | All pairs; the signed quadrant angle of `numerator/denominator` with the C99 zero and infinity rules (`atan2(±0, −0) = ±π`). | 1 |
| `approximate hypotenuse(of: Float64, and: Float64) -> Float64` | 243 | `hypot` | `√(of² + and²)` without intermediate overflow or underflow; an infinite operand gives `+∞` even beside NaN. | 1 |
| `approximate pi() -> Float64` | 244 | constant | The binary64 nearest to π (`0x400921FB54442D18`). | exact |
| `approximate euler number() -> Float64` | 245 | constant | The binary64 nearest to e (`0x4005BF0A8B145769`). | exact |

Each function is constant work and allocates one value.

## 7. Rava.Statistics — exact

`Rava.Statistics` imports `Rava.Mathematics as Math` and `Rava.List as Lists`
(Design 71 decision 1). The mean is Core `average`; extrema are Core `minimum`
and `maximum`. `n` is the list size. All four are Rava definitions (section 10).

| Signature | Meaning | Absence / failure | Cost |
| --- | --- | --- | --- |
| `median(in: List<Number>) -> Option<Number>` | Sort ascending (stable); odd `n` gives the middle value, even `n` the exact `average` of the two middle values. | Empty: absent. No failure. | `O(n log n · C(b))` sort with linear scratch, then one walk of at most `n/2 + 1` steps for odd `n` and two walks totalling at most `n + 1` steps for even `n`, plus for even `n` one rational average of two elements, on operands of at most `2b + 1` bits; the list's sum is never formed. |
| `most frequent values(in: List<Number>) -> List<Number>` | Every value whose count equals the maximum count, ascending, each once. | Empty: `[]`. No failure. | Sort descending plus one pass with one `Lists.prepend` (one cell sharing the tail) per tying value and a fresh one-cell list per new best, so the ascending result needs no reverse; result spine at most `n` nodes, elements shared; no append; run counters are `Int`. |
| `variance(in: List<Number>, policy: VariancePolicy) -> Option<Number>` | With mean `m` = `average`: `Σ(xᵢ − m)² / n` for `Population`, `/ (n − 1)` for `Sample`. | Empty: absent (at `average`). `Sample` with `n = 1`: absent (the division by zero is the detection). No failure. | Two traversals; the mean and every deviation `xᵢ − m` reach `B` bits and their squares `2B`, with `B` up to `n · b` for pairwise coprime denominators; `O(n · M(B))` plus one `O(M(2B))` division; exhaustion is an `integer bit length` fault at the first sum, deviation or square whose reduced value exceeds the budget, inside `average` or the second pass, with inputs intact. |
| `quantile(in: List<Number>, at: Number, policy: QuantilePolicy) -> Outcome<Option<Number>,QuantileIssue>` | `at` in `[0, 1]` checked first, then the empty list. Sort ascending; `h = (n − 1) × at`. `Linear`: `x[⌊h⌋] + (h − ⌊h⌋) × (x[⌊h⌋+1] − x[⌊h⌋])`, or `x[⌊h⌋]` when no next value exists. `Lower`: `x[⌊h⌋]`. `Higher`: `x[⌈h⌉]`. `NearestRank`: `x[max(⌈at × n⌉, 1) − 1]`. Indexes are zero-based positions in the sorted list. | Point outside `[0, 1]`: `imperfect with PointOutsideUnitInterval` after the two comparisons of `at` and before any element comparison or sort. Empty: `perfect with absent` before any sort. | Sort plus one or two walks of at most `n` steps; `Linear` adds one interpolation on two elements and the point, operands of at most `2b + bits(at) + log₂ n` bits; the list's sum is never formed. |

## 8. Rava.Statistics — approximate

All are kernel operations on `List<Float64>` (Float64 has no language
arithmetic and the algorithm fixes the bits). Traversal is list order. Each of
`approximate median`, `approximate quantile`, `approximate minimum` and
`approximate maximum` first scans the list once for NaN and returns NaN before
any sort or reduction, so the sort only ever runs on a totally ordered slice
(with `−0.0` equal to `+0.0`). The summing operations let NaN propagate through
the arithmetic. Infinities follow IEEE arithmetic (`[+∞, −∞]` sums to NaN,
`[+∞, 1.0]` to `+∞`). `u = 2⁻⁵³`.

Each reads its list once through the runtime's list traversal, `3n + 1` ticks
(Design 70 annex §9), and holds the `n` element handles as
`8n` bytes of temporary collection storage; every pass named below runs over
those handles. Its result adds at most six ticks (Design 71 decision 11: four
for the `Float64`, one each for `present` and `perfect`). A call accepts any
list within the `collection entries` ceiling and the memory budgets. The costs
below are beyond that traversal.

| Signature | Code | Algorithm and bound | Absence | Cost |
| --- | --- | --- | --- | --- |
| `approximate total(in: List<Float64>) -> Float64` | 246 | Neumaier compensated summation in list order: running sum `s` and compensation `c`; for each `x`, `t = s + x`; if `|s| ≥ |x|` then `c += (s − t) + x` else `c += (x − t) + s`; `s = t`. Result `s` when `s` is non-finite, otherwise `s + c`; so an overflowed or infinite sum is the naive IEEE sum and never a NaN from `∞ − ∞` in `c` (`[1e308, 1e308]` gives `+∞`, and once `s` is infinite it stays so). For finite results the error is at most `(2u + O(n u²)) · Σ|xᵢ|`. | Empty: `+0.0`. | `O(n)`, constant scratch. |
| `approximate average(in: List<Float64>) -> Option<Float64>` | 247 | `approximate total ÷ n`, `n` converted exactly (lists are far below `2⁵³`). Error `δ` at most `(3u + O(n u²)) · Σ|xᵢ| / n`. | Empty: absent. | `O(n)`. |
| `approximate variance(in: List<Float64>, policy: VariancePolicy) -> Option<Float64>` | 248 | Two passes: `m̂` = `approximate average`; then Neumaier sum (same non-finite rule) of `(xᵢ − m̂)²`, each term two roundings, divided by `n` or `n − 1`. Bound, with `V` the exact variance of the exactly converted inputs and `δ = m̂ − m`: since `Σ(xᵢ − m̂)² = Σ(xᵢ − m)² + nδ²`, the result satisfies `|V̂ − V| ≤ δ² + (6u + O(n u²)) · (V + δ²)` for `Population`, and the same with `δ²` scaled by `n / (n − 1)` for `Sample`. The relative error is small only when the mean is not large relative to the standard deviation: `[2^53, 2^53 + 2]` gives 2 against an exact 1, within the bound (`δ = 1`). The campaign records the measured values. | Empty: absent; `Sample` with `n = 1`: absent. | `O(n)`, constant scratch. |
| `approximate standard deviation(in: List<Float64>, policy: VariancePolicy) -> Option<Float64>` | 249 | `libm` `sqrt` of the variance above; adds at most 0.5 ulp. | As variance. | `O(n)`. |
| `approximate median(in: List<Float64>) -> Option<Float64>` | 250 | NaN scan; copy to an `8n`-byte vector, stable sort by IEEE `<` with `−0.0` equal to `+0.0`; the middle value for odd `n`. For even `n` with middle values `a ≤ b`: when both are finite, the exact rational `(a + b) / 2` of the exactly converted values, converted with round-to-nearest-even through the runtime's rational-to-binary64 conversion (one rounding; it cannot overflow because the midpoint lies between `a` and `b`; `[−0.0, 0.0]` and `[0.0, −0.0]` give `+0.0`, `[MAX, MAX]` gives `MAX`, `[−MAX, MAX]` gives `+0.0`); when either is infinite, IEEE `a + b` (`[−∞, MAX]` gives `−∞`, `[−∞, +∞]` gives NaN). | Empty: absent. | `O(n log n)`; the `8n`-byte sort vector is reserved as temporary collection storage beside the `8n` bytes of handles, `16n` bytes in all, against the managed heap budget (the runtime's `collection_temporary` accounting) before sorting and released before return, so a list too large faults on `collection temporary bytes` with the heap budget's limit evidence and inputs intact; the exact midpoint is constant work on values of at most 1,074 denominator bits. |
| `approximate quantile(in: List<Float64>, at: Number, policy: QuantilePolicy) -> Outcome<Option<Float64>,QuantileIssue>` | 251 | Point checked as in section 7, then the empty list, then the NaN scan and sort as `approximate median`; `h`, `⌊h⌋` and `f = h − ⌊h⌋` computed exactly in rationals. `Lower`, `Higher` and `NearestRank` select as in section 7. `Linear` with neighbours `low = x[⌊h⌋]` and `high = x[⌊h⌋ + 1]`: when `f = 0` or `high` does not exist the result is `low`; otherwise, when both are finite, the exact rational `(1 − f) × low + f × high` of the exactly converted neighbours, converted once with round-to-nearest-even (never overflows, because the exact value lies between `low` and `high`: on `[−MAX, MAX]` the points 0, 1/2 and 1 give `−MAX`, `+0.0` and `MAX`); when either neighbour is infinite, IEEE `low + high`. | Point outside `[0, 1]`: `imperfect with PointOutsideUnitInterval`. Empty: `perfect with absent`. | As median plus constant rational work on values of at most `1,074 + bits(at)` denominator bits. |
| `approximate minimum(in: List<Float64>) -> Option<Float64>` | 252 | NaN scan; smallest under IEEE `<`; between `−0.0` and `+0.0` the first in list order. | Empty: absent. | `O(n)`. |
| `approximate maximum(in: List<Float64>) -> Option<Float64>` | 253 | Largest, symmetric to minimum. | Empty: absent. | `O(n)`. |

## 9. Reason families and evidence

| Family | Owner | Cases | Produced by | Default evidence |
| --- | --- | --- | --- | --- |
| `ArithmeticIssue` (Core) | Core | `DivisionByZero` | `divide integers`, `number power` | Existing projector. |
| `RangeIssue` (Core) | Core | `Negative`, `ZeroPosition`, `OutOfRange` (only `Negative` reachable here) | `natural difference` | Existing projector. |
| `WholeNumberIssue` | `Rava.Mathematics` | `FractionalNumber` | `whole number` | Operation and case identity. |
| `RoundingIssue` | `Rava.Mathematics` | `NonPositiveMultiple` | `round to multiple` | Operation and case identity. |
| `NonFiniteIssue` | `Rava.Mathematics` | `NotANumber`, `PositiveInfinity`, `NegativeInfinity` | `exact number` | Operation and case identity. |
| `QuantileIssue` | `Rava.Statistics` | `PointOutsideUnitInterval` | `quantile`, `approximate quantile` | Operation and case identity; the point is a protected payload. |

`FloatIssue.Overflow` (Core) stays with `approximate`. No family carries a
payload, so Design 55's projectors disclose identities only.

## 10. Rava bodies of the non-kernel operations

These are the module definitions; the design note's Examples say which outputs the bodies
decide.
Helper `number at` walks the sorted list with an `Int` offset; its `absent` result is a real case of the
helper (a negative offset or a list that is too short). Helper `half` is the
one place a count is halved (decision 4): `round to integer` of the count times
`0.5`, so that `median` reads as what it means and no unreachable `imperfect`
arm of a literal division appears in the module. `most frequent values` sorts
descending and prepends with `Rava.List`'s `prepend`, so that the walk yields
the modes ascending with one cell per tying value.

```rava
domain Rava.Mathematics

public def natural difference(of value of Nat, minus other of Nat) ret Outcome of Nat because RangeIssue =
  return call as natural(value: call as integer(value: value) - call as integer(value: other))

public def absolute integer(of value of Int) ret Int =
  return when value < 0 then 0 - value otherwise value

public def integer sign(of value of Int) ret Sign =
  return when value < 0 then Sign.Negative otherwise (when value is 0 then Sign.Zero otherwise Sign.Positive)

public def absolute number(of value of Number) ret Number =
  return when value < 0.0 then 0.0 - value otherwise value

public def number sign(of value of Number) ret Sign =
  return when value < 0.0 then Sign.Negative otherwise (when value is 0.0 then Sign.Zero otherwise Sign.Positive)

public def whole number(value of Number) ret Outcome of Int because WholeNumberIssue =
  when call as integer(value: call denominator(of: value)) is 1
    is true then
      return perfect with call numerator(of: value)
    is false then
      return imperfect with WholeNumberIssue.FractionalNumber

public def round to multiple(value of Number, multiple of Number, mode of RoundingMode) ret Outcome of Number because RoundingIssue =
  when value / multiple
    is imperfect with reason then
      return imperfect with RoundingIssue.NonPositiveMultiple
    is perfect with scaled then
      when multiple < 0.0
        is true then
          return imperfect with RoundingIssue.NonPositiveMultiple
        is false then
          let rounded be call round number(value: scaled, places: 0, mode: mode)
          return perfect with rounded * multiple
```

```rava
domain Rava.Statistics
import Rava.List as Lists
import Rava.Mathematics as Math

def half(of count of Int) ret Int =
  return call Math.round to integer(value: (call as number(value: count)) * 0.5, mode: RoundingMode.Floor)

def sorted numbers(in values of List of Number) ret List of Number =
  let ordered be from values as value
    then sort by value ascending
  return ordered

def sorted numbers descending(in values of List of Number) ret List of Number =
  let ordered be from values as value
    then sort by value descending
  return ordered

type Walk has
  remaining of List of Number
  and steps of Int

def number at(in values of List of Number, offset of Int) ret Option of Number =
  let found be repeat with state be Walk { remaining: values, steps: offset }
    when state.remaining
      has first as head and rest as tail then
        when state.steps <= 0
          is true then
            finish with (when state.steps is 0 then (present with head) otherwise absent)
          is false then
            next with Walk { remaining: tail, steps: state.steps - 1 }
      is empty then
        finish with absent
  return found

public def median(in values of List of Number) ret Option of Number =
  let count be call as integer(value: call size(of: values))
  when count is 0
    is true then
      return absent
    is false then
      let ordered be call sorted numbers(in: values)
      let upper be call half(of: count)
      let odd be count - upper * 2 is 1
      when call number at(in: ordered, offset: upper)
        is present with high then
          when odd
            is true then
              return present with high
            is false then
              when call number at(in: ordered, offset: upper - 1)
                is present with low then
                  return call average(in: [low, high])
                is absent then
                  return absent
        is absent then
          return absent

type Run has
  remaining of List of Number
  and current of Option of Number
  and length of Int
  and best of Int
  and modes of List of Number

public def most frequent values(in values of List of Number) ret List of Number =
  let ordered be call sorted numbers descending(in: values)
  let result be repeat with state be Run { remaining: ordered, current: absent, length: 0, best: 0, modes: [] }
    when state.remaining
      has first as head and rest as tail then
        let same be when state.current
          is present with value then
            yield value is head
          is absent then
            yield false
        let length be when same then state.length + 1 otherwise 1
        let modes be when length > state.best then [head] otherwise (when length is state.best then call Lists.prepend(value: head, to: state.modes) otherwise state.modes)
        let best be when length > state.best then length otherwise state.best
        next with Run { remaining: tail, current: present with head, length: length, best: best, modes: modes }
      is empty then
        finish with state.modes
  return result

public def variance(in values of List of Number, policy of VariancePolicy) ret Option of Number =
  when call average(in: values)
    is present with mean then
      let squares be from values as value
        then transform each to (value - mean) * (value - mean) as square
      let sum be call total(in: squares)
      let count be call as integer(value: call size(of: values))
      let divisor be when policy
        is VariancePolicy.Population then
          yield call as number(value: count)
        is VariancePolicy.Sample then
          yield call as number(value: count - 1)
      when sum / divisor
        is perfect with result then
          return present with result
        is imperfect with reason then
          return absent
    is absent then
      return absent

public def quantile(in values of List of Number, at point of Number, policy of QuantilePolicy) ret Outcome of (Option of Number) because QuantileIssue =
  when point < 0.0 or point > 1.0
    is true then
      return imperfect with QuantileIssue.PointOutsideUnitInterval
    is false then
      let count be call as integer(value: call size(of: values))
      when count is 0
        is true then
          return perfect with absent
        is false then
          let ordered be call sorted numbers(in: values)
          let position be (call as number(value: count - 1)) * point
          when policy
            is QuantilePolicy.Lower then
              return perfect with call number at(in: ordered, offset: call Math.round to integer(value: position, mode: RoundingMode.Floor))
            is QuantilePolicy.Higher then
              return perfect with call number at(in: ordered, offset: call Math.round to integer(value: position, mode: RoundingMode.Ceiling))
            is QuantilePolicy.NearestRank then
              let ceiling be call Math.round to integer(value: (call as number(value: count)) * point, mode: RoundingMode.Ceiling)
              let offset be when ceiling is 0 then 0 otherwise ceiling - 1
              return perfect with call number at(in: ordered, offset: offset)
            is QuantilePolicy.Linear then
              let lower be call Math.round to integer(value: position, mode: RoundingMode.Floor)
              let fraction be position - call as number(value: lower)
              when call number at(in: ordered, offset: lower)
                is present with low then
                  when call number at(in: ordered, offset: lower + 1)
                    is present with high then
                      return perfect with (present with (low + fraction * (high - low)))
                    is absent then
                      return perfect with present with low
                is absent then
                  return perfect with absent
```

In `natural difference`, the `imperfect` arm belongs to `as natural` and is the
`minus > of` case. In `variance`, the `imperfect` arm of `sum / divisor` is the
`Sample`, `n = 1` case; an empty list is already absent at `average`. In `round
to multiple`, the `imperfect` arm of `value / multiple` is the zero multiple. In
`quantile`, the `absent` arm of `number at` at `lower + 1` is the `h = n − 1`
case under `Linear`. Every `absent` arm of `number at` is a real case of that
helper.

## 11. Numeric oracle and fixture

`tools/verification/numeric_oracle.py` uses only the Python standard library:
`decimal` at a context precision of 400 digits, with π computed once by Machin's
formula at that precision, argument reduction for the trigonometric functions
performed in `decimal` against that π, Taylor or Newton series with explicit
remainder bounds for `exp`, `log`, `pow`, `atan`, `sqrt` and `cbrt`, and
`fractions.Fraction` for the exact operations (division policies, gcd, powers,
integer square root, rounding, statistics). Each real result is rounded to
binary64 with round-to-nearest-even by exact comparison against the two
neighbouring binary64 values, so the oracle's own precision cannot decide a
rounding. It writes `tools/verification/fixtures/float64-functions.json` once,
with a fixed seed: 20,000 inputs per function drawn across the exponent range,
the C99 Annex F special cases and the known hard-to-round inputs, each with the
correctly rounded binary64 result and its bit pattern; and per-function sets for
the arithmetic operations and the statistics cases named in the note's tests.
The campaign compares kernel bits against the fixture and reports the maximum
measured ulp error per function; the fixture's hash is part of the acceptance
record.

## 12. Bridge entries

The two module entries of `stdlib/bridge-signatures.json` follow
[Design 75](../75-shared-foundations-of-the-bundled-library.md) decision 3 and
Design 71 decision 12. Each of the 43 operation entries has the name, labels and
types of its row above, the row's code, the `intrinsic` that Design 75 decision 1
derives, `lowering` `kernel`, `visibility` `public`, and empty `effects`,
`generics` and `constraints`. The type entries are
the seven module types that kernel signatures reach; `Sign`, `WholeNumberIssue`
and `RoundingIssue` are not among them. Shown complete for two operations and
three types; the file lists every entry:

```json
{ "module": "Rava.Mathematics",
  "types": [
    { "kind": "variant", "name": "Rava.Mathematics.DivisionPolicy", "generics": [], "visibility": "public",
      "cases": [ { "name": "TowardZero", "payload": null }, { "name": "Floor", "payload": null },
                 { "name": "NonNegativeRemainder", "payload": null } ] },
    { "kind": "record", "name": "Rava.Mathematics.IntegerDivision", "generics": [], "visibility": "public",
      "fields": [ { "name": "quotient", "type": "Int" }, { "name": "remainder", "type": "Int" } ] } ],
  "operations": [
    { "code": 213, "name": "divide integers", "intrinsic": "_rava_mathematics_divide_integers",
      "parameters": [ { "label": "dividend", "type": "Int" }, { "label": "divisor", "type": "Int" },
                      { "label": "policy", "type": "Rava.Mathematics.DivisionPolicy" } ],
      "result": "Outcome<Rava.Mathematics.IntegerDivision,ArithmeticIssue>", "effects": [], "generics": [],
      "constraints": [], "lowering": "kernel", "visibility": "public" } ] }
{ "module": "Rava.Statistics",
  "types": [
    { "kind": "variant", "name": "Rava.Statistics.QuantileIssue", "generics": [], "visibility": "public",
      "cases": [ { "name": "PointOutsideUnitInterval", "payload": null } ] } ],
  "operations": [
    { "code": 251, "name": "approximate quantile", "intrinsic": "_rava_statistics_approximate_quantile",
      "parameters": [ { "label": "in", "type": "List<Float64>" }, { "label": "at", "type": "Number" },
                      { "label": "policy", "type": "Rava.Statistics.QuantilePolicy" } ],
      "result": "Outcome<Option<Float64>,Rava.Statistics.QuantileIssue>", "effects": [], "generics": [],
      "constraints": [], "lowering": "kernel", "visibility": "public" } ] }
```

The remaining type entries are `Rava.Mathematics.Comparison` (`Less`, `Equal`,
`Greater`), `Rava.Mathematics.NonFiniteIssue` (`NotANumber`, `PositiveInfinity`,
`NegativeInfinity`), `Rava.Statistics.VariancePolicy` (`Population`, `Sample`)
and `Rava.Statistics.QuantilePolicy` (`Linear`, `Lower`, `Higher`,
`NearestRank`), all variants with `null` payloads. The dependency rows are those
of Design 71 decision 13, in `stdlib/bridge-dependencies.json` (Design 75
decision 4).
