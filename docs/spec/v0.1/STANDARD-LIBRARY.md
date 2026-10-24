# Bundled standard library

This reference records the bundled-library contracts from Designs 52 and 56, the
`Rava.List` from Designs 70 and 118, `Rava.String` text operations, `Rava.Bytes` and `Rava.Text` from Design 72, the
application modules from Designs 54, 55, 60 and 69, `Rava.Random` from Designs 64
and 112, and the language 0.0.2 modules `Rava.Environment`, `Rava.IO`,
`Rava.Work` and `Rava.Security` from Designs 54, 63, 64 and 112.

The standard library is delivered with its matching compiler and runtime. Its
public modules contain ordinary Rava declarations and readable function bodies.
Programs import those modules explicitly. Library imports grant no host authority.

```rava
import Rava.String as Strings

def main() ret Nat =
  return call Strings.grapheme count(of: "é")
```

The result is `1`: the base letter and combining accent form one extended
grapheme. A package admits the module in `rava.toml` as well:

```toml
[standard]
modules = ["Rava.String"]
```

`modules` is the only field in this section and is required when the section is
present. It holds at most 64 unique exact catalog names. An empty list selects
none. Selection includes the module's catalog dependency closure, and all selected
declarations are checked. Standalone files use the same loader for standard
imports; other imports require a project manifest. Project and admitted standard
domains must be distinct, including under the existing case-collision rule.
An existing project domain named `Rava.String` remains a project module when that
standard domain is not admitted.

## String values and coordinates

`String` stores immutable UTF-8. `Text` remains the separate structured document
type. These functions use Unicode 16.0.0, independent of the machine's locale.
Byte counts, scalar counts and extended-grapheme counts describe different units.
Indexes are zero-based `Index` values, constructed with `call index(value: n)`
from a `Nat`. Arbitrarily large coordinates are checked before native conversion.

`ScalarRange` and `GraphemeRange` are public records with `start` and `until` fields
of `Index`. Their half-open ranges refer to the original input. They are ordinary
immutable values and carry no hidden source reference. Returned String slices
and segments own their bytes.

| Function and labels | Result |
| --- | --- |
| `utf8 byte count(of: String)` | `Nat` |
| `scalar count(of: String)` | `Nat` |
| `grapheme count(of: String)` | `Nat` |
| `scalar at(in: String, at: Index)` | `Option of String` |
| `grapheme at(in: String, at: Index)` | `Option of String` |
| `slice scalars(from: String, range: ScalarRange)` | `Outcome of String because StringRangeIssue` |
| `slice graphemes(from: String, range: GraphemeRange)` | `Outcome of String because StringRangeIssue` |
| `scalars(of: String)` | `List of String` |
| `graphemes(of: String)` | `List of String` |
| `word segments(of: String)` | `List of String` |
| `words(of: String)` | `List of String` |
| `find substring(in: String, matching: String, starting: Index)` | `Outcome of (Option of ScalarRange) because StringSearchIssue` |
| `normalize string(from: String, form: NormalizationForm)` | `String` |
| `uppercase string(from: String)` | `String` |
| `lowercase string(from: String)` | `String` |
| `fold string case(from: String)` | `String` |

All labels retain written evaluation order. All functions are pure and preserve
their inputs. Empty inputs yield zero counts, absent selections, empty lists or
empty transformed Strings as appropriate.

Selection at or beyond the relevant length is absent. Slicing checks reversed
bounds before outside bounds. Equal valid bounds, including the end, produce
an empty String. `StringRangeIssue` contains `ReversedRange` with the public
`ReversedStringRange {start: Index, until: Index}` record, or `OutsideString` with
`OutsideStringRange {start: Index, until: Index, length: Nat}`. Payload coordinates
use the operation's units.

Search matches exact scalar sequences without implicit normalization or folding.
The first match at or after `starting` yields its original scalar range; no match
is absent. An empty needle matches at any valid start, including the end. A start
beyond scalar length yields `StringSearchIssue.SearchStartOutsideString` with
`OutsideStringSearch {start: Index, length: Nat}`. Slicing a returned range from
the original input reproduces the needle.

`word segments` returns every nonempty default Unicode word-boundary segment,
including punctuation and whitespace. `words` retains segments containing an
Alphabetic scalar or a Decimal_Number scalar. It supplies an explicit counting
policy that applications can distinguish from other linguistic policies.

`NormalizationForm` contains `NFC`, `NFD`, `NFKC` and `NFKD`. Casing uses full
default mappings, including final sigma and default dotted-I behavior. Folding
uses the default full C/F mappings without Turkic tailoring. For example,
uppercasing `Straße` produces `STRASSE`; folding produces `strasse`.

### Splitting, trimming, replacing and padding

Design 72 adds these functions to `Rava.String`:

| Function and labels | Result |
| --- | --- |
| `split string(of: String, separator: String)` | `List of String` |
| `split string once(of: String, separator: String)` | `Option of (Pair of String and String)` |
| `split lines(of: String)` | `List of String` |
| `trim whitespace(from: String)` | `String` |
| `trim leading whitespace(from: String)` | `String` |
| `trim trailing whitespace(from: String)` | `String` |
| `remove prefix(from: String, prefix: String)` | `Option of String` |
| `remove suffix(from: String, suffix: String)` | `Option of String` |
| `has prefix(in: String, prefix: String)` | `Bool` |
| `has suffix(in: String, suffix: String)` | `Bool` |
| `contains substring(in: String, matching: String)` | `Bool` |
| `replace all(in: String, matching: String, with: String)` | `String` |
| `replace first(in: String, matching: String, with: String)` | `String` |
| `join strings(in: List of String, separator: String)` | `String` |
| `repeat string(value: String, times: Nat)` | `String` |
| `pad start(value: String, to: Nat, filler: String)` | `String` |
| `pad end(value: String, to: Nat, filler: String)` | `String` |
| `reverse graphemes(of: String)` | `String` |
| `equal ignoring case(left: String, right: String)` | `Bool` |
| `find ignoring case(in: String, matching: String, starting: Index)` | `Outcome of (Option of ScalarRange) because StringSearchIssue` |
| `checked split string(of: String, separator: String)` | `Outcome of (List of String) because NeedleIssue` |
| `checked replace all(in: String, matching: String, with: String)` | `Outcome of String because NeedleIssue` |

Every substring operation uses the search rule above: exact scalar sequences,
leftmost first, and matches never overlap. An empty needle matches at every scalar
boundary, both ends included, so splitting `"abc"` at `""` gives
`["", "a", "b", "c", ""]` and replacing every `""` in it with `"-"` gives
`"-a-b-c-"`. Joining the pieces of `split string` with the same separator
reproduces the input. `split string once` splits around the first match, absent
when there is none, and `replace first` replaces only that match.
`checked split string` and `checked replace all` give `imperfect with EmptyNeedle`
(the one case of `NeedleIssue`) for an empty needle and otherwise the result of
the unchecked function.

Trimming removes the 25 scalars of the Unicode 16.0.0 `White_Space` property:
U+0009–U+000D, U+0020, U+0085, U+00A0, U+1680, U+2000–U+200A, U+2028, U+2029,
U+202F, U+205F and U+3000. U+200B and U+FEFF are kept. `split lines` ends a line at
LF, CR LF or CR, a CR LF pair being one terminator; an empty piece after the final
terminator is omitted, so `"a\n"` has one line and `""` has none. `remove prefix`
and `remove suffix` are absent when the String does not begin or end with the
needle; `has prefix` and `has suffix` agree with them and allocate nothing but
their answer.

Padding and reversing count extended grapheme clusters, so a letter with its
accents, a flag or an emoji sequence stays whole. `pad start` and `pad end` add
the missing clusters, taken in turn from `filler`, before or after the value; an
empty filler, or a value already at `to` clusters, returns the value. Terminal
columns are not counted.

`equal ignoring case` compares the full case foldings of its inputs without
materializing them. `find ignoring case` finds the leftmost range at or after
`starting` whose full folding equals that of `matching`; both ends of the range are
scalar boundaries of the original String, so `stras` is not found in `Straße`.
Neither applies normalization. `starting` beyond the scalar length gives
`SearchStartOutsideString`, as for `find substring`.

`repeat string`, `replace all`, `join strings`, `pad start` and `pad end` compute
their output size before copying any byte. A size beyond the String limit is a
`String bytes` fault, so repeating `"ab"` a million times stops before any work.

