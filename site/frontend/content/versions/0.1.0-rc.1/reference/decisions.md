# Rava 0.1 · Language decisions

This record summarizes the adopted decisions that define the Rava 0.1 language contract. Each decision points to the governing specification rules.

## D01: Preserve a general-purpose narrative language

**Baseline:** One static type, effect, and control model covers recursion, higher-order functions, repetition, state, collections, documents, I/O, and service integration. Narrative clarity is evaluated across complete programs. Governing rules: R002–R006, R047–R076.

## D02: Establish one canonical baseline

**Baseline:** Version 0.1 lives under `docs/spec/v0.1`. Earlier proposals remain in the archive. Changes to the canonical language follow the versioned revision process and add regression coverage. Governing rules: R001, R075–R076.

## D03: Give multi-word names stable boundaries

**Baseline:** A function phrase ends at its argument-list parenthesis. Calls supply explicit labels and values, including inside pipelines. Parentheses establish the name boundary; the signature establishes argument roles. Governing rules: R007–R008, R016.

## D04: Put narrative meaning in names and typed vocabulary

**Baseline:** Words such as `compute` and `process` may be part of function names. Effect declarations describe computational effects. Arithmetic has a small fixed set of equivalent symbolic and word forms. Typed vocabulary declarations give requirement sentences executable meaning. Governing rules: R010, R016, R033–R035.

## D05: Handle outcomes at the operation that produced them

**Baseline:** Outcome handling uses exhaustive matching over the result of one expression. Functions that compose several operations define a result contract and handle each operation in their own body. Governing rules: R020–R028.

## D06: Keep values and control flow separate

**Baseline:** `yield` supplies a block value, `return` exits a function, `skip` advances a loop, and `stop` ends a loop. `perfect` and `imperfect` construct ordinary values. Recovery branches that continue locally share one value type; terminating branches have local type `Never`. Governing rules: R004, R020–R030, R070.

## D07: Make propagation explicit

**Baseline:** Postfix `?` propagates an imperfect Outcome to the enclosing function when the reason type matches exactly. Other variants use ordinary matching. Mapping between reason types is explicit. Governing rules: R027, R069–R070.

## D08: Separate truth, validation, and operation outcomes

**Baseline:** Quantified propositions and rule tests return Bool. `must` returns checked evidence or a violation. `should` returns an Assessment. Outcome records whether an operation fulfilled its contract. Conversions between these categories are explicit. Governing rules: R025, R031–R038.

## D09: Use typed situations with Perfect/Imperfect

**Baseline:** `Outcome<T,E>` uses Perfect/Imperfect with an operation-specific situation type E. Domains may define their own multi-case variants when that structure fits better. Situation payloads describe any partial data that accompanies the situation. Governing rules: R013, R025–R028.

## D10: Make advisories explicit data

**Baseline:** `should` returns the subject and its concerns in `Assessment<T>`. Applications decide how to combine and report concerns. `must` returns checked evidence tied to an immutable value and rule fingerprint; a changed value is checked again. Governing rules: R021, R031–R032.

## D11: Make requirement sentences executable

**Baseline:** `A valid team must have at least 3 administrators` declares a rule. Its noun and members phrase resolve through typed vocabulary declarations. The selector's return type determines whether counting uses occurrences or distinct identities. Governing rules: R033–R035.

## D12: Define subjects lexically

**Baseline:** Specific lexical constructs establish `it`. `its` and `their` are equivalent field projections for every subject type. Query rows have explicit names, and transformations establish the next row binding. Closures retain outer values through named captures. Governing rules: R017–R018, R039–R042.

## D13: Distinguish guaranteed projection from fallible selection

**Baseline:** Fallible selection returns Option. Projection of a field guaranteed by the static record type returns that field's declared type. Optional fields remain optional. Dynamic trees use tagged nodes and explicit decoding, and one-node selection reports ambiguity when several nodes match. Governing rules: R044–R046.

## D14: Keep collection shape and cardinality explicit

**Baseline:** `take` returns a List. First-element extraction returns Option. Grouping returns an ordered `List<Group<K,T>>`. Scalar aggregation ends a query and names the projected numeric value. Joins create explicit pairs and preserve multiplicity. Governing rules: R039–R046.

## D15: Define exact count and percentage boundaries

**Baseline:** `all`, `any`, and `none` have fixed empty-population truth values. Count thresholds use Nat. Percentage thresholds use exact integer arithmetic, so boundary cases stay precise. A percentage test on an empty population evaluates to false. `most` means strictly more than half. Domain words such as `many` and `few` are expressed through named rules with explicit thresholds. Governing rules: R036–R038.

## D16: Support repetition with explicit state

**Baseline:** `from` produces transformed collections. `for each` provides ordered effectful iteration. `repeat` carries typed state and completes through `finish`. Recursion and first-class functions support general algorithms. Mutable Cells require State authority and stay within their task boundary. Governing rules: R047–R049.

## D17: Give numbers language-level contracts

**Baseline:** Int is signed and arbitrary-precision. Number is an exact rational. Nat represents checked non-negative integers. Arithmetic results keep stable static types. Approximate and bounded machine arithmetic use explicit operations. Backends implement these contracts through native or software support. Governing rules: R009–R011, R073.

## D18: Separate numeric value from presentation

