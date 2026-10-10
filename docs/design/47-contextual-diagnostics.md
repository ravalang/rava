# Design 47 — Explanations from program context

**Status:** Implemented in Rava 0.0.2 across all seven stages below. This design
redesigns diagnostic internals so Rava can explain what a program needs and offer
useful, contextual suggestions.

## Problem and authority

Today the parser discards an unfinished statement, compilation stops on parse
errors, and semantic facts are mostly collected after successful checking. The
unifier retains types without the reasons they were required. Exhaustiveness
returns a boolean. Diagnostics carry prose and spans. Useful context disappears
before a renderer could explain it.

R071–R072 require exact boundaries, types, operation identities and explanations.
Shared source snapshots, compiler ownership of semantics and shared tooling stay as
they are; this design extends their internal diagnostic contract. The language's
execution semantics are unchanged.

A language-wide assessment is part of this design; its result is the diagnostic
catalog in `tools/diagnostics/catalog.json`. It maps every diagnostic family, all
76 language rules, the primitive entries, typed library situations and every
reporting path.
Scope includes native execution, host failures, packages, tools and editor
process errors. The examples below illustrate the model; they do not bound the
work. Each family requires structured facts and tested presentation before this
redesign is complete.

## The experience

For a misspelled binding, the result is:

```text
`facto` is not defined here. Did you mean `factor`?

    return value times facto
                       ^^^^^

`factor` is an Int parameter of `multiply`, supplied through `by:`.

    return value times factor

basic.rava · line 5
```

The caret spans the existing identifier. In the following missing-expression
case, the inline slot instead identifies an insertion. The renderer keeps
replacement and insertion visually distinct.

Take a valid `multiply` function. If its body ends after `times`, Rava produces:

```text
Did you mean `factor` after `times`?

    return value times ⟨Int⟩

`factor` is an Int parameter of `multiply`, supplied through `by:`.

    return value times factor

prog.rava · line 5
```

The inline `⟨Int⟩` marks a missing expression in an annotated preview. It is
display notation, separate from the original source and from executable Rava.
The source anchor is the zero-width gap after the operator. Nothing marks the
final `s` as incorrect. The candidate is a question because both `factor` and
`value` satisfy the type; using the other parameter ranks ahead of repeating the
left operand. Renaming `factor` to `scale` must preserve this behaviour.

For an incomplete Option match, explain the unhandled path and offer a usable
branch, including an explicit assumption when a program decision is needed:

```text
What should `number` be when `value` is absent?

`value` is Option of Int. The present branch uses `item`,
but the absent case has no branch.

If absent should mean zero, add:

    is absent then
      yield 0

A branch that produces `number` needs an Int.
It can also return from the function instead.

prog.rava · lines 2–4
```

This is a conditional example, not an assertion that zero is the desired result.
When a compatible `fallback` exists in the surrounding scope, Rava can instead
suggest `yield fallback`, explain where it comes from, and check the proposed
branch. `item` is scoped to the present arm and cannot be offered in the absent
arm. A template with `yield ⟨Int⟩` remains useful when a concrete example would
obscure the decision.

Use the most helpful supported headline: a contextual question, a failed
relationship, or a direct description. Include the relevant source, reasons and
proposal; put locations last. Questions are appropriate where the programmer
must choose meaning. Keep explanations short for local problems and show related
origins when the cause crosses locations. Runtime and compile-time facts use
Rava vocabulary, including argument labels, subjects, rules and query stages.

## Decisions: preserve knowledge through failure

### 1. Retain incomplete syntax and analyze it

Extend the existing AST with `MissingExpr { hole, role, anchor, related_tokens }`.
The parser retains the surrounding expression, statement and function. A missing
binary operand is recognized at a legal expression boundary; the enclosing
production still consumes its delimiter or newline. Recovery must always make
progress and preserve original bytes. Lexically damaged regions remain opaque.

Add a compiler `analyze` entry point returning an `AnalysisReport` containing
current diagnostics, partial facts and hole expectations. Reuse the ordinary
resolver and checker. CLI errors and editor buffers use this same analysis.

