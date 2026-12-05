# Rava 0.0.2 · Normative standard-library contracts

This document defines the primitive and native facilities used by `SPECIFICATION.md`. The implicit `Core` prelude exports the names below; user modules use qualification when they need an overlapping name. Mathematical notation describes the contracts, while `grammar.lark` defines their source spelling. `T`, `K`, and `E` are universally quantified type metavariables. Parenthesized `X<T,E>` corresponds to source `X of (T, E)` for ordinary named generic types. The grammar defines the readable core forms.

Effects are empty unless stated. Each operation evaluates its arguments once in written order. Retries, network fallback, clock reads, payload logging, and outcome consumption require an explicit contract. External operations return typed outcomes. Situation names in the mathematical descriptions are relative to their owning type; source uses type qualification, such as `RangeIssue.Negative`. Each external situation family is closed to the cases enumerated by its adapter interface. A declared `Other` case carries a safe diagnostic code for an unclassified foreign failure. Adapters must map foreign failures to the declared situation type.

## 1. Core type inventory

`Int`, `Nat`, `Number`, `Float64`, `Bool`, `Unit`, `String`, `Text`, `Bytes`, `Duration`, `Instant`, `Index`, and `Position` have the meanings in the main specification. Float64 is an opaque IEEE-754 binary64 representation used by explicitly named approximate operations. Ordinary decimal literals have type Number. Float64 comparison uses dedicated approximate operations.

`Option<T>` is `present(T) | absent`. `Outcome<T,E>` is `perfect(T) | imperfect(E)`. `Pair<A,B>` has read-only fields `left: A` and `right: B`. `List<T>`, `Set<T>`, and `Dictionary<K,V>` are immutable carriers with the equality requirements specified in R015. Empty list literals need an expected element type or sufficient local monomorphic constraints.

`Group<K,T>` is a record with `key: K` and `items: List<T>`. A query group stage produces `List<Group<K,T>>` with the ordering defined in R040. Index and Position each expose `value: Nat`; their constructors are opaque. Position begins at one. Extraction checks the Index against the selected collection and returns Option.

`RuleViolation<T>` contains `subject: T`, `rule_name: String`, `rule_fingerprint: String`, `explanation: Text` and `evidence: RuleEvidence`. It is immutable; default formatting excludes the subject. `Concern` contains rule identity, explanation and evidence; applications choose their severity policy. `RuleEvidence` has `part: String` (the false part of the rule, as written), `checked: Nat` and `held: Nat` (how many members a quantity checked and how many satisfied its predicate; both 0 when the part is not a quantity, and `held` is 0 for a qualified quantity over a Set), `needed: String` (the bound as written, such as `at least 90%`, or empty) and `positions: List of Position` (every member that decided the result, in list order; empty for a Set). A program that wants to name those members takes them from the subject with the positions; the evidence itself holds no input values. `Assessment<T>` has `value: T` and `concerns: List<Concern>`. `Validated<T,r>` is an opaque checked value indexed by rule identity; only the language's rule-checking primitive can create it. Its public projection `value` returns T.

Opaque capabilities include `FileRead`, `FileWrite`, `Network`, `Clock`, `Random`, `Console`, `State`, and `TaskAuthority`. Effect labels are separate compile-time labels, even where they share a readable spelling with a capability type. `SpeechProvider`, `TextProvider`, and `MailProvider` are attenuated network/credential capabilities with opaque credentials.

`RelativePath` is a validated path relative to a capability’s root. `Audio` contains validated media bytes, container/codec identity, and available sample metadata. Json, Html, Markdown, and Ui are typed native document trees. Each has private constructors for states that the surface format compiler guarantees. The canonical type name is `Json`; `jsx` literals produce Ui.

## 2. Numeric and collection primitives

| Operation and labels | Contract |
| --- | --- |
| `as number(value: Int)` | Number with denominator one; exact. |
| `as natural(value: Int)` | Outcome<Nat,RangeIssue>; negative becomes imperfect(Negative). |
| `as integer(value: Nat)` | The Int with the same value; total. |
| `index(value: Nat)` | Index wrapping that value. Collection bounds are checked during extraction. |
| `position(value: Nat)` | Outcome<Position,RangeIssue>; zero becomes imperfect(ZeroPosition). |
| `as index(value: Position)` | Index(value − 1). |
| `as position(value: Index)` | Position(value + 1); arbitrary precision prevents overflow. |
| `size(of: List<T> or Set<T> or Dictionary<K,V>)` | Nat; defined for the three stated carriers. |
| `unique values(in: List<T>)` | Set<T>; duplicate equal values collapse. T supports equality. |
| `ordered values(in: Set<T>)` | List<T> sorted ascending; T supports order. |
| `ordered entries(in: Dictionary<K,V>)` | List<Pair<K,V>> sorted by key ascending; K supports order. |
| `append(value: T, to: List<T>)` | A new List with value after the existing elements. |
| `concatenate(left: String, right: String)` | Exact scalar-sequence concatenation. |
| `concatenate lists(left: List<T>, right: List<T>)` | Left's ordered elements followed by right's. |
| `total(in: List<Int>)` / `total(in: List<Number>)` | Sum in the element type; zero for empty. A single constrained intrinsic supports these two signatures. |
| `average(in: List<Int> or List<Number>)` | Option<Number>; absent only for empty, exact rational average otherwise. |
| `minimum(in: List<T>)`, `maximum(in: List<T>)` | Option<T>; T supports order. Equal extrema select the first representative. |
| `checked dictionary(in: List<Pair<K,V>>)` | Outcome<Dictionary<K,V>,DuplicateKey<K>>; rejects the first repeated equal key in source order. |
| `combined sets(left: Set<T>, right: Set<T>)` | Union. |
| `shared values(left: Set<T>, right: Set<T>)` | Intersection. |
| `excluding values(from: Set<T>, in: Set<T>)` | Set difference, left minus right. |
| `contains(value: T, in: Set<T>)` | Bool under T’s checked equality contract (R015). |
| `combine assessments(first: Assessment<T>, second: Assessment<T>)` | Outcome<Assessment<T>,AssessmentIssue>; subjects must be equal. Concerns concatenate in argument order, retaining duplicates. T supports equality. |