### Number spellings

| Function and labels | Result |
| --- | --- |
| `parse integer(from: String)` | `Outcome of Int because IntegerParseIssue` |
| `parse natural(from: String)` | `Outcome of Nat because NaturalParseIssue` |
| `parse number(from: String)` | `Outcome of Number because NumberParseIssue` |
| `render integer(value: Int, base: NumberBase)` | `String` |
| `render natural(value: Nat, base: NumberBase)` | `String` |
| `render fraction(value: Number)` | `String` |
| `render decimal(value: Number, places: Nat)` | `Outcome of String because DecimalRenderingIssue` |
| `render strings(in: List of String)` | `String` |

Parsing accepts this grammar and nothing else: no whitespace, grouping comma,
decimal comma or other digit script. A caller trims first.

```text
sign      := "+" | "-"
decimal   := DIGIT ("_"? DIGIT)*            DIGIT is U+0030–U+0039
hex       := HEX ("_"? HEX)*                HEX is 0–9, a–f, A–F
exponent  := ("e" | "E") sign? DIGIT+
integer   := sign? ( "0x" hex | decimal )
number    := sign? ( decimal "/" decimal
                   | decimal ("." decimal)? exponent? )
```

`parse integer` and `parse natural` accept `integer`; `parse number` accepts
`number`. It is the source literal grammar with three differences: a leading sign,
an exponent after an integer mantissa (`1e3`) and the fraction spelling `p/q`, and
no 4,096-character limit. Numbers are exact and reduced: `1.5e-2` is 3/200 and
`2/4` is 1/2. A refused spelling is `Unexpected` with
`UnexpectedScalar {at: Index}`, the scalar index of the first scalar that cannot
continue the grammar, or the scalar count when the input ends early, so `""` gives
0 and `"12_"` gives 3. `IntegerParseIssue` has no other case; `NaturalParseIssue`
adds `Negative` for a value below zero (`-0` is zero); `NumberParseIssue` adds
`ZeroDenominator`. Before converting, the value's bits are estimated from its
digit counts, ⌈d × log2 10⌉ for d decimal digits, 4d for hexadecimal and
⌈(d + e) × log2 10⌉ with the exponent's magnitude e for `parse number`, and an
estimate above the 1,048,576-bit `integer bit length` budget is a fault. An
exponent with more than six significant digits faults at once.

`NumberBase` is `Decimal` or `Hexadecimal`. `render integer` and `render natural`
write decimal digits, or `0x` and lowercase hexadecimal digits, after a `-` for a
negative integer: −255 in `Hexadecimal` is `-0xff`. `render fraction` writes the
reduced `p/q`, or `p` alone when the denominator is 1, as the runtime displays a
Number. `render decimal` writes an optional `-`, the integer part and, when
`places` is above zero, a `.` and exactly `places` digits: 3/2 with 2 places is
`1.50`. It rounds no digit. A reduced denominator with a prime factor other than 2
and 5 gives `NonTerminating`, and a value that needs more places gives
`MorePlacesNeeded` with `PlacesNeeded {needed: Nat}`, both decided before any
digit is produced; `round number` with a `RoundingMode` comes first when rounding
is wanted. Every rendering parses back to its value.

`render strings` shows a list readably: `[` and `]` around the elements in order,
each in double quotes and separated by `, `, so `["hello", "two words"]`. Inside an
element `"` becomes `\"`, `\` becomes `\\`, tab, LF and CR become `\t`, `\n` and
`\r`, and the other control and bidirectional scalars that `render line` escapes
become lowercase shortest `\u{h}`; other Unicode is unchanged. An empty list is
`[]`. Empty strings, duplicates and line breaks stay distinguishable. It is a
readable form, not a serialization format. The result's size is computed first and
checked against the String limit before it is built once.

The existing String limit is 1,048,576 UTF-8 bytes, with the host setting
`RAVA_MAX_STRING_BYTES`. Managed values and temporary storage remain bounded.
The String kernels have no per-call work maximum: their work follows from the
String limit, counts toward the execution-step budget when a host sets one, and
stops when the task is cancelled. Resource exhaustion is an execution fault;
it does not become an ordinary absence or range issue. Checks occur during long
clusters and context scans. The precise cost contracts remain in
[Design 52's operations annex](../../design/52-text-and-unicode/OPERATIONS.md).

## Bytes values

`Rava.Bytes` counts, selects, slices, builds, lists, joins and searches `Bytes`
values. A Bytes value is bounded by the managed heap budget, not by the String
limit, so a value larger than 1 MiB can be counted, sliced and searched.

```rava
import Rava.Bytes as Bytes

def main() ret Nat =
  return call Bytes.byte count(of: call encode utf8(from: "é"))