A hole has a fresh constrained type, with explicit incompleteness. For `value
times ⟨missing⟩`, the existing operator rule carries the left operand's Int
requirement into the hole. Local types can settle even while the whole program
is invalid. Unknown, conflicting and incomplete knowledge are explicit states;
a missing expression never becomes a fabricated literal or successful value.

Continuing after an ordinary checking failure needs the same state isolation as
proposal trials. Checkpoint solver substitutions, requirements, binding use,
semantic origins and ownership flow at recoverable region boundaries. Freeze
the failed constraint's evidence, then roll back its mutations before analyzing
an independent region. Retained dependent facts keep their invalid/partial
status. A failed unification must not silently constrain later successful facts.

Each fact records whether it is established independently or depends on a hole
or failed constraint. Report independent errors; group derivative errors with
their cause instead of generating a cascade. Unsound regions stop local analysis
while intact declarations continue. Successful parsing alone issues a private
`CompleteModule` wrapper; recovered trees remain analysis input. Change
`compile_parsed` to require that wrapper, including every package module, so
discarded parser diagnostics cannot turn a damaged tree into accepted syntax.
All compile paths also reject remaining holes or semantic errors before
normalization, core verification or native generation. A partial report cannot
construct a `VerifiedProgram`.

### 2. Retain the reason for each requirement

Replace bare expected-type inputs with `Expectation { type, reason, origins }`.
Reasons include return contract, argument label, operator operand, annotation,
match result and query carrier. Preserve precise declaration/type-token spans.
Solver constraints retain their causal parents and nested type paths, so a
mismatch can show the use and the declaration or operation requiring its type.

Record bindings by identity, definition, type and lexical availability. Preserve
external labels separately from local names: `by` maps to `factor`. Extend the
ownership analysis to retain transfer origins per binding/path and branch. Its
explanation can then show where a value moved and where it was used again.
Branch-dependent transfers carry their conditions; the wording reflects that
the transfer may have occurred. Closing a resource requires a recorded close
operation, separately from ownership transfer.

Change coverage analysis to return subject type, constructor/payload alternatives,
fully covered cases, missing/partial cases, guards, branch spans and result
expectations. Preserve the current coverage decision. Result-producing arms
must agree on a type; an arm that exits the function need not yield a match
result. Open domains get an explanation of why a fallback is needed.

### 3. Separate facts, suggestions and examples

Extend the shared diagnostic contract in `rava-source`; compiler-private types
are exported as structured surface types and symbol references. Keep existing
codes, rules and fallback messages during migration. The conceptual shape is:

```text
Diagnostic
  existing severity, code, rule, message, labels, notes
  explanation?: Explanation

Explanation
  problem: registered typed reason in the language-wide family catalog
  focus: source span or insertion anchor
  facts: typed facts with source origins and dependency status
  causes: links between facts
  proposals: Hint | Example | Template

Hint       { expression/branch, symbols, reasons, preview, validation }
Example    { explicit_assumption, preview, validation }
Template   { structure, typed_slots, explanation }
Validation { scope: Constraint | EnclosingBody, result, source_revisions }
```

The catalog covers loading/encoding/layout, syntax, names/accessibility,
declarations/generics, calls, records/variants/projections, subjects, control,
matching, outcomes, rules/vocabulary, quantifiers, queries, paths/schemas,
arithmetic, text/documents, units/time, effects/grants, ownership/persistence,
tasks, media/services, modules/locks, native/core/backend failures, runtime faults
and tool/process errors. Each reason carries its own evidence schema. Existing
messages remain transitional compatibility fields; a generic wrapper does not
satisfy completion for a family.

Hints nominate actual available expressions. Examples make a conditional choice
explicit, such as absence producing zero. Templates expose the remaining typed
decision. Type-checking establishes compatibility; the proposed intention stays
tentative. An example's assumption is always visible beside its preview.

The compiler's diagnostic builder derives the fallback text and structured
explanation together. Adapters consume the structure; none discovers meaning by
matching English strings. Scope and origin facts are shared with completion and
`rava explain`, with partial status preserved.

