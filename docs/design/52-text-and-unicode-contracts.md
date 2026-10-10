# Design 52 — Text and Unicode contracts

**Status:** Implemented in Rava 0.0.2 through the bundled `Rava.String` module.
It supplies the shared text-unit and coordinate contract that later String, Bytes
and Text work inherits (Design 72). Governing contracts are
[R012, R013 and R076](../spec/v0.1/SPECIFICATION.md) and the
[library reference](../spec/v0.1/LIBRARY.md).

## Problem

Applications need to count, select, search and transform text without confusing
storage bytes with visible text units. Ambiguous indexes corrupt slicing and
diagnostic locations; implicit normalization changes keys; host-dependent Unicode
tables change results across machines. The existing String model supplies the
foundation, but its public operations and data profile need a common contract.

## Decisions

### 1. Preserve the three existing representations

String remains an immutable sequence of Unicode scalar values. Bytes represents
octets. Text preserves linguistic structure, language, annotations and provenance.
String equality and ordering remain exact scalar equality and lexicographic
scalar order. The spellings `é` and `e` followed by U+0301 remain different values.
String permits NUL, unassigned scalar values and noncharacters; decoding and
scalar construction reject surrogates and out-of-range code points. Protocols
apply their own restrictions.

Existing `concatenate`, `encode utf8`, strict `decode utf8` and the four Text
operations retain their signatures. An invalid UTF-8 sequence remains a typed
DecodeIssue. No decoding, search, equality or filename operation normalizes text
implicitly. The existing collection `size` receives no String overload: new
operation names identify the unit.

### 2. Use a pinned, locale-independent foundation