```

| Function and labels | Result |
| --- | --- |
| `byte count(of: Bytes)` | `Nat` |
| `byte at(in: Bytes, at: Index)` | `Option of Nat` |
| `slice bytes(from: Bytes, range: ByteRange)` | `Outcome of Bytes because ByteRangeIssue` |
| `bytes(from: List of Nat)` | `Outcome of Bytes because ByteValueIssue` |
| `byte list(of: Bytes)` | `List of Nat` |
| `concatenate bytes(left: Bytes, right: Bytes)` | `Bytes` |
| `find bytes(in: Bytes, matching: Bytes, starting: Index)` | `Outcome of (Option of ByteRange) because ByteSearchIssue` |
| `decode utf8 lossy(from: Bytes)` | `String` |
| `new utf8 decoder()` | `Utf8Decoder` |
| `decode utf8 chunk(from: Bytes, using: Utf8Decoder)` | `Outcome of DecodedChunk because Utf8ChunkIssue` |
| `end utf8 decoding(using: Utf8Decoder)` | `Outcome of Unit because Utf8EndIssue` |

`ByteRange` is a public record with `start` and `until` fields of `Index`, a
half-open range of byte indexes beside `ScalarRange` and `GraphemeRange`. `byte at`
gives the octet as a `Nat` from 0 to 255, absent at or beyond the end. Slicing
reports `ReversedRange` with `ReversedByteRange {start, until}` before
`OutsideBytes` with `OutsideByteRange {start, until, length}`, as String slicing
does; equal bounds, including the length, give empty Bytes. `bytes(from:)` makes
one octet per element and reports the first element above 255 as `OutOfRange` with
`InvalidByteValue {at: Index, value: Nat}`. `byte list` makes one `Nat` per octet;
its managed values are checked against the budgets before the list is built.
`find bytes` applies the String search rule to octets: the first exact occurrence
at or after `starting`, an empty needle found at `starting`, and
`SearchStartOutsideBytes` with `OutsideByteSearch {start, length}` for a start
beyond the end. Every result that owns octets is charged to the managed heap
before they are copied.

UTF-8 decoding follows Unicode 16's maximal subparts: overlong forms, surrogate
encodings and values above U+10FFFF are malformed. `decode utf8 lossy` replaces
each maximal invalid subpart with one U+FFFD and otherwise equals Core's strict
`decode utf8`; an input above the String limit faults before any pass. Incremental
decoding needs no resource: `Utf8Decoder {pending: Bytes}` is an ordinary record
holding the at most three octets of an incomplete sequence. `decode utf8 chunk`
decodes the pending octets followed by the chunk and returns
`DecodedChunk {decoded: String, decoder: Utf8Decoder}`. A malformed subpart gives
`MalformedUtf8` with `MalformedUtf8Chunk {decoded, at, invalid, pending}`: the text
decoded before it, the byte index in the chunk of the first octet not consumed,
and how many of the chunk's and the decoder's octets belong to the subpart;
decoding resumes with a new decoder at `at` plus `invalid`. A hand-built decoder
whose pending octets are not a valid incomplete prefix is malformed, whatever the
chunk. The pending and chunk octets together are checked against the String limit
before decoding, so chunks of at most 1,048,573 octets never fault. `end utf8
decoding` gives `Truncated` with `TruncatedUtf8 {pending: Nat}` when octets remain.

## Text paragraphs

`Rava.Text` projects a structured `Text` to its paragraphs and builds a Text from
plain paragraphs. Both lose what a plain String cannot carry; no operation flattens a
Text implicitly.

| Function and labels | Result |
| --- | --- |
| `paragraph strings(of: Text)` | `List of String` |
| `make paragraph text(from: List of String, language: String)` | `Outcome of Text because TextIssue` |

`paragraph strings` gives one String per paragraph in reading order: a `Literal`
contributes its text, a `LineBreak` one LF and a `Span` its children; a `Section`
contributes its paragraphs and nothing else, and an empty paragraph gives `""`.
Language, annotations, provenance and span boundaries are lost. For every Text,
`plain text(from: t)` equals `join strings(in: paragraph strings(of: t), separator:
"\n\n")`. `make paragraph text` makes one paragraph holding one literal per String,
with no annotations or provenance, and checks the language as `make text` does; its
only failure is `TextIssue.InvalidLanguage`. `paragraph strings` of its result gives
the Strings back, including Strings that contain line feeds. The existing Text bounds
apply: 128 nesting levels, 16,384 nodes and 1 MiB of content and of projected output.

## Application inputs and failure context

`Rava.Arguments` exports opaque `Arguments` and `ArgumentIssue`, whose cases are
`TooMany`, `TooLarge`, `ContainsNul with Index`, and `InvalidEncoding with Index`.

| Function and labels | Result |
| --- | --- |
| `arguments(from: List of Bytes)` | `Outcome of Arguments because ArgumentIssue` |
| `argument bytes(from: Arguments)` | `List of Bytes` |
| `argument strings(from: Arguments)` | `Outcome of (List of String) because ArgumentIssue` |
| `render issue(value: ArgumentIssue)` | `String` |

Arguments preserve order, duplicates, empty values and exact byte spelling.
Construction admits count, lengths and NUL absence in that order; UTF-8 decoding
is explicit and reports the first invalid index. Limits are 4,096 values and
1,048,576 bytes per value and in total. The launcher can supply one Arguments
parameter alongside explicitly mapped capability parameters. Arguments support
immutable sharing, task transfer and equality. Their storage remains opaque.
`render issue` names an issue exactly: `TooMany`, `TooLarge`, `ContainsNul(index(N))`
or `InvalidEncoding(index(N))`, with the zero-based index N in ungrouped decimal.

`Rava.Failure` exports `Failure with any E, C`, an ordinary record with fields
`reason of E` and `context of C`, and `Origin`, a record of `source of String`, `line of Nat`
and `column of Nat` that names where in the program's own source a failing call came from. It
adds no automatic printing, retry or authority.
Library and tooling diagnostics project registered typed evidence through the
shared bounded diagnostic model. Public functions continue to return their
ordinary typed values and Outcomes.

## Explicit codecs and JSON bridges

`Rava.Codec` exports nine nominal types: `ValueCodec`, `CodecPathSegment`,
`CodecContext`, `NodeKind`, `NodeMismatch`, `TreeLimitKind`, `TreeLimit`,
`TreeLimits` and `FieldIssue`. `FieldFailure` aliases
`Rava.Failure.Failure of (FieldIssue, CodecContext)`; importing Codec admits its
Failure dependency through the catalog. Existing Core DataNode/DataTree identities
remain the structured representation.

| Function | Labels |
| --- | --- |
| `decode value` | `from:`, `using:` |
| `encode value` | `value:`, `using:` |
| `compose codecs` | `first:`, `second:` |
| `constrain codec` | `using:`, `checking:` |
| `validate representation` | `value:`, `using:` |
| `record fields` | `from:`, `allowing:` |
| `required field` | `named:`, `in:` |
| `decode string` | `from:` |
| `decode boolean` | `from:` |
| `decode number` | `from:` |
| `decode integer` | `from:` |
| `decode natural` | `from:` |
| `at codec field` | `named:`, `failure:` |
| `at codec element` | `at:`, `failure:` |
| `check tree limits` | `value:`, `within:` |

All operations are pure. Generic codecs use explicit decode/encode callbacks;
composition preserves their order and first failure. Scalar decoders distinguish
null, node kind, fractional Number and negative natural-number input. Field
selection preserves missing versus present values. Failure paths consist of
field names and element indexes. Tree checks use explicit caller-supplied limits.
The full generic signatures, layouts, operation laws and failure precedence are
specified in [the codec contract](../../design/60-explicit-codecs/CONTRACTS.md).

`Rava.Json` exports `json tree(from: Json) ret DataTree` and
`make json(from: DataTree) ret Json`. These checked bridges preserve exact values
and canonical object order without an intermediate rendered String.
[Application inputs, codecs and tests](../../guides/APPLICATION-TOOLING.md)
covers launching, project creation and the shared test/documentation tools.

## Reproducible generation

`Rava.Random` exports opaque `Generator`, the record `GeneratedBytes` with fields
`value of Bytes` and `next of Generator`, and `RandomIssue`, whose cases are
`InvalidSeed`, `TooLarge` and `Exhausted`.

| Function and labels | Result |
| --- | --- |
| `seeded generator(from: Bytes)` | `Outcome of Generator because RandomIssue` |
| `generate bytes(count: Nat, using: Generator)` | `Outcome of GeneratedBytes because RandomIssue` |

A Generator holds a 32-byte seed and a byte position from zero to `2^38`. Its
stream is RFC 8439 ChaCha20 with the seed as key, twelve zero nonce bytes and block
counter zero at position zero; byte `p` of the stream is byte `p mod 64` of block
`p div 64`. A seed of any other length is `InvalidSeed`. `generate bytes` returns the
exact stream slice at the Generator's position and a Generator advanced by the
count. A count above 1,048,576 is `TooLarge`; otherwise a slice that would pass byte
`2^38` is `Exhausted`; both are decided before any output. A zero count returns
empty Bytes and the same Generator, and reusing a Generator repeats its bytes.

Both operations have no effect and read no clock, environment or entropy. A
Generator supports immutable sharing and task transfer but no equality, ordering,
hashing or display, and a project type of the same shape cannot stand in for it.
Its bytes are reproducible application data, not secure randomness, and a
Generator never satisfies an entropy grant.

## Language 0.0.2: environment, waits, workers, byte streams and security

A package selects language 0.0.2 with `language = "0.0.2"` in its manifest's `[project]` table.
These four modules need it, and so do `Rava.Files`, `Rava.Console`, `Rava.Time`,
`Rava.HttpClient`, `Rava.Database` and `Rava.Decisions`, which are built on `Rava.IO`'s readers, writers and waits: a module needs the latest language that any module it
depends on needs. A 0.0.1 package that selects one is refused with "`Rava.IO` needs language
0.0.2." Language 0.0.2 also adds the `Environment` and `Secret` effects.

### Rava.Environment

`Rava.Environment` exports the opaque `EnvironmentGrant` and `EnvironmentIssue`, whose cases are
`Denied`, `InvalidName` and `InvalidEncoding`.

| Function and labels | Result | Effects |
| --- | --- | --- |
| `environment value(named: String, using: EnvironmentGrant)` | `Outcome of (Option of String) because EnvironmentIssue` | `Environment` |

A manifest grant selects the variables a program may read:

```toml
[grants.settings]
kind = "environment"
names = ["APP_MODE"]
maximum_bytes = 64
```

The launch captures the selected names once. An unset variable is perfect absent and a set but
empty one is perfect `""`. A revoked, foreign or wrong-kind grant, or a name the grant did not
select, is `Denied`; a malformed name is `InvalidName`; a value that is not UTF-8 is
`InvalidEncoding`. A grant whose names overlap a provider's `credential_env`, a secret slot's or an HTTP client credential's is refused at launch.

### Rava.IO

`Rava.IO` exports the opaque `Deadline`; `DeadlineIssue`, whose cases are `Denied`, `Unavailable`
and `OutOfRange`; and `Wait`, whose cases are `Immediate`, `For with Duration`,
`Until with Deadline` and `Unbounded`.

| Function and labels | Result | Effects |
| --- | --- | --- |
| `deadline after(duration: Duration, using: Clock)` | `Outcome of Deadline because DeadlineIssue` | `Clock` |

A Deadline is the host's monotonic clock reading plus the duration; it supports no equality,
ordering, construction or projection. A wait is checked before any work: a duration beyond the
host's timers is refused, and a Deadline from another host is unsupported.

`Rava.IO` also defines the common byte-stream interface that file, console and network support
provide. `Rava.Files` acquires file readers and writers and `Rava.Console` the standard
input, output and error streams; network support will provide more. Because one IO function serves
every kind of stream, it requires the full effect ceiling below. `Rava.Console` and `Rava.Files`
each mirror the five byte operations for their own streams, requiring only `Console`, or
`FileRead` or `FileWrite`, so a program that prints declares `Console` and not `Network`.

| Function and labels | Result |
| --- | --- |
| `read bytes(from: Reader of (R, C), maximum: Nat, wait: Wait)` | `Outcome of (Option of Bytes) because ReadFailure of (R)` |
| `write bytes(content: Bytes, to: Writer of (W, F, C), wait: Wait)` | `Outcome of WriteProgress because WriteFailure of (W)` |
| `flush writer(writer: Writer of (W, F, C), wait: Wait)` | `Outcome of F because FlushFailure of (W, F)` |
| `close reader(reader: Reader of (R, C))` | `Outcome of Unit because CloseFailure of (C)` |
| `close writer(writer: Writer of (W, F, C))` | `Outcome of Unit because CloseFailure of (C)` |
| `close connection(connection: Connection of (R, W, F, C))` | `ConnectionClose of (C)` |

`R`, `W`, `F` and `C` are the adapter's read reason, write reason, flush receipt and close reason.
`IOStop` has the cases `Domain with` the adapter's reason, `WouldBlock`, `DeadlineExceeded`,
`Cancelled`, `Denied`, `Closed`, `InvalidLimit` and `UnsupportedWait`. Reads require
`FileRead, Network, Console, State`, writes require `FileWrite, Network, Console, State`, and
`close connection` requires both sets. Every use checks the handle and its grant, then the
request, then cancellation and the deadline. A read returns 1 to `maximum` bytes, or absent at a
clean end of input; a failure carries the bytes it obtained. A write accepts all of its content
or reports its accepted prefix and how many bytes after it have unknown acceptance. Flush returns
the adapter's receipt. A close consumes the handle on both branches and never flushes; a
connection closes its output, then its input. Readers and writers are task-local and must be
closed.

### Rava.Work

`Rava.Work` runs a fixed set of workers with bounded channels between them.

| Function and labels | Result | Effects |
| --- | --- | --- |
| `run workers(in: List of (WorkerPlan of (I, T, E)), channels: List of ChannelPlan, maximum: Nat, wait: IO.Wait, using: TaskAuthority)` | `Outcome of (WorkReport of (T, E)) because (WorkFailure of (T, E))` | all ten |
| `send item(value: I, to: String, using: Ports of (I), wait: IO.Wait)` | `Outcome of SendReceipt because ChannelIssue` | `Task` |
| `receive item(from: String, using: Ports of (I), wait: IO.Wait)` | `Outcome of (Option of I) because ChannelIssue` | `Task` |
| `finish sending(on: String, using: Ports of (I))` | `Outcome of Unit because ChannelIssue` | `Task` |
| `close ports(ports: Ports of (I))` | `PortCloseReceipt` | `Task` |

A `WorkerPlan` names the channels a worker `sends` to and `receives` from and its `work`, a
function of its Ports. A `ChannelPlan` has a `name` of 1 to 64 ASCII characters and positive
`maximum_items` and `maximum_bytes`. The plan is validated before anything starts, in this
order: `InvalidMaximum`, `TooManyWorkers`, `TooManyChannels`, `TooManyBindings`, `InvalidName`,
`DuplicateName`, `InvalidCapacity`, `UnknownPort`, `DuplicatePort`, `UnconnectedChannel`. Each
admitted worker runs on its own task with its own Ports, at most `maximum` at once. Channels are
first-in-first-out; a receive is absent once every sender finished and the channel is empty.
`ChannelIssue` has the cases `InvalidPort`, `WrongDirection`, `Finished`, `NoReceivers`,
`TooLarge`, `InvalidWait`, `WouldBlock`, `DeadlineExceeded` and `Cancelled`. The report gives
every worker's state (`Unstarted`, `Settled` with its outcome, or `Interrupted`), every channel's
accepted, delivered and discarded counts, and the last 256 lifecycle events. A run stops with
`WorkStop`: `InvalidPlan`, `InvalidWait`, `AdmissionDenied`, `Cancelled`, `DeadlineExceeded` or
`HostInterruption`. Messages cross workers as checked immutable values; cells, streams, Ports,
readers and writers never do.

### Rava.Security

`Rava.Security` provides hashing, message authentication, signatures, authenticated encryption,
password records, identifiers, secure entropy and secrets. Every algorithm is fixed: no input
selects or weakens one, and nothing retries entropy or contacts a network service.

**Values.** These are immutable values that tasks may share and transfer. Source code cannot
build or take apart any of them.

| Type | Contents | Equality |
| --- | --- | --- |
| `Digest` | A SHA-256 digest, 32 bytes | Bytes |
| `Authenticator` | An HMAC-SHA256 tag, 32 bytes | None; use `verify authenticator` |
| `VerificationKey` | An Ed25519 public key, 32 bytes | Bytes |
| `Signature` | An Ed25519 signature, 64 bytes | Bytes; equality is not authentication |
| `SealedBytes` | An `RVSB` envelope | Bytes |
| `PasswordRecord` | A 53-byte `RVPW` record | None |
| `Identifier` | 16 random bytes, with no timestamp or authority | Bytes |

**Resources.** `Secret` (0 to 65,536 bytes), `EncryptionKey`, `AuthenticationKey` and
`SigningKey` (32 bytes each; a SigningKey holds an Ed25519 seed) are task-local resources. Their
bytes live in host storage and reach a program only through an export. A resource has no
equality and cannot be sent to another task. Each must be destroyed on every path that owns it;
destroying wipes its bytes.

**Grants.** `EntropyGrant`, `SecretGrant` and `SecretExportGrant` are opaque grants selected by
the manifest. Each is checked for its host, kind, generation and revocation on every use.

**Limits.** Content is at most 16,777,216 bytes. A context is at most 1,024 bytes. A password is
at most 1,024 bytes. One `secure bytes` call draws at most 1,048,576 bytes. All limits count
bytes.

| Function and labels | Result | Effects |
| --- | --- | --- |
| `digest bytes(from: Bytes)` | `Outcome of Digest because SecurityIssue` | |
| `read digest(from: Bytes)` | `Outcome of Digest because SecurityIssue` | |
| `digest content(value: Digest)` | `Bytes` | |
| `read verification key(from: Bytes)` | `Outcome of VerificationKey because SecurityIssue` | |
| `verification key bytes(value: VerificationKey)` | `Bytes` | |
| `read signature(from: Bytes)` | `Outcome of Signature because SecurityIssue` | |
| `signature bytes(value: Signature)` | `Bytes` | |
| `verify signature(value: Signature, for: Bytes, context: Bytes, using: VerificationKey)` | `Outcome of Bool because SecurityIssue` | |
| `read authenticator(from: Bytes)` | `Outcome of Authenticator because SecurityIssue` | |
| `authenticator bytes(value: Authenticator)` | `Bytes` | |
| `read sealed bytes(from: Bytes)` | `Outcome of SealedBytes because SecurityIssue` | |
| `sealed bytes(value: SealedBytes)` | `Bytes` | |
| `read password record(from: Bytes)` | `Outcome of PasswordRecord because SecurityIssue` | |
| `password record bytes(value: PasswordRecord)` | `Bytes` | |
| `read identifier(from: Bytes)` | `Outcome of Identifier because SecurityIssue` | |
| `identifier bytes(value: Identifier)` | `Bytes` | |
| `secure bytes(count: Nat, using: EntropyGrant)` | `Outcome of Bytes because EntropyIssue` | `Random` |
| `new identifier(using: EntropyGrant)` | `Outcome of Identifier because EntropyIssue` | `Random` |
| `protect bytes(value: Bytes, using: SecretGrant)` | `Outcome of Secret because SecretIssue` | `Secret` |
| `open secret(named: String, using: SecretGrant)` | `Outcome of Secret because SecretIssue` | `Secret` |
| `open encryption key(named: String, using: SecretGrant)` | `Outcome of EncryptionKey because SecretIssue` | `Secret` |
| `open authentication key(named: String, using: SecretGrant)` | `Outcome of AuthenticationKey because SecretIssue` | `Secret` |
| `open signing key(named: String, using: SecretGrant)` | `Outcome of SigningKey because SecretIssue` | `Secret` |
| `new encryption key(using: SecretGrant, entropy: EntropyGrant)` | `Outcome of EncryptionKey because SecurityIssue` | `Random, Secret` |
| `new authentication key(using: SecretGrant, entropy: EntropyGrant)` | `Outcome of AuthenticationKey because SecurityIssue` | `Random, Secret` |
| `new signing key(using: SecretGrant, entropy: EntropyGrant)` | `Outcome of SigningKey because SecurityIssue` | `Random, Secret` |
| `verification key(for: SigningKey)` | `Outcome of VerificationKey because SecurityIssue` | `Secret` |
| `authenticate bytes(content: Bytes, context: Bytes, using: AuthenticationKey)` | `Outcome of Authenticator because SecurityIssue` | `Secret` |
| `verify authenticator(value: Authenticator, for: Bytes, context: Bytes, using: AuthenticationKey)` | `Outcome of Bool because SecurityIssue` | `Secret` |
| `sign bytes(content: Bytes, context: Bytes, using: SigningKey)` | `Outcome of Signature because SecurityIssue` | `Secret` |
| `seal bytes(content: Bytes, context: Bytes, using: EncryptionKey, entropy: EntropyGrant)` | `Outcome of SealedBytes because SecurityIssue` | `Random, Secret` |
| `open bytes(from: SealedBytes, context: Bytes, using: EncryptionKey)` | `Outcome of Bytes because SecurityIssue` | `Secret` |
| `password record(for: Secret, entropy: EntropyGrant)` | `Outcome of PasswordRecord because SecurityIssue` | `Random, Secret` |
| `verify password(value: Secret, against: PasswordRecord)` | `Outcome of Bool because SecurityIssue` | `Secret` |
| `export secret(value: Secret, using: SecretExportGrant)` | `Outcome of Bytes because SecretIssue` | `Secret` |
| `export encryption key(value: EncryptionKey, using: SecretExportGrant)` | `Outcome of Bytes because SecretIssue` | `Secret` |
| `export authentication key(value: AuthenticationKey, using: SecretExportGrant)` | `Outcome of Bytes because SecretIssue` | `Secret` |
| `export signing key(value: SigningKey, using: SecretExportGrant)` | `Outcome of Bytes because SecretIssue` | `Secret` |
| `destroy secret(value: Secret)` | `Unit` | `Secret` |
| `destroy encryption key(value: EncryptionKey)` | `Unit` | `Secret` |
| `destroy authentication key(value: AuthenticationKey)` | `Unit` | `Secret` |
| `destroy signing key(value: SigningKey)` | `Unit` | `Secret` |

The operations without an effect need no authority, and their results are ordinary data.

**Admitting bytes.** Each `read` operation checks bytes before it admits them. A Digest,
Authenticator or Identifier needs exactly 32, 32 or 16 bytes, and a Signature exactly 64. A
VerificationKey needs 32 bytes that decode to a curve point which is not of small order. Any
other input is `Malformed`. Each `bytes` accessor returns the exact encoding. An admitted
Identifier does not certify that its bytes are random.

**Digests.** `digest bytes` returns raw SHA-256 of the content, including empty content, with no
frame.

**Frames for tags and signatures.** Authentication and signatures cover this frame of the context
and the content:

```text
frame(tag, context, content) =
  ASCII("RAVA-SECURITY") || 0x00 || tag:u8 ||
  len(context):u32be || context || len(content):u64be || content