### 4. Find and check useful proposals

At a gap, inspect bindings visible at that exact source position and resolve
their types against the recorded expectation. Include in-scope parameters,
locals, and accessible record projections one field deep. Resolve shadowing by
identity. Check each candidate with the existing type, effect and ownership rules
in isolated analysis state. The process performs no Rava execution.

Rank eligible candidates lexicographically: established exact type before
unresolved compatibility; nearest lexical scope; a different binding from the
other operand before repeating it; then current-function parameters before other
bindings at that scope. Use definition order for display ties, not to claim a
unique recommendation. Equal candidates appear as alternatives. Neither the name
`factor` nor the spelling `by` is a hardcoded multiplication rule. Values `3` in
another function and `7` in one caller do not become constants in this function.

An unresolved name uses a different candidate policy: its exact namespace,
expected type, spelling distance and lexical proximity. The assessment specifies
the bounded spelling algorithm, accessibility checks and replacement ranges.
The same principle applies to function phrases, labels, fields, constructors,
types, vocabulary and import aliases through their own resolver namespaces.

Check concrete previews in a fresh enclosing-body analysis when possible. If
other errors prevent that check, report only established constraint compatibility;
do not describe the whole completion as checked. Snapshot identifiers and exact
source anchors accompany every preview. Suggestions appear without editing files.
Editor application is a separate user action; automatic application and a new
code-action interface are outside this proposal.

For an absent Int branch with no suitable scoped value, the initial illustrative
rule offers zero with the explicit condition “If absent should mean zero”. A
typed template is the general fallback. Additional illustrative rules require
their own stated assumptions; an arbitrary literal never becomes a contextual
hint. Case additions show the actual language syntax and indentation, including
`is absent then`; `otherwise` has no `then`.

## Ownership, lifecycle and bounds

The parser owns gaps; resolution/checking owns facts and proposals; renderers own
layout. Every origin includes file and immutable revision identity. On an edit,
replace dependent reports and suggestions. Existing cache keys gain an analysis
schema version. Last-successful facts remain historical and never supply current
candidate evidence. Missing origins reduce the explanation to facts still known.

Reuse the current source, diagnostic, type-work and semantic-fact budgets. Within
them, allow at most 100 retained gaps, four causal parents per fact, and an
eight-edge displayed explanation path. Inspect at most 256 nearest-scope binding
or field candidates per diagnostic, check the best five, and show at most three.
Proposal validation shares an additional 50,000 checker-step budget per analysis;
the ordinary checker limits still apply. Count all speculative work, cancel it
with its analysis, and report truncated assistance in structured output. Budget
exhaustion retains the original problem and established facts. There is no
cross-product search for multi-gap repairs or new background service.

CLI, JSON and LSP consume the same immutable report. Add versioned `explanation`
data and per-label source identities to JSON while retaining current keys. Byte
offsets/revisions remain present when a snapshot is unavailable; derived positions
are null. LSP keeps stable codes, ranges and related locations, and shows reasons
and proposal previews in its message. The editor controls its own layout.

Terminal previews distinguish original source, inserted display slots and
suggested source. Map original bytes to display columns, expand tabs, and escape
controls before clipping around the focus. Use cached `unicode-width` 0.2.2;
display width never changes byte or UTF-16 positions. Bound excerpts to 120
columns and prose fields to 4,096 scalars; keep the focus visible and escaped
sequences intact. Full structured facts remain available through existing JSON.

The shared renderer supports color and emphasis. Headlines and relevant names
use bold default foreground; error focus is red, warning focus yellow and only
the changed part of a suggestion green. Prose and locations use regular weight.
The assessment defines `--color=auto|always|never`, terminal detection, NO_COLOR
and plain/protocol fallbacks. Zed retains theme ownership. All diagnostic families
use these same roles, including native runtime and tool failures.

## Reach and delivery

This is one language-wide redesign with the following dependent stages. Each
stage delivers executable tests; completion covers the entire assessment.