**Baseline:** Numeric literals use one grouping grammar, and version 0.1 requires digits on both sides of a decimal point. Number-word parsing and formatting live in the library with explicit locale and policy. Governing rules: R009–R010, R012.

## D19: Separate fixed duration from calendar time

**Baseline:** Fixed unit literals produce exact durations. Calendar operations receive an explicit calendar, timezone-data version, and transition policy. Series define event order, duplicate-key handling, and half-open windows. Clock access uses a capability. Governing rules: R050–R052.

## D20: Use capabilities for resource authority

**Baseline:** Effects declare possible actions; capability handles authorize specific resources. The manifest requests bounded grants, and the runtime issues the handles that were actually granted. Dependencies receive handles explicitly. Credentials are resolved by the authorized host. Governing rules: R053–R056, R065–R067.

## D21: Preserve semantics during optimization

**Baseline:** Optimization preserves values, ordering, termination behaviour, and observable effects. Parallel query requests keep the query's specified result semantics. Concurrent task batches use their own declared interleaving contract. Performance work is evaluated on the selected backend. Governing rules: R005, R043, R057–R058, R073.

## D22: Treat native formats as structured values

**Baseline:** String, Text, Json, Html, Markdown, and Ui have distinct contracts. Literal interpolation inserts typed values into defined positions. Pinned format profiles define parsing, escaping, validation, and rendering. Governing rules: R012, R059–R061.

## D23: Carry service state with intelligence results

**Baseline:** Intelligence services use provider adapters and the standard call syntax. Results carry the relevant completion state, uncertainty, partial data, confidence, and provenance. Storage and delivery produce their own receipts. Fallbacks, retries, and downstream actions are explicit workflow steps with the required authority. Governing rules: R062–R064.

## D24: Use domains as general namespaces

**Baseline:** `domain` is a general namespace construct for mathematics, compilers, media, commerce, and other areas. Imports and exports are explicit. Version 0.1 keeps module dependencies acyclic. Package locks include module interfaces, vocabulary, rule fingerprints, adapters, and format versions. Governing rules: R065–R067.

## D25: Tie verification to implementation layers

**Baseline:** The 0.1 package includes a grammar-derived syntax checker, executable semantic reference models, source conformance cases, and verification reports. Each report identifies the implementation layer it exercises. Full source execution and integration checks are added as the compiler and runtime are implemented. Governing rules: R002, R068–R076.

## Revision process

These decisions establish baseline 0.1. Subsequent revisions follow R076. Grammar changes update syntax cases; semantic changes update the decision ledger and the relevant conformance tests.

Grammar validation exposed a shared parser state for names such as `first or zero`. Declaration and call names now use separate delimited grammar states. A whole phrase can be escaped with backticks when an unparenthesized reference or a declaration delimiter would otherwise divide the name. Escaped and unescaped forms resolve to the same normalized binding.

ApplicationUrls is an explicit host-issued application namespace grant. Its
manifest kind is application_urls; root is a slash-rooted lexical URL prefix
ending in slash, and maximum_bytes is positive and at most4096. Host identity,
lifetime and revocation are checked even when an application-aware operation
receives an absolute HTTPS URL. Namespace checks never access the filesystem.
Pure SafeUrl construction accepts HTTPS only; relative paths require this grant.

JSX capitalized tags resolve Card to public pure card(properties, children), and
Cards.Card to imported Cards.card. Property records and List<Ui> children are
ordinary typed expressions; attributes precede children, and nested children
complete before their parent call. Application hosts own interactive effects
through a separate typed boundary. Static Ui operations generate no event code.

Empty textual insertions contribute no leaf. Empty emphasis, strong and code-span nodes then disappear, and an empty paragraph disappears. This normalization keeps source-hole documents representable in CommonMark and stable through rendering and parsing. Private Markdown carriers reject NUL; the primary external parser applies CommonMark's NUL replacement rule before carrier validation. Other Unicode scalars retain their value during serialization.

## Clarifications

### Delimited and referenced phrases

Declaration and call names use separate delimited grammar states. A whole phrase can be escaped with backticks when an unparenthesized reference or declaration delimiter would otherwise divide the name. Escaped and unescaped forms resolve to the same normalized binding.

### Structured Text

Text uses Paragraph and Section blocks with Literal, Span, and LineBreak inlines, together with TextSpan, TextAnnotation, and TextProvenance. Checked operations create its root. Equality includes the complete structure and metadata, and Text has no ordering.

### HTML, Markdown, and JSX

Html, Markdown, Ui, and SafeUrl are checked immutable structures with structural equality. Pure operations construct, parse, compose, convert, and render them. CommonMark uses the pinned safe profile with raw HTML disabled. Safe HTML follows an explicit element, attribute, and nesting policy. Relative paths require explicit application URL authority.

JSX capitalized tags resolve to typed pure component functions. Property records and children are ordinary typed expressions. Attributes evaluate before children, nested children complete before their parent call, and application hosts own interactive effects through a separate typed boundary.

Code-span insertion replaces line breaks with spaces and nonempty code blocks end with LF. Markdown soft breaks and adjacent text normalize to scalar text content. Empty textual insertions contribute no leaf, and empty emphasis, strong, code-span, and paragraph nodes disappear during normalization.