tag = 0x01 for HMAC-SHA256; 0x02 for Ed25519
```

Empty context and empty content are valid and stay length-delimited.

**Message authentication.** `authenticate bytes` returns HMAC-SHA256 of the frame.
`verify authenticator` recomputes the tag and compares it in constant time.

**Signatures.** `sign bytes` is deterministic Ed25519 over the frame; it is neither Ed25519ph nor
Ed25519ctx. `verify signature` is strict verification, which rejects small-order and malleable
signatures.

**Wrong tags, signatures and passwords.** These give perfect `false`, never a failure.

**Sealed envelopes.** `seal bytes` encrypts with XChaCha20-Poly1305 under a fresh 24-byte nonce
from operating-system entropy. The caller never supplies a nonce. The envelope is:

```text
ASCII("RVSB") || 0x01 || nonce[24] || length:u64be || ciphertext[length] || tag[16]
associated data = ASCII("RVSB") || 0x01 || nonce[24] || length:u64be ||
                  len(context):u32be || context
```

Its total length is exactly 53 + `length`.

`read sealed bytes` checks the structure without opening:
- bad magic, truncation, trailing bytes or a wrong length is `Malformed`;
- another version is `UnsupportedProfile`;
- a declared length above the content limit is `TooLarge`.

`open bytes` gives `AuthenticationFailed` for a wrong key, context or ciphertext, and returns no
plaintext. Empty content still carries a tag that authenticates the context. One key origin
refuses after 2^32 seals.

**Password records.** `password record` draws a 16-byte salt and derives Argon2id (version 0x13,
m=65536 KiB, t=3, p=4, 32-byte output) of the Secret's bytes:

```text
ASCII("RVPW") || 0x01 || salt[16] || verifier[32]       // exactly 53 bytes
```

`verify password` derives Argon2id again with the record's salt and compares in constant time.

`read password record` does no password work:
- bad magic or any length but 53 is `Malformed`;
- another version is `UnsupportedProfile`.

At most two password calls run at once; a third is `Busy`. The derivation's 64 MiB workspace is
reserved before any work, and wiped before release.

**Entropy.** `secure bytes` and `new identifier` draw from the operating system's secure random
source. No fallback exists: a failed source is `Unavailable`. The full requested count is spent
from the grant before the source is asked, even if it then fails. A zero count spends one call and
returns empty Bytes. Test hosts may install fixture entropy for a run. No manifest field,
argument or environment variable can select it.

**Secrets and keys.**
- `protect bytes` copies Bytes into a new Secret.
- `open secret` and the three `open … key` operations copy a manifest slot's launch snapshot.
- The three `new … key` operations draw 32 bytes of entropy.
- A resource keeps the uses of its slot or create record. Each borrowing operation needs its
  use.
- `verification key` derives the public key.
- An export needs the resource's `export` use and a `SecretExportGrant` for its origin and
  purpose. It returns ordinary Bytes, which are never wiped. A signing key exports its 32-byte
  seed.
- A destroy needs no grant and spends nothing. It is allowed after revocation and during
  cancellation.
- Revoking a secret grant wipes the bytes of its open resources. Destroying them is still
  required.

**Issues.** Each issue type lists its cases in the order they are checked:
- `EntropyIssue`: `Denied`, `TooLarge`, `QuotaExceeded`, `Unavailable`, `Cancelled`.
- `SecretIssue`: `Denied`, `Missing`, `InvalidMaterial`, `TooLarge`, `QuotaExceeded`, `Busy`,
  `Cancelled`.
- `SecurityIssue`: `Malformed`, `UnsupportedProfile`, `TooLarge`, `AuthenticationFailed`,
  `SecretFailure with SecretIssue`, `EntropyFailure with EntropyIssue`, `Cancelled`.

When `Denied` applies:
- A revoked or foreign grant.
- A name the grant does not list, or a slot of another purpose. `Denied` does not say which.
- A missing use.

When the other cases apply:
- `Missing`: an allowed slot whose variable is unset.
- `InvalidMaterial`: material that does not decode, or a key that is not 32 bytes.
- `QuotaExceeded`: a call that exceeds a grant's budget.
- `Busy`: a call that exceeds concurrent capacity.

**Order of checks.** An operation:
1. checks its handles in signature order;
2. checks its limits;
3. reserves its quota and entropy together, so that a refusal spends nothing;
4. runs the primitive;
5. checks revocation and cancellation again before it publishes a result.

Once admitted, a call has spent its quota even if it is then cancelled. A cancelled call
publishes nothing.

**Grants in the manifest.** A manifest selects the three grants as `[grants.<name>]` tables. All
fields are required, and unknown fields are refused. Zero budgets grant no work.

```toml
[grants.entropy]
kind = "entropy"
maximum_bytes = 4096
maximum_calls = 64