The prelude’s constrained intrinsics resolve through their operation identity and the enumerated carrier constraints. User-defined operations with different meanings require distinct names.

Every comparison-dependent operation uses R015's contract, including selected
keys nested in records, variants and collection elements. Set construction keeps
the first representative of each equal class. Dictionary literals retain the
later value for an equal key; checked construction rejects the first duplicate.
Grouping/uniqueness keep their first group/row, and ordering remains stable.
Selected key cost is incurred for each reached comparison. Pure collection size,
projection and extraction keep their comparison-free behavior.

A set literal `a set of Int with [1, 1, 2]` denotes the two-element set. A dictionary literal evaluates each key/value pair left to right and retains the last value for a repeated equal key. The literal uses this last-value policy consistently. Use checked dictionary when duplicates must be rejected. Json object literals, unlike dictionary literals, reject duplicate keys.

`ArithmeticIssue` has the single case `DivisionByZero`. Negative arithmetic results retain their ordinary numeric type. `RangeIssue` is `Negative | ZeroPosition | OutOfRange`. `AssessmentIssue` is `DifferentSubjects`. Machine-width conversion takes a declared signedness and width and returns Outcome<Bits,RangeIssue>. Checked fixed-width arithmetic reports OutOfRange; named wrapping operations use modular arithmetic. Ordinary Int arithmetic retains arbitrary precision.

`round number(value: Number, places: Nat, mode: RoundingMode)` returns a Number with a finite decimal expansion and the requested rounding. RoundingMode is `TowardZero | Floor | Ceiling | NearestTiesEven`. The number of places counts decimal fractional places. A rounding receipt can be obtained through `round with receipt` and carries both original and rounded values. A monetary domain type specifies currency and rounding policy separately from its underlying numeric representation.

`approximate(value: Number)` returns Outcome<Float64,FloatIssue>; finite overflow gives imperfect(Overflow). `approximate add(left: Float64, right: Float64)` returns Float64 using round-to-nearest, ties-to-even and the standard non-finite values. `approximately equal` takes an explicit tolerance and returns Bool; a NaN operand gives false. Exact and approximate arithmetic remain separate operation families. Numerical conformance tests cover each approximate operation.

## 3. Sequential batch processing

`map outcomes(in: List<A>, using: Function(item of A) ret (Outcome of B because E) requires [])` returns `List<Outcome<B,E>>`. It executes the callback for every element in input order. Imperfect is an ordinary retained element. The pure version permits no external effects.

`process sequentially(in: List<A>, using: Function(item of A) ret (Outcome of B because E) requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task])` returns `List<Outcome<B,E>>` and declares that fixed upper-bound effect set. Subeffecting accepts callbacks that use any subset. Capability handles still come from the caller's explicit arguments and captures.

`collect perfect(in: List<Outcome<T,E>>)` returns `Outcome<List<T>,BatchIssues<E>>`. If all are perfect, their values are preserved in order. Otherwise it returns every imperfect reason with its input Index. `partition outcomes` instead returns a record with indexed perfect values and indexed imperfect reasons. Both inspect existing outcome values.

`process until imperfect` invokes a callback in order and stops after the first imperfect result. Its result includes the completed perfect values, the failing index and reason, and the remaining suffix. This makes attempted and unprocessed items explicit. Effects completed by earlier callbacks keep the status defined by their own operation contracts.

## 4. Typed selectors and DataTree

A DataTree node is one of NullNode, BoolNode, NumberNode, StringNode, ListNode, or ObjectNode. NumberNode contains an exact finite decimal value. Objects have unique String keys; lists have an explicit order. Parsing Json into a DataTree preserves these properties. Schema validation is an explicit operation returning Outcome<ValidatedTree,SchemaIssue>.

The selector profile uses this grammar:

```text
selector  := step (" > " step)*
step      := identifier | "*" | identifier "[" index "]"
identifier:= ASCII letter or underscore followed by ASCII letters/digits/underscores
index     := one or more decimal digits
```

`>` moves exactly one child edge. A plain identifier selects an object field. `[index]` selects an element from a named list field. `*` selects all immediate children: list order for lists, Unicode-scalar key order for objects, and an empty result for scalars. Selectors are case-sensitive. The selector compiler canonicalizes whitespace in the fixed separators. Additional traversal forms require a profile-version update.

`compile selector(source: String)` returns Outcome<Selector,SelectorIssue>. Invalid syntax carries its offset. `select nodes(in: DataTree, using: Selector)` returns `List<DataNode>` in traversal order. A missing child yields no match; incompatible traversal kinds produce no matches. Schema validation and typed decoding are separate operations.

`select one(in: DataTree, using: Selector)` returns Outcome<Option<DataNode>,SelectionIssue>. Zero gives perfect(absent), one gives perfect(present(node)), and multiple gives imperfect(Ambiguous) with match count and safe locations. `decode node(as: schema, from: DataNode)` returns an outcome; the schema is supplied as a typed codec value.

`replace one(in: DataTree, using: Selector, with: DataNode)` returns Outcome<DataTree,SelectionIssue>. Exactly one match is required; zero gives Missing and multiple gives Ambiguous. It returns a new immutable tree. A schema-validated tree loses its certificate after replacement until revalidated. The selector and operation together determine traversal and result cardinality.

`extract path` in R045 uses a statically typed dot-field path whose segments must exist in the type. Dynamic DataTree navigation uses the selector API described here. Source syntax selects the appropriate operation.

## 5. Time, series, and streams

`now(using: Clock)` returns Outcome<Instant,ClockIssue> and has Clock effect. An unavailable clock is imperfect(Unavailable). Instant is the exact POSIX-style epoch offset defined in R051. The fixed-duration units are integer multiples of a nanosecond: microsecond 1,000; millisecond 1,000,000; second 1,000,000,000; minute 60 seconds; hour 60 minutes; day 24 hours; week seven days.

`elapsed(from: Instant, to: Instant)` returns Outcome<Duration,TimeIssue>; reversed instants produce NegativeDuration. `add duration(to: Instant, duration: Duration)` returns Instant; its arbitrary-precision representation does not overflow. `calendar advance(from: CivilTime, by: CalendarPeriod, using: CalendarContext)` returns Outcome<CivilTime,CalendarIssue>. A CalendarContext supplies timezone-data version, calendar identity, gap policy, overlap policy, and end-of-month policy. The caller supplies every CalendarContext policy.