All operations in this design use **Unicode 16.0.0**. Graphemes use default
extended grapheme clusters; word segmentation uses default word boundaries,
without tailoring. Boundaries are found in the original string and output keeps
its exact scalars. These are the UAX #29 C1-1 and C2-1 profiles. Dictionary-based
linguistic segmentation belongs to the locale package.
([UAX #29, revision 45](https://www.unicode.org/reports/tr29/tr29-45.html))

Normalization explicitly selects NFC, NFD, NFKC or NFKD. Uppercase/lowercase use
full default case conversion, including context-sensitive rules. Case folding
uses the full default mapping, independently of locale. Folding and normalization
are separate transformations; neither is silently applied by the other.
([Unicode 16, sections 3.11 and 3.13](https://www.unicode.org/versions/Unicode16.0.0/core-spec/chapter-3/))

Each release retains a Unicode data manifest with the version, algorithms,
source-file hashes and implementation dependency versions. Reference and native
execution use the same profile. Data upgrades receive an explicit compatibility
record and conformance campaign under R076. The host Rust, OS or ICU version
cannot choose the public result. Maintained Unicode implementations are eligible
behind an adapter when they satisfy this profile and its resource limits.

### 3. Make coordinates explicit and validate at use

Counts return Nat. Selection takes the existing zero-based Index. Selection past
the end returns absent; a range ending at the string length is valid. ScalarRange
and GraphemeRange are distinct immutable records, each containing `start: Index`
and `until: Index`. They denote half-open intervals. Constructors establish the
record's units; the operation checks its order and bounds against its input.

Ranges are reusable coordinates, with no embedded source identity or retained
string. A range found in one value describes that value's scalar coordinates;
after transformation, callers search again if they need the same matched text.
String APIs never accept arbitrary byte offsets. Tooling continues to pair
original-byte spans with source snapshots and converts explicitly at the boundary.

Single-scalar and single-grapheme selection return `Option<String>`. This keeps
String as the composable result without introducing a new Char representation.
A scalar selection can isolate a combining mark; grapheme selection keeps the
selected extended cluster intact. Public slices own their result bytes, so a
short slice cannot retain a large unrelated input buffer.

### 4. Supply a small shared operation set

The [operation annex](52-text-and-unicode/OPERATIONS.md) fixes signatures, empty
input behavior, failure precedence, search semantics and costs. Its owner is the
bundled String library, bound to its explicit import identity (Design 56); existing
Core and project names retain resolution.

The surface provides explicit byte/scalar/grapheme counts; scalar/grapheme
selection and slicing; scalar, grapheme and word segmentation; exact substring
search; normalization; and default casing/folding. All are pure, operate on
immutable inputs and require no grants. Lists of segments are eager and ordered.
Expected absence uses Option; invalid coordinates use the declared typed reason.
Resource exhaustion remains an execution fault under R011.

### 5. Keep locale and presentation policy with their owners

Locale-sensitive collation, linguistic word analysis, title casing, date/number
formatting and translated messages use an explicitly selected locale package and
data version. A Text language tag can be supplied to that package explicitly;
it does not select a process locale, fallback chain or String transformation.
Locale package design must define missing-data and fallback outcomes.

Terminal columns belong to a presentation profile, separately from bytes,
scalars and graphemes. There is no parameter-free String width operation in this
foundation. A console/diagnostic profile must declare its Unicode tables,
ambiguous-width policy, emoji handling, tabs, line breaks and control escaping.
Measurement and rendering use the same profile and escaped representation.
Pixel shaping belongs to a graphics backend. East Asian Width alone cannot
establish font or terminal layout.
([UAX #11, revision 43](https://www.unicode.org/reports/tr11/tr11-43.html))

Existing diagnostic rendering retains its own width dependency and original-byte
locations. Scalar length
continues to govern Text metadata limits; UTF-8 bytes govern storage limits.
Transforming a projected String does not rewrite the original Text tree or its
annotations. Applications compose a new Text value explicitly where needed.

## Costs, limits and lifecycle

Each operation reports input traversal, output bytes and temporary storage. A
scalar/grapheme index requires traversal; repeatedly indexing from the beginning
can be quadratic. Eager segmentation is one traversal with bounded result
construction. Combining sequences have no artificial scalar-count cutoff.
Normalization must handle long descending combining classes without quadratic
insertion sorting; adapters need bounded reordering and scratch accounting.
Context-sensitive casing must avoid rescanning the remaining string per scalar.

The current 1,048,576-byte String ceiling and managed heap/work budgets remain in
force, including expanded output. Check capacity before publishing or growing
storage; preserve inputs and discard incomplete results on failure. Native
scratch is accounted or bounded explicitly. Admission and work checks happen
during traversal, including within a single long cluster. There is no external
commit, background work or cleanup authority associated with these pure calls.

## Scope and consequences

| Area | Implementation obligation |
| --- | --- |
| Library/types and documentation | Add the annex's operations and range/reason types through explicit imports; publish units, examples, costs and Unicode profile. |
| Compiler/core/runtime | Register and verify signatures; use shared Unicode semantics and bounded storage; keep source spans in original bytes. |
| Reference/native adapters | Qualify the same data and algorithms, expansions, limits, rollback and scalar-valid output. |
| Tooling and diagnostics | Explain coordinate units and failures through the shared diagnostic model; preserve current source/rendering behavior. |

Regex syntax/complexity, split/replace/trim/scanning, incremental codecs, locale
services and terminal layout each have their own design (split, replace, trim and
incremental decoding are Design 72). They inherit
this text-unit and data-profile contract. Public byte mutation, implicit Text
flattening, locale inference and a new Char type are outside this foundation.

## Tests

Run the complete Unicode 16 GraphemeBreakTest, WordBreakTest and
NormalizationTest data; verify full case mappings and context rules against the
same UCD. Retain the source URLs, hashes and test counts with the release.
([Unicode 16 data](https://www.unicode.org/Public/16.0.0/ucd/ReadMe.txt))

Additional cases cover empty values; NUL and noncharacters; CRLF; decomposed
accents; flags and emoji ZWJ sequences; Indic conjuncts; a combining mark alone;
Greek final sigma; dotted I and sharp S expansions; huge Nat indexes; reversed
and out-of-range slices; empty needles; scalar matches inside graphemes; and
unchanged inputs after failed expansion. Verify exact reconstruction by joining
all scalar/grapheme/word segments in order, normalization idempotence, exact
search-to-slice equality and identical reference/native results.

Cost cases scale ASCII, multibyte scalars, long clusters, descending combining
classes and repeated-prefix search separately. Instrument traversal, output and
scratch allocations. One-pass operations must stay linear in input plus output;
normalization reordering must satisfy the annex's bound. The storage tests are in the
[runtime String tests](../../crates/rava-runtime/tests/string_cases.rs) and the
[source position code](../../crates/rava-source/src/lib.rs).
