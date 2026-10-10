# Design 75 — Shared foundations of the bundled library

**Status:** The single record of the mechanisms the bundled standard-library
modules share. Decisions 4 and 5 are implemented in Rava 0.0.2; decisions 1, 2, 8
and 10 are the rules the bundled modules follow; decisions 3, 6, 7 (as tooling)
and 9 are designed and not yet implemented.

| Decision | State in Rava 0.0.2 |
| --- | --- |
| 1. Naming and admission of intrinsics | Followed by every bridged module |
| 2. Global, permanent kernel codes | Followed: released codes are never reused |
| 3. One authoritative bridge table (schema 3) | Not implemented; the table is schema 2 |
| 4. Bridge dependency manifest | Implemented: `stdlib/bridge-dependencies.json` |
| 5. Execution budgets | Implemented: no per-call work maximum where size bounds work; a host setting for every budget |
| 6. Module-owned opaque types | Not implemented beyond the one `binding` row |
| 7. One label rule | Followed in API design; not checked by tooling |
| 8. One naming rule | Followed |
| 9. Strict catalog dependencies with declared exposure | Not implemented |
| 10. Alternatives are library choices | Followed |

## The problem

The bridge between bundled Rava sources and their Rust kernels began with one
module and grew module by module. Each extension restated naming, kernel codes,
the schema of `stdlib/bridge-signatures.json`, where pinned crate identities live,
how module-owned opaque types are represented, which labels constructors take,
and how much work one call may do. Left to each module, these disagree. Work
budgets were the clearest case: every kernel shared one per-call counter, capped
at 1,048,576 ticks under three names (`collection work`, `String work`,
`codec work`), a constant first introduced as a guard on record traversal. No
design chose that number, the host could not change it, and it made `scalar count`
fail on a String of exactly the documented maximum size.

## Decisions

**1. One naming and admission rule for every bridged module.** A bundled domain
is exactly `Rava.<Name>`, where `<Name>` is ASCII letters and digits beginning
with an uppercase letter, and no two catalog names are equal ignoring case
(R065). A private intrinsic is named `_rava_` + `<Name>` in lowercase + `_` + the
operation name with spaces replaced by underscores, for example
`_rava_string_scalar_count` or `_rava_bytes_byte_count`. Because `<Name>` contains
no underscore, every intrinsic name has exactly one reading.

The linker admits an intrinsic call only in a source snapshot whose verified
Standard origin is the module that owns the intrinsic. Nothing else may call it:
not project code, not another bundled module, not a copied source, an import
alias, a function value, a re-export or a project module spelled like a catalog
domain. In project code the name is an unknown function.

**2. Kernel codes are global and permanent.** A compiled program names a kernel
by its `u32` code alone, so a code identifies one operation across the whole
table and across releases. No two entries share a code; a released code is never
given to another operation; a removed operation's code is retired; new codes are
assigned above the highest code ever assigned. Released blocks: `Rava.String`
117–132, `Rava.Arguments`, `Rava.Codec` and `Rava.Json` 133–139, `Rava.Random`
140–141, `Rava.Environment` 142, `Rava.IO` and `Rava.Work` 143–157,
`Rava.Security` 158–199, and the String, Bytes and Text additions of
[Design 72](72-string-and-bytes-completion.md) 200–235.

**3. One authoritative bridge table, checked against every copy.** Designed, not
implemented. A schema 3 table would be the one description of every intrinsic,
with a closed digest pin in place of the hand-written copy, core descriptors and
wrappers checked against it, and fields for generic, private and
compiler-lowered entries. The implemented table stays schema 2 with its existing
parity checks until a module needs what schema 3 adds.

**4. One bridge dependency manifest.** `stdlib/bridge-dependencies.json` lists
every third-party Rust crate whose code decides the result of a bundled
operation, with rows `{name, version, url, bytes, sha256}`. `Cargo.lock` fixes
every crate of the toolchain but cannot say which ones decide Rava results; this
file does. Each row is checked against exactly one `Cargo.lock` package of that
name and version whose checksum equals `sha256`. The file's digest is part of the
bridge digest, which project locks record, so a crate change that could change
results makes existing locks report `E_LOCK_STALE` once. The String kernels'
`num-bigint` 0.4.8 and `num-traits` 0.2.19 are among its rows. A row is admitted
only once its package is in `Cargo.lock`. Unicode data files stay in
`stdlib/unicode/inputs.json`.

**5. Execution budgets.** Budgets exist so that a native program that runs out of
a resource stops with a named R011 fault at the operation that caused it, instead
of being killed by the operating system. They bound what exists and what can be
passed in; they do not cap work that those bounds already limit.

- **Memory budgets:** live managed values (262,144), managed heap bytes
  (67,108,864, which also funds kernel scratch), call frames (512) and integer
  bit length (1,048,576 bits, with its multiplication and rational intermediate
  work guards).
- **Size ceilings bound inputs and are published:** `String bytes` (1,048,576
  UTF-8 bytes per String) and `collection entries` (1,048,576 elements per
  collection a kernel reads), each with its own constant.