`Series<T>` contains `events: List<Event<T>>`, where Event has `at: Instant`, `sequence: Nat`, and `value: T`. `make series(events: List<Event<T>>)` returns Outcome<Series<T>,SeriesIssue> after stable sorting by (at, sequence) and rejecting duplicate pairs. `SeriesIssue` is DuplicateEventKey. Equal timestamps are legal with distinct sequence numbers.

`window events(in: Series<T>, from: Instant, until: Instant)` returns Outcome<Series<T>,TimeIssue>; start equal end produces an empty series, start greater end gives ReversedBounds, otherwise it retains events in the half-open interval. `recent events(in: Series<T>, duration: Duration, reference: Instant)` is the same window with start = reference − duration. Its source call is `call recent events(in: series, duration: duration, reference: instant)`.

`open stream` is provided by a specific source adapter and returns a resource outcome. A Stream<T,E> capability supports `next item(from: stream)` returning Outcome<Option<T>,E>. Each call advances the stream by one pull. `close stream(stream: stream)` returns Outcome<Unit,CloseIssue>. Closing consumes the owning handle even if cleanup reports a problem; source reuse is a static resource error. An adapter-observed external closure before a legal pull produces its typed Closed situation through E. A pull temporarily borrows the owning handle exclusively; ownership remains with the caller. Shared concurrent pulling is forbidden unless the adapter exposes a separately synchronized type.

Streams and exclusive resource handles are affine, with at most one live owner. Moving an affine value transfers ownership and invalidates the previous binding. Records, pairs, lists, and closures that contain an affine value inherit that ownership rule. Copying an affine value, comparing it for equality, inserting it into a Set, capturing it in a reusable closure, or sending it to a task is a static error unless the API provides a separately typed transfer mechanism. Shared immutable data and ordinary attenuated capability handles keep their usual ownership rules. Every reachable exit accounts for an owned stream by closing it, returning ownership, or passing it to a documented consuming operation. Dropping the final owner is a static resource error. Consuming operations report close and commit status through their own outcomes.

## 6. File and persistence operations

`path(value: String)` returns Outcome<RelativePath,PathIssue>. It rejects an absolute path, NUL, empty path, and any `..` component. Dot components are normalized away. Separators are the portable `/`; a platform backend maps them to the actual filesystem after capability checks. Runtime access additionally checks resolved resources and symlinks.

`read file(from: RelativePath, using: FileRead)` returns Outcome<Bytes,FileReadIssue> and has FileRead effect. The capability supplies the allowed root, byte limit, and sharing policy. FileReadIssue is Missing, Denied, TooLarge, InvalidPath, Interrupted(PartialRead), or Other(SafeDiagnostic). The operation enforces the granted maximum. Oversized input produces TooLarge; a missing file produces Missing.

`encode utf8(from: String)` returns Bytes with the exact UTF-8 encoding and no effect. `plain text(from: Text)` returns String by concatenating inline textual leaves, separating paragraph blocks by two LF characters, and omitting styling annotations; the result retains textual content while omitting language, styling, and provenance metadata. `decode utf8(from: Bytes)` returns Outcome<String,DecodeIssue>, with MalformedUtf8 or perfect(String). `decode audio(from: Bytes)` returns Outcome<Audio,AudioIssue>, including UnsupportedContainer, UnsupportedCodec, MalformedMedia, LimitExceeded, or AmbiguousTracks. `audio info(from: Audio)` returns AudioInfo (container, codec, frames, rate, channels, selected_track, duration and encoded_identity); `audio bytes(from: Audio)` returns the original encoded Bytes. They are pure operations: a file read and a decoder have different outcome sources.

`save file(content: Bytes, to: RelativePath, using: FileWrite)` returns Outcome<WriteReceipt,FileWriteIssue> and has FileWrite effect. Its default contract creates a new file. An existing target produces AlreadyExists. Replacing an existing file requires `replace file` with an expected content hash; a mismatch gives Conflict. The capability limits writable roots, total bytes, and whether durable atomic replacement is available.

WriteReceipt has `path: RelativePath`, `byte_count: Nat`, `content_hash: String`, `persistence: Persistence`, and `atomic: Bool`. Persistence is Accepted, Written, or Durable. A save operation requested in Durable mode returns perfect only with a Durable receipt; unsupported durability produces UnsupportedGuarantee. The default requested mode is Written. The platform operations and failure handling must satisfy the requested crash-safety or atomicity contract.

FileWriteIssue is Denied, AlreadyExists, Conflict, TooLarge, UnsupportedGuarantee, Interrupted(WriteState), or Other(SafeDiagnostic). WriteState explicitly distinguishes NoWrite, PartialWrite, and CommitUnknown, with whatever verified byte count/hash can be reported. An imperfect result reports the observed write state. Multi-service transactions require a separate contract.

## 7. Cells, tasks, and explicit concurrent effects

`new cell(value: T, using: State)` returns Cell<T> and has State effect. `read cell(from: Cell<T>)` returns T; `write cell(to: Cell<T>, value: T)` returns Unit; both have State effect. The Cell itself is the necessary handle for access. After type and lifetime validation, these operations return their declared value or report a host fault. Cells remain within their concurrent task boundary.

`run tasks(in: List<Function () ret (Outcome of T because E) requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task]>, maximum: Nat, using: TaskAuthority)` returns Outcome<List<Outcome<T,E>>,TaskIssue<T,E>>. The callback type declares the listed maximum effect set plus Task, and individual jobs may use any subset. `maximum` is a positive Nat; zero returns InvalidLimit before any job starts.

The operation admits at most maximum concurrent jobs. It is collect-all: one imperfect job does not stop others. The list result follows submission order. TaskIssue is InvalidLimit, AdmissionDenied, Cancelled(PartialBatch<T,E>), or HostInterruption(InterruptedBatch<T,E>). InterruptedBatch contains a SafeDiagnostic and the retained PartialBatch. PartialBatch contains total:Nat, settled:List<Indexed<Outcome<T,E>>>, unstarted:List<Index>, interrupted:List<TaskInterruption>, and events:List<TaskEvent>. Each input index belongs to one result category. TaskInterruption records index, diagnostic, commitment:CommitState and cancellation_acknowledged:Bool. A supervisor reports host-process disappearance when it observes that event.