| Stage | Modules and resulting behaviour |
| --- | --- |
| 1. Complete contract and shared presentation | Register production reasons, schemas, adapters and acceptance fixtures across the full matrix; extend `rava-source`; add the shared `rava-diagnostics` renderer with color/plain/JSON contracts |
| 2. Parsing and resolution | Retain gaps and expectations; support lexical/layout/syntax errors, unknown and ambiguous names, fields, labels, types, constructors, phrases, accessibility and imports |
| 3. Types, calls, control and outcomes | Preserve type origins, constraints and labelled signatures; explain completion, exits, coverage, recovery, propagation and unconsumed values |
| 4. Narrative, collections and library boundaries | Complete rules, subjects, quantifiers, every query stage, paths/schemas, units/time, document formats/interpolation, media and service contract diagnostics |
| 5. Effects, ownership and execution | Preserve grant/transfer/host/commitment facts; integrate reference and native source sites, tasks and runtime faults under the same presentation |
| 6. Toolchain and workspace integration | Complete package/lock/configuration, build/link/launch/output/core and LSP-process reporting; cache current explanations and expose evidence through `explain` and JSON |
| 7. Whole-language tests | Close every catalog row and adapter, test styles and source fidelity, run complete programs and both platform gates, and review terminal/Zed presentation |

Native diagnostics are part of stage 5. Codegen retains verified source sites
across the ABI and the runtime emits the common report itself, as specified in
the assessment. Typed Outcome and Assessment values retain their ordinary
handling semantics, with situation schemas covered by the catalog. Runtime
event histories beyond failure origins, whole-program intent inference,
localization and LLM narration are separate capabilities.

## Tests

The assessment's complete coverage gate is mandatory. Every production reason,
language rule, primitive and typed situation is accounted for; no family can
remain on a transitional generic renderer at completion. This includes all
existing code identities and any additional reasons discovered while migrating.

- The complete `multiply` program remains valid. Removing `factor` retains the
  expression, derives Int, points to the gap and offers a checked `factor` hint.
  Renaming it preserves the result; two equal candidates produce alternatives.
- Replacing `factor` with `facto` highlights the identifier and proposes the
  visible Int parameter. Scope, namespace, spelling, type and ownership
  counterexamples verify the same mechanism throughout name resolution.
- Wrong-type, shadowed, out-of-scope and moved values are excluded from applicable
  hints. Candidate trials leave ordinary solver, ownership and usage state intact.
  Unresolved types and multiple independent errors retain explicit partial status.
  A failed nested unification cannot contaminate a later independent diagnostic.
- The Option example explains present/absent, provides the conditional zero
  example, and checks its preview. An in-scope fallback produces a contextual
  hint. The present arm's `item` is excluded. Guarded/partial arms and early
  returns retain their actual coverage/control semantics.
- Type, argument, effect, subject, rule, query and ownership examples show actual
  expected/observed relationships and their origins. Assertions cover structured
  evidence as well as text against the production reason catalog from stage 1.
- Every compile/build path rejects gaps and recovered syntax whose original
  malformed region was discarded. Accepted source, evaluation order,
  effects, grants and exit statuses remain unchanged. Native stderr uses the
  shared diagnostic presentation while normal program output is preserved.
- Unicode, tabs, CRLF, EOF, cross-file causes, stale revisions, malformed input,
  cancellation and exhausted budgets preserve source identity and useful output.
- CLI, Zed and JSON agree on the problem, candidate identities and validation
  scope. Corrections clear both errors and suggestions. The complete examples are
  reviewed in the terminal and in Zed.
- Colored/plain output, bold emphasis, NO_COLOR, redirected output, direct native
  execution and both runtime engines pass the assessment's presentation tests.

## Line numbers

Original source excerpts use a right-aligned line-number gutter, sized for
all displayed lines in that location. Carets align with the code after the gutter;
insertion slots retain their exact gap. The path and line summary remain below.
Suggested source remains a preview. The shared terminal adapter applies this
format to every family and both execution engines.