- **No per-call work maximum where work follows from input size.** A kernel whose
  work is a stated function of input and result sizes that the budgets and
  ceilings bound has no work maximum of its own. This covers the String, Bytes,
  Text, Codec and Json kernels and sorting. Their tick tables remain the published
  cost of each operation: they count toward the execution-step budget and are
  regression gates.
- **A per-call work guard remains only where input size does not bound work:**
  Core's pairwise equality scans behind `unique values`, grouping,
  `checked dictionary` and Set and Dictionary equality keep the
  `collection work` guard of 1,048,576 ticks per call until an ordered index
  replaces them, and record traversal and equality keep their
  `record traversal edges` guard, with a default that never refuses a value within
  the size ceilings and memory budgets.
- **Every budget has a host setting.** Each budget above, the execution-step
  budget, the rendered-output limits and the task budgets have a documented
  default and a host setting read at launch: `RAVA_MAX_STRING_BYTES`,
  `RAVA_MAX_COLLECTION_ENTRIES`, `RAVA_MAX_COLLECTION_WORK`,
  `RAVA_MAX_TRAVERSAL_EDGES`, `RAVA_MAX_RENDER_BYTES` and `RAVA_MAX_RENDER_VALUES`,
  beside `RAVA_MAX_VALUES`, `RAVA_MAX_HEAP_BYTES`, `RAVA_MAX_FRAMES`,
  `RAVA_MAX_BITS`, `RAVA_MAX_STEPS` and `RAVA_MAX_TASK_*`. The reference engine
  reads the same settings from its configuration.
- **Typed limits are not host settings.** A limit that a function reports as a
  typed failure, such as the argument limits of Design 54, is a constant of its
  module. A program's typed results never depend on the host.
- **The execution-step budget stays opt-in:** unlimited unless the host sets
  `RAVA_MAX_STEPS`. A default whole-program limit would stop legitimate servers
  and long batch jobs.
- **Long calls stay cancellable.** Every kernel checks for task cancellation every
  65,536 ticks.
- **Faults name the programmer's call:** the public operation that was called and
  the caller's source position, not a line of the bundled library.

**6. Module-owned opaque types.** Designed, not implemented beyond Design 69's
`binding` form, of which `Rava.Arguments.Arguments` is the only row. The design
adds `managed` storage and a `tagged root` carrier, each entering public
declarations only while the compiler links the verified owning module; project
code can name such a type but cannot construct or project it.

**7. One label rule.** `of:` names the value taken apart, counted or inspected (or
the first operand of a phrase-named binary operation), `and:` the second operand,
`from:` the one value a new value is made from, `in:` the text or list searched,
tested, aggregated or joined, `value:` a conversion or the whole text of an opaque
value, `using:` the value that drives the operation (a pattern, a decoder or a
grant), `starting:` the start of a scan or range, `to:` the target appended to and
`with:` the replacement. A secondary parameter is named for what it is. Role
labels such as `left:`/`right:` are used only where two operands need telling
apart. An operation phrase does not repeat its label. Core spellings that predate
the rule are unchanged.

**8. One naming rule.** Operation phrases use words, not type abbreviations
(`parse integer`, `render natural`). A module that owns one principal type takes
that type's name; otherwise it takes its domain word. A plain phrase is preferred
over jargon, and the prose names the established term. One condition has one case
spelling across modules: invalid UTF-8 is `MalformedUtf8`. Coordinate records
use `start` and `until` of `Index`, plus `length` of `Nat` in an `Outside<Thing>`
case. Limit records are `{ requested, maximum }` of `Nat`, with their unit
documented.

**9. Strict catalog dependencies, with declared exposure.** Designed, not
implemented. Each module would declare `depends on` (every catalog module its
source imports) and `exposes` (the subset whose types appear in its public
signatures); a program would list and import every module it uses, and listing a
module would never make its dependencies importable. Today selection includes the
module's catalog dependency closure.

**10. Alternatives are library choices.** A behaviour of a bundled function is a
library choice, not a law of the language. Where more than one behaviour is useful
to real programs, the library offers each explicitly: as its own well-named
operation, or as a policy argument whose cases name the rules. A design that picks
one behaviour states the others and how a program obtains them. Boolean switches
are not used for this.

## Deliberately not in this design

Each bundled module's own operations, types, cost tables and dependency rows
belong to its design (for example Design 72 for String, Bytes and Text). Schema 3,
the further opaque forms and strict exposure wait for the first module that needs
them.

## Tests

1. Intrinsic names derive from decision 1, and a call from any other origin is
   refused.
2. No two entries share a code, and a released code is never reassigned.
3. Every row of `stdlib/bridge-dependencies.json` matches exactly one `Cargo.lock`
   package, and a changed row changes the bridge digest.
4. A String of exactly the size ceiling is counted without a fault; kernels whose
   work follows from input size have no work maximum, and their ticks count
   toward the execution-step budget.
5. Every budget's host setting is read at launch on both engines, and an invalid
   setting is refused.
6. The pairwise equality scans and record traversal keep their guards.
7. A long kernel call observes task cancellation within 65,536 ticks.
8. A budget fault names the public operation and the caller's source position.