A callback may create a private Cell after it starts. Pre-existing Cells and exclusive streams remain with their owning task. The compiler checks capture transferability, while shareable capability handles retain their attenuation. Adapters define whether each resource is serialized or supports concurrent operations. The scheduler permits interleavings consistent with callback order and resource contracts. Performance depends on workload and backend, and remote delivery follows the service adapter's contract.

`run until imperfect(in: List<Function () ret (Outcome of T because E) requires [FileRead,FileWrite,Network,Clock,Random,Console,State,Task]>, maximum: Nat, using: TaskAuthority)` returns TaskReport<T,E> with state:TaskStop and progress:PartialBatch<T,E>. It closes admission at the first imperfect completion observed by the scheduler and settles every admitted job. TaskStop is Completed, Imperfect(Index), InvalidLimit, AdmissionDenied, Cancelled, or HostInterruption(SafeDiagnostic). Results and index lists follow submission order. TaskEvent has sequence:Nat, index:Index and kind:TaskEventKind; kinds are Admitted, Settled, CancellationRequested, CancellationAcknowledged and Interrupted. Sequences follow coordinator observation order.

TaskAuthority is granted by the host through a named `kind = "task"` manifest grant with `maximum_tasks` as a positive integer. Its concurrency allowance is shared by batches. Each batch also respects its own requested maximum. Suspended parent callbacks release their execution permit while nested batches run; resident-worker and nesting budgets bound the remaining storage. All workers are joined before the batch call returns. An empty batch with a valid positive allowance completes with an empty result; zero returns InvalidLimit before job effects.

Native and reference workers have separate managed runtimes. Immutable graphs and approved capability handles transfer with their sharing relationships, authority, revocation state and quotas. Captured or returned Cells and exclusive streams are rejected. Workers can create private Cells and open local streams, closing those streams before normal completion. Cancellation stops new admission and reaches running service calls and control-flow checkpoints. A bounded cleanup interval permits typed partial responses and stream closure. Faults preserve settled outcomes and classify the interrupted job. File/service receipts retained in outcomes carry the detailed external commitment state; an interrupted callback with started external work records Unknown.

## 8. Native document profiles

### Structured Text

```text
Text (checked construction, read-only fields)
    content: List<TextBlock>
    language: String
    annotations: List<TextAnnotation>
    provenance: List<TextProvenance>

TextBlock = Paragraph(List<TextInline>) | Section(Text) | Joined(List<Text>)
TextInline = Literal(String) | Span(TextSpan) | LineBreak
TextSpan = { children: List<TextInline>, annotations: List<TextAnnotation> }
TextAnnotation = { name: String, value: String }
TextProvenance = { source: String, operation: String, reference: Option<String> }
TextLanguagePolicy = RequireSame | PreserveEach
TextIssue = InvalidLanguage | InvalidAnnotation | InvalidProvenance
          | LanguageConflict(Pair<String,String>)
```

Joined retains complete Text pieces and concatenates their projected content without inserting a separator between pieces. Empty pieces retain metadata. When a Joined block occurs between other blocks, the surrounding paragraph boundaries remain. Existing exhaustive TextBlock matches include the Joined case.

Paragraph and Span preserve child order. Section embeds an existing Text and retains its metadata at that boundary. Annotation lists retain their order and duplicate names. Annotation values are ordinary textual data; later renderers select recognized styling annotations through their own format contracts. Provenance entries record supplied origin information; service adapters populate their checked response provenance.

#### Operations

```text
make plain text(from: String) -> Text
make text(content: List<TextBlock>, language: String,
          annotations: List<TextAnnotation>, provenance: List<TextProvenance>)
    -> Outcome<Text,TextIssue>
plain text(from: Text) -> String
compose text(first: Text, second: Text, policy: TextLanguagePolicy)
    -> Outcome<Text,TextIssue>
```

The constructor signatures are `make plain text(from: String)`, `make text(content: List<TextBlock>, language: String, annotations: List<TextAnnotation>, provenance: List<TextProvenance>)`, and `compose text(first: Text, second: Text, policy: TextLanguagePolicy)`.

`Rava.Text.join text(from: List<Text>)` returns a Text containing the supplied pieces in one Joined block. The empty list returns empty content with language `und`. The outer language is the common language of all pieces, or `und` when they differ; outer annotations and provenance are empty, while each piece keeps its originals. `+` and `plus` on two Texts use these same semantics. Use the bulk function for long lists: repeated binary joins nest their results and repeat validation under the existing Text limits.

All operations are pure. Arguments evaluate once in written order. They share managed value storage and follow existing runtime allocation budgets. Literal `text"value"` lowers to the same constructor as make plain text: one Paragraph containing one Literal, language `und`, empty annotation/provenance lists. Newlines supplied inside a String remain literal content. An empty String produces one empty paragraph. An explicitly empty content list is also valid; these values project to the same empty String but retain their different tree structure.

`make text` validates the language and all newly supplied metadata, including Span annotations. Language tags use RFC5646 section2.1 well-formed syntax (normal, private-use and grandfathered forms), at most255 ASCII bytes, with duplicate variants and extension singletons rejected. Store ASCII lowercase consistently. Validation is deterministic and uses the fixed grammar, without registry lookups or linguistic detection. A missing/empty language is InvalidLanguage; callers use `und` explicitly when the language is unspecified. Registry-based tag membership remains outside this syntax profile. Reference: https://www.rfc-editor.org/rfc/rfc5646.html#section-2.1.

Annotation names are nonempty, at most128 Unicode scalar values, and contain no control characters; their values may contain arbitrary Unicode content within the overall text budget. Provenance source/operation are nonempty, each at most256 scalar values, with no control characters. A present reference is nonempty, at most4096 scalar values, with no control characters; absent is valid. Metadata validation reports the first issue in the order language, root annotations, root provenance, then content traversal in source order. Resource-budget failures use the runtime's limit fault, separately from TextIssue.

