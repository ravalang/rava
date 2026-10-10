# Design 121 — URL and HTTP value runtime reconciliation

Implemented as part of [Design 118](118-stdlib-after-rc3.md)'s third group.
[Design 74](74-urls-and-protocol-values.md) and its [operation annex](74-urls-and-protocol-values/OPERATIONS.md)
supply the public contract: 26 URL operations and nine HTTP value operations. This note records
their integration with the released bridge and budgets.

## Representation and codes

Keep bridge schema 2, with private nominal carriers as [Design 120](120-pattern-runtime-reconciliation.md) uses.
`KernelUrl`, `KernelHeaderName`, `KernelHeaderValue` and `KernelCookie` use roles
53–56. Their fields are respectively canonical text, lowercase name, exact value,
and exact name/value Strings. Public aliases remain opaque; structural equality
and immutable task transfer follow those fields. No ordering or authority is added.
The nominal validator checks complete carrier layouts, public result layouts and
private admission. This replaces Design 74's proposed generic tagged DataNode roots.

URL kernels occupy 300–314, in the accepted annex order with query parameters
last. HTTP kernels occupy 315–323. The eleven ordinary URL functions retain the
accepted Rava bodies. Neither module performs networking or reads host settings
as program data. Both depend on Rava.String.

## Unicode and parser identity

Apply Design 74's accepted Unicode 16 pin across the workspace: url 2.5.8,
idna 1.1.0, idna_adapter 1.2.1, ICU normalizer 2.0.1/data 2.0.0,
properties 2.0.2/data 2.0.1 and collections 2.0.0. Provider 2.3.1 and locale core
2.3.0 retain their data-independent versions. Exact direct constraints prevent
silent upgrades. All archives and IdnaTestV2 are already retained locally;
verify their published sizes/digests and build offline. Record zero new downloads.
The dependency manifest binds these versions and the URL Unicode profile.
The same pin applies to SafeUrl, provider origins, mail and transport validation.

## Work and memory

The host-selected String limit ([Design 75](75-shared-foundations-of-the-bundled-library.md) decision 5) replaces the old fixed 1 MiB ceiling.
Every encoder sizes the complete result before writing bytes and stops at the
configured bound. Strict positioned decoders preserve scalar indexes, including
malformed UTF-8's originating percent escape. List traversal observes the existing
collection limit. Every pass and result copy is charged; cancellation uses the
existing 65,536-tick polling interval. No per-call work limit is introduced.

The private carrier constructors cost ordinary record/String operations rather
than the obsolete tagged-root constants in Design 74. Operation work records
therefore separate traversal/output ticks from actual constructor ticks. Parser
scratch admission covers live base/result buffers, parser growth and bounded IDNA
workspace before entering the pinned backend; focused allocation measurements
qualify the allowance. Releasing scratch preserves the entry reservation. Managed
publication remains transactional, including faults after a carrier is created.

Strict parsing follows Design 74's pre-scan, authority length, scheme, authority
form, host and port precedence. Existing input percent spelling is preserved;
normalization is explicit. Construction encodes decoded input, including percent
and backslash. Cookie quotes remain part of their stored lexical value.

## Qualification

Use one shared runtime corpus for the pinned URL/IDNA backend, typed failures,
percent/form round trips, RFC resolution and HTTP grammar. Run every public
operation, the four accepted examples, private-admission refusals, task transfer
and exact budget boundaries through reference and native execution. Check Unicode
16 versus 17 witnesses at existing URL consumers.

## Review reconciliations

The same 1,024-scalar authority bound applies to the canonical result before
publication. An opaque host can expand during percent encoding; a result beyond
that bound returns `HostTooLong`. Thus every published Url survives render/reparse.
An empty reference against an opaque base returns `OpaqueBase`, as the pinned
parser requires. Against a hierarchical base it removes the fragment. A fragment
reference succeeds with either base kind.

SafeUrl retains its released DNS-length policy. Its conversion to Rava.Url is
fallible when the stricter DNS limits apply; Unicode 16 host conversion remains
shared. This narrows Design 74's universal SafeUrl conversion statement without
changing the document validator's accepted ASCII inputs.

Parser admission supersedes the old `3b+253` allocation estimate: initially
`24*(input bytes + base bytes) + 256*authority scalars + 32768` bytes,
covering simultaneous parser buffers and IDNA scratch. Existing canonical values
use 253 for the bounded converted-domain workspace. Mutations separately admit
six times their inserted encoded text, while retaining the original parsed Url.
Allocation measurements determine whether this envelope needs adjustment before
acceptance. Arithmetic is checked. Backend offsets are u32; overflow is an
execution fault `URL parser bytes`, never `InvalidHost`. Parser work is charged
before entry and cancellation checked at its boundaries. The pinned backend has
no internal cancellation callback, so one bounded backend invocation is an
uninterruptible phase; the surrounding scans poll normally.

Positioned text decoding validates UTF-8 incrementally. An incomplete or invalid
UTF-8 sequence at an earlier escape wins over a later malformed percent escape.
Name and value boundaries each terminate their own UTF-8 sequence. `%C3%zz`
therefore reports `MalformedUtf8` at zero, while `%41%zz` reports
`MalformedEscape` at three. Header trimming fixtures use interior whitespace;
a HeaderValue constructor already rejects leading/trailing whitespace.


Managed String publication transfers its allocated buffer and releases the matching
scratch reservation. Form validation finishes before any managed pairs are built.
Temporary result vectors live only through List/record publication. A parsed Url
retains a conservative serialization-buffer allowance of `6*(input+base bytes)+512`
until its buffer is transferred or dropped. The first allocation campaign found
an opaque-host serialization retaining 768 bytes for 133 input bytes; the original
`3b+253` retained-buffer estimate was insufficient. The larger retained allowance
covers geometric growth independently of the transient parser/IDNA envelope.
Every URL carrier read validates strict canonical text, including render. Backend
setters check the complete final URL length and u32 offset limit before mutation.

Managed Strings retain capacity exactly equal to length. Parser and decoder
buffers are compacted at publication with simultaneous original/replacement
storage admitted; the long dot-path and percent-decoding regressions cover the
large-spare-capacity cases. Mutation sizing includes the complete URL before
encoded components are emitted, and resolve validates its stored base before
backend resolution. Components releases its segment vector before publishing
query and fragment fields. Exact step and heap boundary tests cover these orders.

The accepted examples exposed a local constructor-resolution bug: a standalone
root importing a standard module retained unqualified type declarations, while
unqualified case references gained the root domain prefix. The resolver now uses
the same owner qualification for the declaration and its cases. This local fix
preserves package qualification and privacy; both domain-bearing and anonymous
standalone roots have focused regressions. Ordinary form encoding retains only
the host String bound; URL mutations additionally enforce the parser offset bound.

The four accepted examples run as an explicit package, matching their original
module context. This preserves Example4's module-local `position` helper, whose
name overlaps the unqualified Core prelude. The retained source copies remain
byte-identical to the design examples; their manifest selects the bundled modules.