[grants.keys]
kind = "secret"
slots = [{ name = "signing", purpose = "signing-key", credential_env = "APP_SIGNING_KEY", encoding = "base64", uses = ["sign", "verification-key"] }]
create = [{ purpose = "secret", uses = ["password-record", "verify-password"] }]
maximum_live_handles = 8
maximum_live_bytes = 65536
maximum_operations = 1000
maximum_password_operations = 4
maximum_in_flight = 4

[grants.export]
kind = "secret-export"
from = "keys"
purposes = ["secret"]
maximum_bytes = 1024
maximum_calls = 4
```

**Purposes and uses.** Each purpose has a closed set of uses:

| Purpose | Uses |
| --- | --- |
| `secret` | `password-record`, `verify-password`, `export` |
| `encryption-key` | `seal`, `open`, `export` |
| `authentication-key` | `authenticate`, `verify-authenticator`, `export` |
| `signing-key` | `sign`, `verification-key`, `export` |

**Slots.**
- A slot's `encoding` is `utf8` or canonical padded `base64`. A key slot must use `base64` and
  decode to exactly 32 bytes.
- The launch resolves only selected slots, once each. Every slot gets its own snapshot.
- A `secret-export` table's `from` names a `secret` table selected in the same launch.
  Otherwise the launch fails before entry.
- A slot's variable cannot also be selected by an environment grant or a provider credential.

## Installation, source ownership and locks

The compiler and language server select the same verified catalog and immutable
source snapshots. Their executable-relative payload is `share/rava/stdlib`.
For development, `RAVA_STANDARD_LIBRARY` explicitly selects an absolute directory
containing the matching payload. Empty, relative, missing, changed or incompatible
selections fail when the library is needed. Unrelated project programs can run
without loading a library. There is no network fetch or fallback library search.

Go-to-definition opens the real installed wrappers. Inspection is supported;
project formatting, overlays and editor edits cannot replace installed sources,
including through filesystem aliases. `format --check` can inspect them.
`format --stdin-filepath` transforms supplied text and confers no Standard origin.

Project-only packages retain lock schema 1. Standard admission uses schema 2,
adding bundle, profile, bridge and standard source/interface identities. These
identities are installation-path independent. A moved intact bundle retains lock
validity; changed input requires explicit `rava lock`. Analysis revalidates library
inputs before returning cached results. Compiled executables contain the required
runtime implementation and continue running without the installed source files.

Private intrinsic names belong to the paired compiler/runtime bridge. Copied
source, module spelling, aliases and function values cannot confer intrinsic
access. Native linking requires the matching bridge identity before an output
executable is published.

## Lists

`Rava.List` operates on the existing immutable `List of Item`. Its fifteen public
operations require no host authority. Empty input and large Nat counts retain
ordinary value semantics; exhausted execution or allocation budgets are R011
faults.

| Operation and labels | Result and behavior |
| --- | --- |
| `prepend(value:, to:)` | List with a new first element and a shared tail |
| `reverse(in:)` | List in reverse order |
| `first items(count:, in:)` | Up to count elements, in order |
| `items after first(count:, in:)` | Shared suffix after up to count elements |
| `paired items(left:, right:)` | Outcome containing corresponding pairs; unequal inputs report both complete lengths |
| `separated pairs(in:)` | Pair of the ordered left and right lists |
| `chunks(in:, size:)` | Outcome containing consecutive chunks, with a possibly shorter final chunk |
| `flatten(in:)` | One level of concatenation in original order |
| `accumulate(over:, initial:, using:)` | Final state after left-to-right pure callbacks |
| `accumulated states(over:, initial:, using:)` | Initial state and each following state |
| `first matching(in:, where:)` | Option of the first match; later callbacks are skipped |
| `first index(in:, where:)` | Option of its zero-based Index |
| `first item(in:)`, `last item(in:)` | Option; absent on empty input |
| `integers(starting:, until:)` | Exact ascending Int values in a half-open range |

`ListSizes` contains `left` and `right` Nat counts. `ListShapeIssue` has
`SizeMismatch with ListSizes` and `ZeroChunk`. A zero chunk size fails even for
empty input. Counts beyond input length are accepted; they take the whole list
or leave an empty suffix as appropriate.

`prepend`, `reverse`, `flatten`, `separated pairs` and ownership-preserving
`accumulate` callbacks transfer affine elements. Other operations require
shareable elements because they can discard an input or retain copies.
`accumulated states` also requires shareable state. These requirements are checked
at the verified public declaration's call boundary. Callbacks require no effects.

Source metadata contains the signatures, costs and checked examples. The
[implementation decisions](../../design/118-stdlib-after-rc3.md) record the
compiler bridge and current traversal performance finding.

## Mathematics and statistics

`Rava.Mathematics` provides 42 operations covering natural arithmetic, signs,
integer division policies, gcd/lcm, powers and roots, rational decomposition and
rounding, explicit Float64 arithmetic, comparison, exact conversion and numeric
functions. `Rava.Statistics` provides twelve operations: four exact rational
statistics and eight approximate reductions. Its imports admit Mathematics and
List automatically. Their source metadata supplies every signature, operation
contract and checked example.

Integer division explicitly chooses `TowardZero`, `Floor` or
`NonNegativeRemainder`. Rational rounding uses Core `RoundingMode`. Exact
statistics use `VariancePolicy` and `QuantilePolicy`; invalid quantile points are
refused before list processing. Empty results use Option, while declared domain
failures use the documented closed Outcome issue families.

Approximate operations follow binary64 semantics, including signed zeros,
infinities, overflow and underflow. Generated NaN is the positive quiet canonical
NaN, except that explicit negate/absolute preserve payload and change only sign.
Approximate mean and variance retain their intermediate rounding: an overflowing
sum may make the mean infinite. Exact conversion preserves every finite binary64
value as a rational subject to the numeric budgets.

The shared runtime uses libm 0.2.16 and compensated finite atan2 as recorded in
[Design 118](../../design/118-stdlib-after-rc3.md). Correct rounding is required for
square and cube roots; other numeric functions must stay within one ulp on the
retained independent oracle matrix. Qualification records identify the platform,
fixture and observed bounds. List traversal and sort storage, numeric work,
returned values and managed tracing retain their separate budget and cost rules.

## Binary representations

`Rava.Binary` supplies eight pure operations specified by
[Design 119](../../design/119-binary-encodings.md). Hex and base64 use explicit
case, alphabet and padding policies; decoders report exact scalar positions,
reject malformed padding and nonzero unused bits, and accept empty input. Hex
accepts either letter case. Whitespace and prefixes are rejected.

Fixed-width integer reads/writes take `IntegerWidth`, `Signedness` and `ByteOrder`.
Widths are 8, 16, 32, 64 and 128 bits; signed representations use two's complement.
Readers require exactly the selected number of bytes, and writers reject
out-of-range Int values. Float reads/writes take explicit byte order and preserve
all 64 bits, including signed zero and NaN payloads. The existing numeric budget
applies to the decoded Int magnitude and to Float64's stored bit-pattern Int.

Every operation borrows its immutable inputs, publishes a complete value, and
uses the existing String, Bytes, temporary-memory and numeric budgets. No grant,
ambient byte order or encoding repair is involved. The bundled source provides
all labelled signatures, typed failures and checked examples.

## Bounded patterns

`Rava.Pattern` supplies fourteen pure operations: pattern compilation/source,
match/group inspection, splitting, checked replacement templates, and replacement
by template or pure callback. [Design 120](../../design/120-pattern-runtime-reconciliation.md)
reconciles the [operation contracts](../../design/73-bounded-patterns/OPERATIONS.md)
with the current bridge. The bundled source includes every labelled signature,
typed reason and checked example.

The fixed `rava-pattern-0.1` profile uses Unicode 16.0.0. Matching is leftmost-first;
anchors and boundaries see the whole input even when a search starts later.
All public positions and ranges count Unicode scalars. Case-insensitive patterns
use simple folding: `(?i)ß` matches `ẞ`, while `SS` requires an explicit full-folding
text operation. `Rava.String`'s case-folding operations retain their full-folding
contract.

After a non-empty match, the next search begins at its end. After an empty match,
it advances one scalar; a terminal empty match is reported once. Thus `a*` over
`baab` has ranges `[0,0)`, `[1,3)`, `[3,3)`, `[4,4)`, and replacing each with `-`
gives `-b--b-`. Splitting retains empty fields. Groups retain source numbering,
including absent groups removed by pattern optimization.

Templates use `${name}`, `${number}` and `$$`. Compilation checks every hole;
unmatched groups expand to empty text. Source syntax, template syntax and search
indexes have separate typed failures. Compiled Pattern and Replacement values
compare by their retained source values and share immutable programs across tasks.

The source limit is 65,536 UTF-8 bytes, nesting is at most 64, and at most 32
explicit captures and 512 Unicode-class occurrences are admitted. Program and
capture-state limits apply before publication. `RAVA_MAX_PATTERN_WORK` bounds
each kernel call, defaulting to 16,777,216 ticks. Both engine paths, template scans,
scalar-coordinate scans, replacement-part visits and copied bytes are metered.
Search scratch is admitted before either cache or capture arrays are built;
managed-value, String and task-transfer budgets remain in force.

## URLs and HTTP values

`Rava.Url` supplies 26 pure operations for checked URLs, components, resolution,
path/query/fragment construction, percent encoding and form pairs. `Rava.Http`
supplies nine for header names/values and lexical cookies. The modules perform
value processing; host network operations retain their separate grants.
[Design 121](../../design/121-url-and-http-runtime-reconciliation.md) reconciles
[Design 74's contracts](../../design/74-urls-and-protocol-values/OPERATIONS.md)
with the current runtime. Every operation has labelled signatures, typed reasons
and a checked example in the bundled source.

The `rava-url-0.1` profile pins Unicode 16. URL parsing rejects controls, spaces,
backslashes, malformed escapes, embedded credentials and file URLs. Authority
text is limited to 1,024 scalars before and after canonicalization; DNS labels
and domains observe their explicit length bounds. Parsing canonicalizes scheme,
host and default ports, preserving existing percent spelling until normalization
is requested. Relative resolution follows the checked base; an opaque base admits
fragment references and rejects empty or path references. SafeUrl conversion is
fallible because its released DNS-length policy is broader.

Mutation arguments are decoded text. Encoding therefore treats a literal percent
as data; path segments cannot be `.` or `..`. Query pairs preserve order and
duplicates. Replacing with an empty pair list removes the query punctuation.
Percent/form decoding reports the earliest scalar error, including the originating
escape of malformed UTF-8. Form encoding uses `+` for spaces.

Header names are ASCII tokens and normalize to lowercase. Header values preserve
interior whitespace while rejecting leading/trailing whitespace, controls and
non-ASCII text. Cookies preserve the validated lexical spelling, including quotes;
parsing a Cookie header retains order and duplicate names. Constructors publish
complete immutable values suitable for task transfer.

String, collection, temporary-storage and execution budgets cover validation,
encoding and publication. Mutations size the complete URL before emission. URL
backend offsets impose an additional u32 bound; standalone form encoding follows
the host-selected String bound. Managed Strings retain no spare parser capacity.
The pinned parser runs within admitted storage and is checked for cancellation
at its boundaries; one backend invocation has no internal cancellation callback.

## HTTP requests

`Rava.HttpClient` sends HTTP requests under an `HttpGrant`, which a launch gives with an
`http-client` grant or `--site` (`docs/guides/GRANTS.md`). It supplies fifteen operations, each
requiring `Network` except `redirect target`:

- `send request` makes one attempt and reads the whole response into memory, within the grant's
  buffered bound of 8 MiB by default.
- `open response` returns the status and headers with a reader for the body, which may be larger
  than the buffered bound.
- `open upload` sends a request's head and returns an `Upload` whose writer carries the body,
  with `Content-Length` when a length is given and chunked otherwise. `finish upload` ends it
  and returns the response with a reader, and `abandon upload` gives it up.
- `read from response`, `close response reader`, `write to upload` and `flush upload` run IO's
  kernels on HTTP streams and need only `Network`, like the console and file stream operations.
- `redirect target` resolves a 301, 302, 303, 307 or 308 response's `Location` against the
  request's URL. Following it is a new request that the grant must allow.
- `narrow http to origins`, `narrow http to paths`, `restrict http`, `limit http uploads` and
  `limit http downloads` return a grant holding less, as the file narrowings do.

A request is a value: a `Method`, a `Url.Url`, a list of `Http.Header` and a body of `Bytes`.
The host sets `Host` and the framing headers, and a request that sets one of them, a `Proxy-`
header, or the header a credential supplies is refused with `ReservedHeader`. Received header
values are `Bytes`, because servers may send octets a header value refuses. An error status such
as 404 is a perfect `Response`.

A failure is `HttpFailure`, a `Failure` of `HttpIssue` whose context says whether the request
may have reached the server: `NotSubmitted` when nothing was sent, and `Unknown` once any byte
may have been. Each call is one attempt over HTTP/1.1, with no redirects, retries, proxies,
cookies or decompression, and one deadline from the `wait` covers it within phase timeouts of
10 s for resolution, 10 s for connecting and 60 s idle.

## Databases

`Rava.Database` opens SQLite 3.54.1 databases under a `DatabaseGrant`, which a launch gives
with a `database` grant (`docs/guides/GRANTS.md`). Its effectful operations require
`[FileRead, FileWrite, Network, State]`, the same ceiling for every driver.

- `lease database` takes a clean session from the grant's pool. `execute statement` runs one
  statement that returns no rows, and `query rows` starts one that does, returning a cursor.
  `next row` reads one row at a time, `finish rows` drains the rest and returns the lease, and
  `abandon rows` stops the statement and discards the session.
- `begin transaction`, `commit transaction` and `rollback transaction` manage one transaction;
  SQLite admits `Serializable` only. `release database` returns an idle session to its pool,
  and `close database` discards it, rolling back an open transaction and never committing.
- Every one of these consumes its lease or cursor and returns a fresh one, and a failure
  settles the session before it returns, keeping what is known of commitment: `NotSubmitted`,
  `InTransaction`, `Committed`, `RolledBack` or `Unknown`. Its `DatabaseContext` also gives
  SQLite's symbolic `code`, the `sql_offset` where SQLite found an error in the statement's text
  when it gives one, the `origin` of the call (a `Rava.Failure.Origin`: the program's own source,
  line and column of the nearest call outside the bundled library) and its cleanup failures. It
  never holds the SQL, a bound value or the database's path.
- `column value`, `named column`, `column integer`, `column string`, `column bytes`,
  `column decimal` and `at database column` read rows without any effect.
- `migration status` and `apply migrations` run a plan of named steps, each step with its
  journal row in one transaction, and refuse a history that is not a prefix of the plan.
- `select database`, `restrict database` and `limit database storage` narrow the grant.

A statement's placeholders are exactly `?1` to `?n`. SQLite takes Integer, Approximate,
Characters and Binary parameters and their typed NULLs; Boolean and Decimal are encoded by the
application. Cells keep SQLite's actual storage class, and a REAL that is not finite is
`OutOfRange`. Application SQL cannot call SQLite's clock and randomness functions or its
connection-history functions, and pragmas, attachment and transaction statements are refused.
A column default that calls one of those functions or names `CURRENT_DATE`, `CURRENT_TIME` or
`CURRENT_TIMESTAMP` is `Denied` in a migration, and a database that already has one is `Denied`
when a session opens on it. A build whose SQLite lacks the recorded compile options cannot open
a database (`Unavailable`).

## Decisions

`Rava.Decisions` asks a model questions about text, images and JSON under a
`ProviderGrant` whose operations include `decide`, and returns typed answers
(`docs/guides/DECISIONS.md`). `decide(questions:, from:, using:)` requires `[Network]`.

- A `Question` is a `Predicate` (its answer is a probability from 0 to 1), a `Choice` among
  named values with their meanings, or a `Score` on 2 to 10 ordered levels. Each has a unique
  `name` and may carry its own `Image`.
- `Evidence` is `Words` (a Text), `Picture` (an Image) or `Data` (a Json), sent in order and
  exactly as given.
- Rava checks 1 to 400 questions, distinct names, distinct choice values and the level count
  before anything is sent; a broken question is `InvalidQuestion` naming it.
- An `Answer` is `Probability`, `Chosen`, `Scored` or `Declined`; probabilities and confidences
  are exact Numbers read from the reply's decimal text. A reply whose answers do not match the
  questions asked (a missing or unknown name, a choice not offered, a probability outside 0 to
  1) is `InvalidResponse`. `probability of`, `choice of` and `score of` read an answer by name.
- `decode image` accepts PNG, JPEG, GIF and WebP of at most 20 MiB and reads their size; no
  address is fetched on the program's behalf.
- `DecisionIssue` keeps the service failures (`InvalidCredential`, `Denied`, `RateLimited` with
  retry advice, `QuotaExhausted`, `Unavailable`, `DeadlineExceeded`, `Cancelled`,
  `InvalidResponse`, `Other`). Thresholds belong to the program; the library never picks one.

## CSV rows and codecs

`Rava.Csv` supplies `parse csv(from:)`, `render csv(rows:)` and `csv codec()`.
Rows are `List of (List of String)`, with explicit headers and domain conversion
chosen by the caller. The ordinary `Rava.Codec.ValueCodec` composes these two
operations. Design 122 defines the `rava-csv-0.1` profile: comma separators,
doubled quotes, UTF-8 fields, LF/CRLF input and CRLF output. Rendering quotes empty
fields and fields containing quotes, commas or record-ending characters. A zero
field row returns `EmptyRow`; zero rows render as empty text. Ragged rows are valid.

`Unexpected` and `UnclosedQuote` carry `CsvLocation` with zero-based source-scalar,
logical-row and field indexes. Input order determines syntax errors. Execution
limits remain faults, with collection limits applied to each list individually.
Direct work is O(b+f+r) in bytes, fields and rows, including empty fields. Exact
scratch reservations and managed String admission precede copying; partial managed
output is rolled back on execution faults. No host grant or file access is involved.

## TOML values and codecs

`Rava.Toml` supplies `parse toml(from:)`, `render toml(value:)` and `toml codec()`.
The `rava-toml-1.0` profile has a table root and ordinary recursive values for
strings, signed 64-bit integers, Float64, Bool, four temporal literal kinds,
arrays and tables. It uses Rava.Codec's shared Field/Element path segments.
Syntax reports a source-scalar Index; invalid public values report their value
path and reason. Temporal text is explicit and carries no timezone authority.

Rendering sorts table keys, preserves array order, quotes all keys and strings,
and writes root entries with LF and nested tables inline. The codec law is
`parse(render(value)) = normalize(value)`. Finite float bits including negative
zero are preserved; NaNs canonicalize. Temporal fractions retain nanoseconds and
truncate further digits. Known zero offsets become Z; unknown -00:00 is retained.
The eager-document ceilings are one MiB, 16,384 nodes and 128 container levels,
with ordinary execution and collection limits applied additionally. Design 123
specifies cancellation, checked allocation, parser stack and rollback boundaries.


## Paths, files and temporary ownership

`Rava.Files` supplies 35 operations over Core's explicit FileRead and FileWrite
capabilities. Its path operations construct the root, append one checked child,
find the parent or file name, list segments and render a relative path. Narrowing
retains ancestor revocation and shared grant quotas. Enumeration supplies direct
children, a depth-bounded walk, file information and immutable directory
snapshots. Snapshot differences compare exact byte-segment identities and return
Added, Removed or Modified entries; invalid or duplicate snapshot names are
InvalidSnapshot. EntryName preserves UTF-8 names as Text and other names as Raw.

Namespace operations create one directory or missing parents, remove files,
empty directories or trees, and move an entry without replacing its destination.
ChangeReceipt retains the relative path, completed entry count and achieved
persistence. An Accepted request reports Written after the namespace change. Interrupted outcomes and execution faults after mutations preserve
completed-change evidence. FileWrite grants require `remove = true` for removal;
`maximum_entries` bounds enumeration and namespace work. Unspecified entry limits
use 65,536. Traversal has an execution depth ceiling of 128.

File readers and writers use Rava.IO, or `read from file`, `write to file`, `flush file writer`,
`close file reader` and `close file writer`, which run the same kernels and require only
`FileRead` or `FileWrite`. This regular-file profile accepts Unbounded
waits; Immediate and finite waits return UnsupportedWait before host work.
Writers stage their content, publish once on flush, and freeze content at that
point. A durability failure permits retrying durability only. Closing accepted,
unpublished content discards it and returns a typed close failure.

`make temporary directory` returns an affine TemporaryDirectory; `temporary path`
borrows it and `finish temporary directory` consumes it on every result. Cleanup
uses captured authority even after revocation and attempts removal once. Live
owners and file stages protect their paths and ancestors from cooperating
filesystem changes through wider grants, aliases and task copies. The host
refuses an observed external replacement. The profile requires external
namespace writers to preserve owned entry names until settlement.

See [Design 124](../../design/124-filesystem-implementation.md) for allocation, cancellation,
cleanup ceilings and platform boundaries. Each
operation's executable source documentation records its full signature and
composition example.

## Console streams and application exit

Rava.Console supplies twenty operations: standard input, standard output, standard
error, terminal info, render line, exit status, success, failure, exit code,
presentation and limit console; the stream operations `read from console`,
`write to console`, `flush console writer`, `close console reader` and
`close console writer`, which run IO's kernels on console streams and require only
`Console`; and the printing functions below. Design 125 specifies the console contracts. A launch policy's console grant
lists `read` and `write`, and its `maximum_write_bytes` counts written bytes; a legacy
grant's `maximum_bytes` is shared across process channels. IO owners lease
one channel until consuming close; byte operations retain partial progress.
The real macOS profile supports Unbounded waits and protects writes from SIGPIPE.
Other real writer targets currently return Unavailable.

Rendering uses the explicit Unicode17Narrow profile with unicode-width 0.2.2,
visible control escapes and fixed optional SGR. It never reads environment-based
color preferences. A main returning bundled Console.ExitStatus emits no implicit
stdout value and returns its validated 0..255 code after all owners settle.
Plain reference and native launch support raw streams; reference --json refuses
Console authority before program execution.

| Function and labels | Result |
| --- | --- |
| `print(value: String, using: Console)` | `Outcome of Unit because PrintFailure` |
| `print line(value: String, using: Console)` | `Outcome of Unit because PrintFailure` |
| `print error(value: String, using: Console)` | `Outcome of Unit because PrintFailure` |
| `print error line(value: String, using: Console)` | `Outcome of Unit because PrintFailure` |

Each acquires standard output (`print`, `print line`) or standard error, writes the
UTF-8 bytes of `value` exactly, flushes and closes the writer, and requires only
`Console`. The `line` forms then write exactly one LF as a second write, also after
an empty value or one already ending in LF. Nothing else is added or converted, so
terminal control sequences in `value` reach the terminal; `render line` gives the
safe form. An empty `print` still acquires, flushes and closes. They are ordinary
Rava over the stream operations above, the same on both engines.

`PrintFailure` has `reason of PrintStop`, `progress of IO.WriteProgress` and
`cleanup of Option of (IO.CloseFailure of (ConsoleIssue))`. `PrintStop` is
`Acquire with ConsoleIssue`, `Write with IO.IOStop of (ConsoleIssue)`,
`Flush with IO.FlushFailure of (ConsoleIssue, ConsoleReceipt)` or
`Close with Pair of ConsoleReceipt and (IO.CloseFailure of (ConsoleIssue))`. The reason
is the first stage that failed, and a write failure is not followed by a flush.
Progress counts the bytes of the whole output, LF included: the accepted prefix and
the uncertain bytes after it, zero when acquisition failed. The writer is closed on
every outcome; when that close fails after a failed write or flush, its failure is
`cleanup`, and when it fails alone it is the `Close` reason. Repeating a failed print
can repeat its accepted prefix.


## Clocks, calendars and exact time text

`Rava.Time` supplies 24 operations under [Design 126](../../design/126-clocks-calendars-implementation.md).
Stopwatch and Schedule are immutable closed values tied to their issuing host's
Clock domain. Waiting releases the task's execution capacity, checks cancellation
and revocation within 5 ms, and settles the host guard before queuing to resume.
Skip advances missed schedules to the first future tick; Burst delivers one
stored tick at a time. Test-host waits advance the shared selected clock without
moving it backward. CivilDate stores a signed Gregorian ordinal and supports
order through an ordinary private Rava key function.

Dates include year zero and years -9999..9999. Month addition precedes day
addition and observes MonthEndPolicy. Calendar contexts select jiff-tzdb 0.1.8
(IANA 2026c) and explicit gap/fold policies. Conversions read the bundled data
and report the narrower jiff Timestamp range through CalendarIssue.OutOfRange.

RFC 3339 rendering covers UTC years 0000..9999 through the last nanosecond of
9999-12-31. Parsing accepts exact offsets and one through nine fractional digits;
syntax errors precede LeapSecond and component-range errors. Unexpected retains
the first mismatching Unicode scalar index. Duration text sums nonnegative
integral terms from weeks through nanoseconds using arbitrary-precision integers.
Renderers size and admit exact output storage before emission. Text scans poll
cancellation, arithmetic scratch is reused across terms, and zone decoding admits
32 times the pinned data length plus 64 KiB before backend allocation.