`plain text` traverses content in order. Literal contributes its String, LineBreak one LF, and Span the concatenation of its children. Paragraph leaves are separated by exactly two LF characters, except at Joined piece boundaries, where the adjacent paragraphs concatenate. Sections contribute their contained paragraph leaves and add no independent separator. Empty paragraphs remain paragraph leaves; empty sections contribute none. Metadata and styling are omitted from this projection. Default terminal display uses the same content projection and existing terminal escaping. Plain-text call results and rule-explanation content retain their established values; any change from the old private-carrier debug display is documented in the working guide.

`compose text` always keeps the two input documents as ordered Section children. Under RequireSame, normalized language tags must be equal; otherwise return LanguageConflict with the two tags. Under PreserveEach, any pair of tags is accepted. The composite root language is the shared tag when equal, otherwise `und`. Composite root annotations/provenance are empty because the complete original metadata remains on the two Section values. Composition never rewrites child metadata, merges paragraphs or infers a language. Each policy is explicit at the call site. Empty documents follow the same structure-preserving rule.

#### Ownership, lifecycle and bounds

Text contains only immutable content and metadata. Existing graph tracing handles shared descendants, returns, captured values, list storage, Cells and scope renewal. A Text cannot contain callable values, capability handles or mutable nodes through its typed shape. Direct core/ABI construction of the private Text root is rejected; the runtime constructors validate values before publication. Read-only projection exposes validated fields using their exact types.

Use checked traversals with a maximum nesting depth128, 16,384 visited content/metadata nodes, and1MiB of aggregate content/metadata UTF-8 plus1MiB of projected output. Count logical occurrences of shared subtrees for output/traversal limits, and allocate shared nodes only once where reused. Check string expansion, separators and temporary work before growth. Invalid or exhausted operations preserve their input values and release partial allocations. Runtime failure remains distinct from a typed metadata/composition issue.

Plain construction and projection should work within32KiB for small content. Repeated scope renewal and captured Text must remain bounded by live data. A repeated composition that exceeds nesting or output limits returns a bounded runtime failure rather than overflowing the Rust stack.

### JSON

A json literal creates a Json AST and follows the RFC 8259 grammar outside interpolation holes. Rava additionally rejects duplicate keys, invalid scalar escapes, and malformed UTF-8. Key ordering in serialized output follows source insertion order for a literal; equality of Json objects compares key/value contents independent of that order. Insertion order is retained for rendering. Canonical serialization sorts keys explicitly, so equal objects have a shared ordering policy.

A hole accepts Json, String, Int, Bool, or FiniteDecimal. `FiniteDecimal` is an opaque exact rational whose reduced denominator has only factors 2 and 5. `finite decimal(value: Number)` returns Outcome<FiniteDecimal,JsonIssue>; a non-terminating decimal gives NonTerminatingNumber. Number insertion uses this checked conversion. Option, arbitrary records, capabilities, and approximate floats use explicit encoders that return Json. Holes occupy complete JSON value positions; keys and quoted string fragments use JSON literal syntax.

`parse json(from: String)` returns Outcome<Json,JsonIssue>. `render json(value: Json)` returns String, without effects. `render canonical json` explicitly sorts object keys by scalar sequence and emits exact minimal decimal numbers, preserving array order. JsonIssue is MalformedSyntax, DuplicateKey, NonTerminatingNumber, or UnsupportedValue. Duplicate keys produce DuplicateKey.

### HTML

The concrete pure operations are:

```text
safe url(from: String) -> Outcome<SafeUrl,FormatIssue>
safe application url(from: String, using: ApplicationUrls) -> Outcome<SafeUrl,FormatIssue>
url text(value: SafeUrl) -> String
parse html(from: String) -> Outcome<Html,FormatIssue>
parse application html(from: String, using: ApplicationUrls) -> Outcome<Html,FormatIssue>
render html(value: Html) -> String
parse markdown(from: String) -> Outcome<Markdown,FormatIssue>
render markdown(value: Markdown) -> String
markdown to html(value: Markdown) -> Outcome<Html,FormatIssue>
markdown to application html(value: Markdown, using: ApplicationUrls) -> Outcome<Html,FormatIssue>
ui text(from: String) -> Ui
ui fragment(children: List<Ui>) -> Ui
ui from html(value: Html) -> Ui
ui to html(value: Ui) -> Html
render ui(value: Ui) -> String
```

FormatIssue is the closed nullary family `MalformedSyntax | UnsupportedContent | UnsafeUrl`. Resource exhaustion uses the existing compiler/runtime limit fault. Source errors are E_FORMAT/R059 for malformed bodies or unsupported markup, E_TYPE/R060 for insertion/property mismatches, E_SCOPE for missing names and E_PRIVATE for inaccessible components. Labels point to original identifier/tag/property bytes within the immutable SourceFragment. Render operations return a String because their input is a validated representable document.

Html, Markdown, Ui and SafeUrl remain distinct nominal opaque values with structural equality and no ordering. Html/Ui root storage uses checked immutable text/element/attribute trees. Ordinary attributes retain text; URL attributes retain validated URL identity. Markdown retains a checked CommonMark event/tree representation, including block and inline structure, code content, link destinations/titles and list properties. It is not stored as an unchecked source string. Private storage may reuse managed DataNode carriers with an exact internal schema; the core and runtime validate that schema before use. Record construction/projection cannot forge or expose private roots. Node/attribute source order is preserved; serialized HTML names are lowercase. The implementation records its exact normalized shapes/opcodes in this design before adding them.



The safe Html profile accepts well-nested element trees, text, and quoted attributes. Tags and attribute names are ASCII identifiers with optional hyphens. Void elements are area, base, br, col, embed, hr, img, input, link, meta, param, source, track, and wbr; they have no children or closing tag. Every other element closes normally or uses the profile's explicit self-closing form. Mixed-case HTML names normalize to lowercase.

The safe profile includes ordinary structural HTML and leaves active content such as script, style, iframe, object, embed, base, link, inline styles, and `on...` attributes outside the profile. URL-bearing attributes use SafeUrl values or literals checked by the same validator. SafeUrl accepts HTTPS and capability-approved relative application paths. Relative application paths belong to the application URL namespace and are never interpreted as filesystem paths. Additional schemes or active-content features require their own typed profile version.

