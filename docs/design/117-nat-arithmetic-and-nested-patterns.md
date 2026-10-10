# Design 117 — Nat arithmetic and nested patterns

## Status

Implemented in Rava 0.0.2. It amends R010 and R023 of the specification and adds one library
function.

## The problem

Writing the tests of [Design 72](72-string-and-bytes-completion.md)'s Bytes decoding met two
things a program could not say.

- **A Nat cannot take part in arithmetic.** R010 defines `+`, `-` and `*` on two Ints or two
  Numbers only, and the library converts Int to Nat (`as natural`, checked) but has no way back.
  So `detail's at's value + detail's invalid`, both Nats, is refused ("`plus` needs Int or
  Number; Nat does not provide it"), and nothing turns either into an Int.
- **Patterns do not nest.** A payload position binds a name only: `is imperfect with issue`.
  Writing `is imperfect with Bytes.Utf8ChunkIssue.MalformedUtf8 with detail` is refused with
  "This binding needs an ordinary lowercase name", which does not say what is wrong. R023 never
  promised nested patterns; the grammar simply has none, and the workaround is a second `when`.

## The decisions

1. **`as integer(value: Nat) ret Int`.** A total conversion in the same family as `as natural`,
   `as number`, `as index` and `as position`. Why: every conversion between the numeric types is
   a named operation (R010), and this one is missing.
2. **`+` and `*` (and `plus`, `times`) accept two Nats and return a Nat.** Both are closed over
   the naturals, so no failure is hidden (R011). `-` and `minus` stay refused for Nats, because a
   difference can be negative; the diagnostic names `as integer`. Mixed Nat and Int operands stay
   refused, as Int and Number do; a non-negative literal in a Nat position is already a Nat (R009),
   so `count + 1` works when `count` is a Nat. Division keeps R010's rule for its own types.
   Alternative: only decision 1, which makes `n + 1` spell two conversions and a checked one back.
3. **A payload position takes a pattern.** Wherever `with name` binds a payload today, it may hold
   any pattern: a name, `_`, a constructor (`Issue.Only with p`), `present with p` or `absent`,
   `perfect with p` or `imperfect with p`, a pair `(p, q)`, or a literal. Exhaustiveness and the
   unreachable-arm check (R023) apply through the nesting: `is imperfect with Issue.Only with d`
   covers every failure of a one-case family. Every name bound anywhere in an arm's pattern exists
   in that arm only, a name bound twice in one pattern is refused, guards are unchanged, and the
   subject is still evaluated once. Why: nested matching is what a reader expects from `when`
   (Rust, Swift, OCaml and Kotlin all have it), and the second `when` it replaces adds a level of
   indentation per payload.

   Alternative: keep patterns shallow and only replace the misleading message with "Patterns do
   not nest: bind the payload and match it with a second `when`". A few hours rather than one to
   two days, but the language stays as it is.

## The shape

```rava
def offset(of detail of Bytes.MalformedUtf8Chunk) ret Index =
  return call index(value: detail's at's value + detail's invalid)

def pending size(of result of Outcome of Bytes.DecodedChunk because Bytes.Utf8ChunkIssue) ret Nat =
  return when result
    is perfect with _ then
      yield 0
    is imperfect with Bytes.Utf8ChunkIssue.MalformedUtf8 with detail then
      yield detail's pending

def signed(of count of Nat) ret Int =
  return call as integer(value: count) - 1
```

Patterns, written as grammar:

```text
pattern  := "_" | name | literal | "(" pattern "," pattern ")"
          | constructor ("with" pattern)?
          | ("present" | "perfect" | "imperfect") "with" pattern | "absent"
```

Coverage uses the standard pattern-matrix algorithm: an arm list is exhaustive when every value of
the subject's type matches some unguarded arm, and an arm is unreachable when the arms above it
already match every value it would. Lowering turns one nested arm into nested matches on fresh,
once-evaluated payload bindings, so both engines keep their existing instructions.

## Found while implementing

- **A Nat is built only by prelude helpers.** Ordinary functions cannot construct a Nat from its
  Int; the verifier refuses them access to the type's representation. Nat `+` and `*` therefore
  lower to two helpers, `_nat_add` and `_nat_multiply`, whose bodies the core builds from their
  recipes, as it does for `as natural`. `as integer` is a third recipe of the same family.
- **The type checker gained one requirement.** `+` and `*` require Int, Number or Nat
  (`Requirement::Additive`); subtraction, division, negation and the numeric aggregates keep
  requiring Int or Number. When that refusal names a Nat, its note says that only `+` and `*`
  apply to two Nats and points to `as integer`.
- **A new primitive changes the Core catalog.** Its digest hashes `primitives.rs` and the core
  prelude, so the markup example's lock was refreshed and the native runtime must be rebuilt with
  the compiler. The retained metadata export fixtures list the complete Core declaration
  inventory: the exports gained one operation, one symbol and one function type, and later type
  identifiers moved up by one. Removing those three entries reproduces the earlier bytes exactly,
  so the fixtures were captured again. The diagnostics catalog and coverage registry gained the
  primitive.
- **`_` was a name.** `with _` parsed as a binding named `_`, used 182 times in the repository's
  Rava sources, always to ignore a payload. It is now the wildcard of decision 3 everywhere a
  payload or tuple side is written, so `(_, _)` no longer binds `_` twice. A `_` that would drop
  an owner (a stream, a key, a port) is refused as a discard, as `is anything` already was at the
  top of an arm; two tests that used `with _` on owned results now meet that refusal or their
  original one. `empty` and `anything` stay ordinary names inside a pattern, since `empty` was
  already used as a binding there.
- **Coverage keeps two paths.** A `when` whose arms nest no refutable pattern keeps the existing
  per-case check, so its diagnostics are unchanged. Otherwise the checker runs the pattern-matrix
  usefulness check over the unguarded arms, bounded at 1,000,000 row steps per `when`
  (`E_LIMIT` beyond), and names the missing value: `present with Blue`, or `(Blue, true)` for a
  tuple, which has no top-level cases. A nested arm, like a guarded one, lets the values it does
  not match reach later arms in the ownership and obligation analyses.
- **Lowering uses guards.** Normalization keeps every core pattern shallow: a nested part becomes
  a fresh payload name, a test in the arm's guard and `let` statements that extract the nested
  names, so each arm body appears once and the subject is still evaluated once. Where the
  shallow unguarded arms no longer cover every value, a final trap arm completes the core match;
  the checker has proved it unreachable. Pattern nesting is bounded at 127 levels by the parser.

## Deliberately not in this cut

- Nat subtraction returning an Outcome, Index and Position arithmetic, and Nat division: each is a
  separate numeric decision with its own failure rules.
- Record field patterns nested inside payloads beyond what `has fields` already offers, and or-
  patterns (`is A or B`).

## Consequences

| File | Change |
| --- | --- |
| `docs/spec/v0.1/SPECIFICATION.md` | R010 adds Nat `+` and `*`; R023 describes nested patterns and their coverage |
| `docs/spec/v0.1/LIBRARY.md` | `as integer(value: Nat)` beside the other conversions |
| `crates/rava-compiler/src/catalog.rs`, `elaboration/normalize/prelude.rs` | the `as integer` primitive and its lowering |
| Compiler binary-operation typing and lowering | Nat `+` and `*`, and the subtraction diagnostic |
| `crates/rava-syntax` (`PatternKind`, the parser) | a payload holds a pattern |
| `crates/rava-compiler` `check.rs`, `control.rs`, `normalize.rs`, `checked_rows/syntax_storage.rs`, `package/resolve/names.rs`, `editor.rs` | nested patterns in checking, coverage, control flow, lowering, storage, name resolution and the editor |

## Tests

- `as integer` of 0, 1 and 2^70, and its round trip through `as natural`, on both engines.
- Nat `+` and `*` give Nats, including a literal operand; Nat `-` and mixed Nat and Int operands
  are refused with their diagnostics.
- Nested patterns through options, outcomes, variants and pairs run on both engines; a one-case
  family nested in `imperfect` is exhaustive; a missing nested case is `E_EXHAUSTIVE` naming it;
  an arm covered by earlier nested arms is unreachable; a name bound twice is refused; the subject
  is evaluated once.
- The formatter keeps nested patterns idempotent, and the editor resolves their names.