`parse html(from: String)` returns Outcome<Html,FormatIssue>; malformed structure produces an imperfect result. `render html(value: Html)` returns escaped String. In text holes, String and Text become escaped text nodes; Html inserts a typed child subtree. Attribute holes occupy the entire quoted attribute value. URL attributes require a SafeUrl produced by its checked constructor. Compile-time literal URLs can be checked by the same rule.

ApplicationUrls uses explicit host grants with manifest kind `application_urls`, lexical slash-rooted prefix `root` ending in slash, and positive `maximum_bytes` at most4096. Relative URL approval checks namespace boundaries, percent escapes and traversal before canonicalization. Grant validation checks host identity and lifetime without filesystem or network access. The exact executable element/attribute/nesting policy is recorded in [its design record](https://github.com/ravalang/rava/blob/main/docs/design/27-html-markdown-and-jsx.md).

### Markdown

Markdown uses CommonMark 0.31.2 with raw HTML disabled in the safe profile. Inline String and Text holes become literal text nodes. A Markdown subtree is inserted at a whole-block hole. Conversion to Html applies the same URL and markup policy and returns an outcome for constructs outside that profile. Code blocks remain content.

### JSX / UI

A jsx literal creates Ui. Lowercase tags use the Html profile. A capitalized component name resolves to a public pure component function with a typed property record and typed children. Component calls run once during UI tree construction, in source order. Property names, property types, and required properties are checked. Literal holes accept Rava values according to the Ui typing rules.

UI integrations expose typed event descriptors bound by an authorized application host. Raw `on...` string attributes are rejected. Compilation and literal interpolation use the pure document-construction contract.

Across all profiles, `${identifier}` refers to one previously bound local. Inserted text remains content, so interpolation is evaluated once. `$$` is the literal-dollar escape. Format compilers check tags, attributes, escapes, and hole types. The general syntax parser checks literal envelopes; `CONFORMANCE.md` lists the format-body checks.

## 9. Audio and text intelligence contracts

`Transcript` has `content: Text`, `segments: List<SpeechSegment>`, `language: String`, `confidence: Option<Confidence>`, and `provenance: ServiceProvenance`. A segment has start and end Duration, text, and an optional speaker label. Confidence is an opaque Number in [0,1]. `confidence(from: Number)` returns Outcome<Confidence,ConfidenceIssue>, with OutOfRange for values outside that interval. `confidence value(from: Confidence)` returns the exact Number. Segment ranges satisfy start ≤ end and fit the verified audio duration when one is available. ServiceProvenance records adapter, provider, reported model identity, request identity where available, and requested features. Authentication credentials stay inside the opaque provider handle.

`transcribe audio(from: Audio, using: SpeechProvider)` returns Outcome<Transcript,SpeechIssue> and has Network effect. Features and limits are part of the provider handle's typed configuration. SpeechIssue is UnsupportedFeature, UnsupportedLanguage, InvalidCredential, Denied, RateLimited(RetryAdvice), Unavailable, DeadlineExceeded(CommitState), Cancelled(CommitState), Incomplete(PartialTranscript), InvalidResponse, Other(SafeDiagnostic), or Pending(PendingTranscription). RetryAdvice contains a provider-supplied duration or absolute instant when available. Retry scheduling is an explicit caller operation.

`summarize text(from: Text, using: TextProvider)` returns Outcome<Summary,TextServiceIssue> and has Network effect. Summary has content, coverage information, optional confidence, and provenance. TextServiceIssue has the corresponding service situations, with an optional typed partial Summary only where it exists. A perfect result requires a response that passes the requested content and structural validation.

`send message(to: List<Recipient>, content: EmailDocument, using: MailProvider)` returns Outcome<DeliveryReport,MailIssue> and has Network effect. Accepted-by-server is distinct from delivered-to-recipient. A partial delivery report preserves recipient-specific results. Recipients are supplied as program values or validated external input. Sending requires the corresponding MailProvider authority.

A provider is initialized with `configure speech(using: ProviderGrant)`, `configure text(using: ProviderGrant)`, or `configure mail(using: ProviderGrant)`, returning Outcome of the corresponding provider because InitializationIssue. Local configuration validates the exact adapter/version, service kind, declared features and the credential snapshot selected at launch. InitializationIssue is AdapterUnavailable, MissingCredential, IncompatibleVersion, InvalidConfiguration, Denied, or UnsupportedFeature. Configuration performs no network request. Missing or empty credentials produce MissingCredential; unavailable exact versions of a known adapter produce IncompatibleVersion. Deployment policy selects trial access or user-supplied credentials.

`Rava.Summary.summarize(from:, using:, style:, length:, focus:)` offers per-call
controls with named defaults. `SummaryStyle` is `Focused` or `Detailed`;
`SummaryLength` is `Brief`, `Words with Nat`, or `Automatic`. The defaults are
Focused, Brief (a 120-word target), and empty focus. The existing `summarize text`
primitive uses those defaults too. Detailed requests context and supporting detail;
Automatic omits the word target. Zero Words returns TextServiceIssue.Other with
code `invalid_summary_length` before submission. Empty focus selects the main
information; a supplied focus states the reader's interests.

Word targets guide generation. Completed replies are retained in full, with no
truncation or automatic retry. Existing source-unit coverage, token, byte, memory,
cancellation and partial-result rules apply to every style and length. Source
text remains input data. Provenance records effective style and target, the request
body digest and a digest of nonempty focus. InputCoverage keeps the source identity.
The provider's request identity remains distinct from the request-body digest.

### Executable adapter profile

Speech payload operations are implemented by `openai-speech`, `assemblyai-speech` and `deepgram-speech`. Structured summarization is implemented by `openai-text`, `xai-text`, `anthropic-text`, `gemini-text`, `groq-text` and `deepseek-text`. Mail submission is defined below. [The design record](https://github.com/ravalang/rava/blob/main/docs/design/31-speech-and-structured-summarization.md) fixes the request, response, resource and native-embedding contracts; [the working guide](https://github.com/ravalang/rava/blob/main/docs/guides/INTELLIGENCE-SERVICES.md) supplies complete programs.

Speech preserves checked media bytes, validates the requested timestamp/speaker profile and returns structured Text with normalized reported language or `und` when absent. Segment timestamps are exact rational values checked before rounding into Duration. Input duration is metadata: lossless duration mismatch beyond one millisecond and contradictory segment bounds are InvalidResponse; compressed playback duration can be shorter than the untrimmed decoder timeline. Interrupted transport or cancellation/deadline preserves validated transcript content in Incomplete. Confidence remains absent when the provider does not supply a matching measurement.

Summarization supplies explicit source units and a strict structured-output schema. It validates paragraphs, language, model, reference membership and completion. The complete policy retains incomplete coverage as a PartialSummary; allow-partial permits a completed response with coverage.complete=false. Provider incomplete status remains an Incomplete outcome when validated content is available, and Refused retains its own case. Coverage describes source accounting separately from content-quality review.

OpenAI, Deepgram and the text adapters make one authorized HTTP attempt per call. AssemblyAI performs one upload, one submission and read-only status polling under the same deadline; failed upload or submission is returned without automatic resubmission. Shared launch controls configure entity, normalized-output, unit/segment and scratch allowances; grant and heap bounds narrow them. Request construction, I/O and validation share one monotonic deadline. Late cancellation/deadline preserves validated acknowledgement identity. Managed result construction rolls back new allocations on failure. Rust embedding hosts can install explicit grants before native launch; ordinary CLI grant handling remains unchanged.

`PendingTranscription` has `receipt: ServiceReceipt` and `issue: PendingSpeechIssue`. PendingSpeechIssue is RateLimited(RetryAdvice), Unavailable, InvalidResponse, or Other(SafeDiagnostic). When an AssemblyAI status query fails after a job was acknowledged, SpeechIssue.Pending preserves that job identity and the query failure. Cancellation and deadlines after submission carry Acknowledged with the same receipt. Completed responses received during interruption retain usable content in Incomplete.

Each adapter selects its compiled protocol, authentication scheme and response validator. New text adapters require model, language, maximum_output_tokens and summary_policy; xAI/Groq also select json-schema or json-object output_mode, while DeepSeek selects json-object. AssemblyAI/Deepgram use model, language, timestamps and diarization; AssemblyAI additionally sets a positive poll_interval_milliseconds. Optional reported_models on the added adapters supplies explicit accepted response model identities. Unknown fields are rejected and configuration changes participate in package identity. [The design record](https://github.com/ravalang/rava/blob/main/docs/design/32-multi-provider-services-and-live-qualification.md) and the [multi-provider guide](https://github.com/ravalang/rava/blob/main/docs/guides/MULTI-PROVIDER-SERVICES.md) define the protocol profiles and complete configuration examples.

### Checked email and submission

Recipient is an opaque normalized mailbox with an ASCII dot-atom local part and an IDNA-normalized domain. EmailDocument is an opaque checked value retaining subject String, body Text, optional Html and an ordered List of MailAttachment. Attachments retain validated filenames, MIME types and original immutable Bytes. DeliveryKey is a checked nonempty visible-ASCII submission key. EmailDocument fields are available through explicit accessors. Construction is pure; submission carries Network effect and requires MailProvider.

`recipient(from: String)` returns Outcome<Recipient,MailIssue>.

`recipient address(from: Recipient)` returns String.

`mail attachment(name: String, content: Bytes, type: String)` returns Outcome<MailAttachment,MailIssue>.

`make email(subject: String, body: Text, html: Option<Html>, attachments: List<MailAttachment>)` returns Outcome<EmailDocument,MailIssue>.

`email subject(from: EmailDocument)` returns String.

`email text(from: EmailDocument)` returns Text.

`email html(from: EmailDocument)` returns Option<Html>.

`email attachments(from: EmailDocument)` returns List<MailAttachment>.

`delivery key(from: String)` returns Outcome<DeliveryKey,MailIssue>.

`send message(to: List<Recipient>, content: EmailDocument, using: MailProvider)` returns Outcome<DeliveryReport,MailIssue> and has Network effect.

`send keyed message(to: List<Recipient>, content: EmailDocument, key: DeliveryKey, using: MailProvider)` returns Outcome<DeliveryReport,MailIssue> and has Network effect.

MailIssue is InvalidRecipient, InvalidDocument, InvalidCredential, Denied, RateLimited(RetryAdvice), Unavailable, DeadlineExceeded(CommitState), Cancelled(CommitState), Incomplete(PartialDelivery), InvalidResponse, Other(SafeDiagnostic), UnsupportedFeature, or IdempotencyConflict. PartialDelivery retains its DeliveryReport, termination reason and observed commitment. Reports account for every supplied recipient. Accepted indicates submission acceptance; Delivered remains a recipient-server observation supplied by a separate status/event integration.

`smtp-mail` version 1.0.0/schema 1 requires sender, security (tls or starttls), authentication (plain, login, xoauth2, oauthbearer or none), username and ehlo_name. The single SMTP endpoint has explicit host and port and uses smtps for tls or smtp for required STARTTLS. Configuration and endpoint scheme must agree. SMTP grants permit only send. STARTTLS must succeed and is followed by a fresh EHLO before authentication. Passwords and OAuth access tokens come from the host credential snapshot. An explicitly unauthenticated relay sets username to the empty String and avoids credential lookup.

`resend-mail` version 1.0.0/schema 1 accepts sender and implements HTTPS submission. Both mail adapters optionally constrain allowed_recipients; an empty list denies all recipients, while absence permits the explicit program-supplied list. Unrelated adapter endpoints remain HTTPS-only. Every sender and recipient is validated before connecting, and the host applies its endpoint, TLS, DNS, lifetime and resource policies.

SMTP executes one envelope and message transaction. Rejected recipients remain in the report; the message is submitted to the accepted subset, and mixed/all rejection returns Incomplete. DATA's final success reply establishes Acknowledged. An interrupted transmission preserves known recipient outcomes and distinguishes NotSubmitted from Unknown. SMTP receipts correlate the acknowledgement with the submitted Message-ID. Resend receipts use the validated API message ID. Keyed Resend submission uses the caller's stable key and the provider's 24-hour retention window; conflicting content returns IdempotencyConflict. Standard SMTP returns UnsupportedFeature for keyed submission before connecting. There are no automatic submission retries.

A subject may be empty but cannot contain control characters. An email needs text content, HTML content or an attachment. Attachment names exclude controls and path separators; names must be unique within a document. MIME encoding uses CRLF, encoded Unicode headers and base64 content with exact attachment bytes. ServiceLimits and the grant bound requests, replies, output and temporary storage. The operation deadline spans preparation and execution. Managed publication follows the existing allocation-failure and transactional rollback rules.

[The design record](https://github.com/ravalang/rava/blob/main/docs/design/33-configurable-email-delivery.md) and the [mail guide](https://github.com/ravalang/rava/blob/main/docs/guides/MAIL.md) define the current protocol profile. Mailbox raw input is bounded before normalization, and protocol address/header limits apply independently of configurable execution budgets.

## Bundled modules

The 26 explicitly imported bundled modules, among them `Rava.String` and its 45 pure Unicode
operations, are specified in [STANDARD-LIBRARY.md](https://github.com/ravalang/rava/blob/main/docs/spec/v0.1/STANDARD-LIBRARY.md). Bundled declarations
retain their verified source ownership and do not extend the implicit Core prelude.

## 10. Manifest schema and launch semantics

The normative manifest format is TOML 1.0. Required top-level tables are `[project]` and `[grants]`; each grant is a named nested table. An optional `[modules]` table maps quoted fully qualified module names to relative `.rava` source paths. Module discovery is explicit through this table. An optional `[adapters.NAME]` table requires `implementation` (a nonempty String), `version` (a nonempty pinned String), and `grant` (the name of an existing provider grant), and optionally a nested `config` table. Installed exact adapter schemas validate that table and reject unknown fields. Each provider grant binds at most one named adapter configuration. The configuration fingerprint and schema identity participate in package locks; unavailable schemas accept absent or empty configuration. Unknown adapter-table fields are static manifest errors. Environment variables and secrets are resolved by the host grant system. Manifest files contain declarative TOML data and no executable expressions. Example manifest:

```toml
[project]
name = "meeting-reports"
language = "0.0.3"
unicode = "16.0.0"
markdown = "commonmark-0.31.2-safe"

[grants.input]
kind = "file-read"
root = "./input"
maximum_bytes = 20000000

[grants.output]
kind = "file-write"
root = "./output"
maximum_bytes = 5000000
persistence = "written"

[grants.speech]
kind = "provider"
operations = ["transcribe"]
endpoints = ["https://speech.example.invalid"]
credential_env = "RAVA_SPEECH_KEY"
maximum_bytes = 20000000
timeout_nanoseconds = 60000000000
```

Every modules-table path stays within the package root after symlink resolution, and every module name and path is unique under the target filesystem's case-folding rules. Mapped files declare the mapped domain name. Files without a domain compile as explicitly supplied standalone units. Each adapter receives one named grant whose operation and endpoint bounds remain fixed for that adapter.

Project name is a nonempty String, language is `0.0.2` or `0.0.1` (whose earlier spelling `0.1` is still accepted), and the pinned profiles must be recognized. A file grant has kind, root, maximum_bytes, and for writes a persistence mode of accepted, written, or durable. A task grant has kind and maximum_tasks. In language 0.0.2 an environment grant has kind `environment`, names, and maximum_bytes. A provider grant has kind, operations, endpoints, credential_env, maximum_bytes, and timeout_nanoseconds. These tables have no HTTP client or database kind, so a program that takes a `Rava.HttpClient.HttpGrant` launches with a launch policy or `--site`, and one that takes a `Rava.Database.DatabaseGrant` with a launch policy (`docs/guides/GRANTS.md`). All numeric limits are positive integers. Roots resolve relative to the manifest directory and retain that base throughout execution. The host may deny any requested grant and must report the actual granted handles.

Provider endpoints are unique normalized HTTPS origins in declared order; the first is the primary origin. The transport returns redirects as typed failures. A later redirect policy must authorize each destination before forwarding credentials. Credentials are scoped to an adapter/endpoint combination and may be forwarded only within that authorization. Adapter installation and updates to other grants are separate deployment operations. Access to metadata services or other endpoints requires explicit authorization.

The example uses a placeholder `.invalid` endpoint. Release conformance includes runtime grant enforcement, resource receipts, provider behaviour, and format-body parsing.

**Manifest reference:** TOML 1.0.0, https://toml.io/en/v1.0.0.

Normalization: code-span insertion replaces line breaks with spaces; nonempty code blocks end with LF. Markdown soft breaks and adjacent text normalize to scalar text content. The serializer retains typed structure and literal inserted punctuation through parsing. HTML pre uses the standard initial-LF rule. Html/Ui conversions and composed child trees retain immutable storage sharing. [The design record](https://github.com/ravalang/rava/blob/main/docs/design/27-html-markdown-and-jsx.md) gives the exact carriers and bounds.

Empty textual insertions contribute no leaf. Empty emphasis, strong and code-span nodes then disappear, and an empty paragraph disappears. This normalization keeps source-hole documents representable in CommonMark and stable through rendering and parsing. Private Markdown carriers reject NUL; the primary external parser applies CommonMark's NUL replacement rule before carrier validation. Other Unicode scalars retain their value during serialization.

Host profile: provider operations are unique members of transcribe, summarize and send. Native/reference entry points accept ProviderGrant. Provider tokens retain the original grant identity; revocation clears its credential snapshot and cancels active transport. The shared host uses one-attempt fixed-route HTTPS, checked and pinned destination addresses, explicit deadlines and bounded partial responses. [The design record](https://github.com/ravalang/rava/blob/main/docs/design/30-provider-authority-and-transport.md) and the [transport guide](https://github.com/ravalang/rava/blob/main/docs/guides/PROVIDER-TRANSPORT.md) specify host policy and resource accounting.

Resend HTTP 409 classification uses its machine-readable error name: invalid_idempotent_request returns IdempotencyConflict; concurrent_idempotent_requests and resource_locked return Unavailable. Unrecognized or malformed 409 error data preserves a partial report with Unknown commitment. Retrying remains an explicit caller decision.

Service revocation is stage-specific. Entry-time invalid or revoked handles return Denied. Revocation during dispatched speech/text transport returns Cancelled with observed commitment, or Incomplete when validated partial content is available. The partial retains its cancellation reason and any acknowledgement.
