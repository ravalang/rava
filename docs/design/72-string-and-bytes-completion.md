# Design 72 — String and Bytes completion

**Status:** Implemented in Rava 0.0.2: `Rava.String` grows from 16 to 45 public
operations (kernel codes 200–225), and the new `Rava.Bytes` (eleven operations,
codes 226–234) and `Rava.Text` (two operations, code 235) modules join it, with
the bridge table in schema 2. The design covers strings and byte conversion,
Unicode text units and structured Text. Governing records: SPECIFICATION
R009–R012, R015, R025–R027 and R065; LIBRARY §1, §6 and §8; STANDARD-LIBRARY.md;
Designs [52](52-text-and-unicode-contracts.md) with its
[operation annex](52-text-and-unicode/OPERATIONS.md),
[55](55-failure-and-evidence-contracts.md), [56](56-bundled-standard-library.md)
and [75](75-shared-foundations-of-the-bundled-library.md). Design 75 holds every
mechanism this design shares with the other bundled modules: bridge naming and
admission, code allocation, the bridge dependency manifest, execution budgets,
opaque types, labels, names and catalog dependencies. This design keeps only what
is specific to its three modules.

## The problem

The first `Rava.String` gives a program counts, selection, slicing, segmentation, exact search,
normalization and casing over `String`. It gives nothing that takes a string
apart along a separator, nothing that trims, replaces, joins, pads or reverses,
no way to read a number out of text or write one into it, and no way to look
inside a `Bytes` value at all. `Bytes` can be made from a `String` or a file and
decoded strictly as a whole; a program reading a socket or a large file in chunks
cannot decode across chunk boundaries, and a program that wants replacement
characters instead of a failure has no operation for it. `Text` projects to a
`String` through `plain text`, which also erases the boundary between two
paragraphs and two literal line feeds.

Splitting one `name=value` line today takes three outcomes, none of which can be
imperfect from a start of zero and valid coordinates, and each of which the
program must still handle:

```rava
domain Workaround
import Rava.String as Strings

def split once(from line of String) ret Option of (Pair of String and String) =
  when call Strings.find substring(in: line, matching: "=", starting: call index(value: 0))
    is imperfect with issue then
      return absent
    is perfect with found then
      when found
        is absent then
          return absent
        is present with range then
          let length be call Strings.scalar count(of: line)
          let head be call Strings.slice scalars(from: line, range: Strings.ScalarRange { start: call index(value: 0), until: range's start })
          when head
            is imperfect with issue then
              return absent
            is perfect with name then
              let tail be call Strings.slice scalars(from: line, range: Strings.ScalarRange { start: range's until, until: call index(value: length) })
              when tail
                is imperfect with issue then
                  return absent
                is perfect with value then
                  return present with (name, value)
```

Splitting a whole document this way is quadratic, because every scalar slice
traverses from the start of the input. A number in that value still has no way
into an `Int`.

## Decisions

**1. Three bundled modules, one owner each.** `Rava.String` gains the text
operations. `Rava.Bytes` is new and owns byte inspection, construction, search
and decoding. `Rava.Text` is new and owns structured projection and paragraph
construction. Bytes are not text and Text is not a string, so each family keeps
its own module under the `Rava.<Domain>` convention; a program that only
handles bytes admits only `Rava.Bytes`. None of the three depends on another
catalog module (Design 75 decision 9). Their kernels are bridged as Design 75
decides: intrinsic names and admission by its decision 1 (`_rava_string_`,
`_rava_bytes_`, `_rava_text_`) and codes by its decision 2 (`Rava.String`
200–225, `Rava.Bytes` 226–234, `Rava.Text` 235), with the table entries in
bridge schema 2. Every bridge entry
of this design is `public`, lowered as `kernel`, with no generics and no
constraints. No type here is opaque: each type a kernel signature names is a
`record` or `variant` entry of its module.

**2. One matching rule for every substring operation.** Splitting, replacing,
prefix and suffix tests and `contains substring` use the rule `find substring` already
followed: exact scalar sequences, no folding or normalization, leftmost
match first, matches never overlap, and an empty needle matches at every scalar
boundary including both ends; after an empty match the scan advances one scalar.
Empty-match progression goes beyond the earlier single-match rule, so it is
listed under Changes to earlier records; pattern operations inherit it for their
replacement and split operations. Consequently `split string(of: "abc", separator: "")` is
`["", "a", "b", "c", ""]`,
`replace all(in: "abc", matching: "", with: "-")` is `"-a-b-c-"`, and every
prefix, suffix and containment test with an empty needle is `true`. These
operations therefore have no declared failure. The alternative, a typed
`EmptyNeedle` failure on four operations, would put an `Outcome` on the most
common text operations for a case the search rule already defines, and
would keep them out of pure query stages, where `?` is unavailable.

The rule above holds and nothing else, the same whether the empty text is written
in the source or received while the program runs. The rule is documented beside
each operation with the `"abc"` examples.

Checked variants (Design 75 decision 10) leave the choice to the caller:
`Rava.String` also offers `checked split string(of:, separator:)` and `checked replace all(in:,
matching:, with:)`. Each returns `imperfect with EmptyNeedle` (variant
`NeedleIssue`) when the needle is empty and otherwise `perfect with` the result
of the unchecked operation. This follows Core's pair `dictionary` and `checked
dictionary` ("Use checked dictionary when duplicates must be rejected",
LIBRARY.md). Only these two get a checked form: they are the operations whose
result grows with every empty match. `split string once`, `replace first` and
the prefix, suffix and containment tests give one plain answer for an empty
needle. `EmptyNeedle` uses the word the specification already uses for this
case ("An empty needle matches at any valid start"). Both are ordinary Rava in
the bundled source and need no bridge entry.

The alternatives considered and why each is set aside:

- **A compile-time error for a written `""`: withdrawn.** The compiler would
  special-case the arguments of particular library functions, and the same value
  would be treated one way when written and another way when received. An empty
  needle is also not a mistake: `replace all(in: "abc", matching: "", with: "-")`
  is a legitimate way to put a separator around every character.
- **A switch on each call**, such as `split string(of: text, separator: sep,
  empty separator: false)`. `false` would have to mean a failure (the `Outcome`
  again) or the input unchanged, which contradicts `contains substring`, which is
  `true` for `""`. Rava also has no default arguments (R016), so every call would
  spell the switch.
- **A needle type that cannot be empty.** It would add a Core type, and a
  conversion at every call whose separator is received at run time, for a case
  the rule already defines.
- **A typed failure on the ordinary operations**: an `Outcome` on every call,
  even `split(",")`. It is offered instead as the separate checked operations
  above, for callers who want it.
- **The Python, JavaScript and Go variants.** A failure only in `split` (Python),
  or `split("")` into characters without the empty edge pieces (JavaScript, Java,
  Go), each make `split` disagree with `replace all` and `find substring` about
  where `""` occurs. The rule chosen gives Rust's `split` result and the
  `replace` result of Python, JavaScript, Java, Go and Ruby.

**3. Whitespace is Unicode `White_Space`.** Trimming removes scalars with the
Unicode 16.0.0 `White_Space` property: U+0009–U+000D, U+0020, U+0085, U+00A0,
U+1680, U+2000–U+200A, U+2028, U+2029, U+202F, U+205F and U+3000 (25 scalars,
from `PropList.txt`). U+200B ZERO WIDTH SPACE and U+FEFF are not `White_Space`
and are kept. The property is pinned with the rest of the Unicode data manifest
(Design 52 decision 2), so results do not depend on the host. `PropList.txt`
joins the pinned data files (144,253 bytes, recorded under Consequences).

**4. Lines end at LF, CR LF or CR.** `split lines` treats those three sequences
as terminators; a CR LF pair is one terminator. NEL, LS, PS, VT and FF are
whitespace, not line terminators: no file format Rava reads uses them as line
ends, and choosing the Unicode line-break set would split JSON and CSV lines at
characters their grammars keep inside a line. The piece after the final
terminator is omitted when it is empty, so `"a\n"` has one line, `"\n"` has one
empty line and `""` has no lines.

**5. Padding and reversing count extended graphemes.** `pad start`, `pad end`
and `reverse graphemes` use default extended grapheme clusters, so a combining
accent, a flag or an emoji ZWJ sequence stays with its base. Terminal columns
belong to the presentation profile of Design 52 decision 5; this design adds no
width operation, and a padded column of graphemes is documented as
such.

**6. Number spellings are the source literal grammar with three stated
differences.** `parse integer`, `parse natural` and `parse number` accept the
spelling grammar written under the table below, which is normative. It is the
literal grammar of R009 (ASCII digits, `_` between digits of the mantissa, `0x`
hexadecimal for integers, digits on both sides of a decimal point, an exponent
whose digits carry no `_`) with three differences: an optional leading `+` or
`-`; for `parse number`, an exponent after an integer mantissa (`1e3`, which
the source lexer rejects and which a program reads from data files) and the
reduced-fraction spelling `p/q` that Rava itself displays; and no
4,096-character literal limit, a spelling being bounded only by the String
ceiling and the `integer bit length` budget. Nothing else: no whitespace, no
thousands separators, no decimal comma, no other digit scripts. Locale
spellings belong to locale work: number-word parsing and formatting live in the
library with an explicit locale and policy. Approximate (`Float64`) spellings
are a later cut in `Rava.String`, beside this grammar, with `exact number` as
their exact input. An empty input is `Unexpected` at scalar index
0, the same case as any other input that ends before the grammar is satisfied;
no family has a separate empty case because no caller recovers differently
from it. Each parser has its own reason family holding only the cases it
produces, `IntegerParseIssue`, `NaturalParseIssue` and `NumberParseIssue`, so
that R023's exhaustive matching never asks a caller of `parse integer` for a
`Negative` or `ZeroDenominator` arm the grammar excludes; this is the reasoning
that kept an `EmptyNeedle` case off the substring operations in decision 2.
Rendering is the inverse with an explicit policy: `render integer` and `render
natural` take a `NumberBase`; `render fraction` writes the exact `p/q`; `render
decimal` writes exactly the requested number of fractional places and fails
with a `DecimalRenderingIssue` when the value cannot be written that way,
leaving rounding to the existing `round number` with its explicit mode. The word
"decimal" names base ten in `NumberBase.Decimal` and a decimal-point spelling
in `render decimal`; both are the ordinary meanings and the design uses no third.
Every rendered spelling parses back to the same value.

**7. Bytes gain inspection, construction and search; encodings come later.**
`Rava.Bytes` provides byte counts, indexed selection, slicing, construction from
a list of `Nat`, projection to a list, concatenation and exact byte search with
the rule of decision 2. `ByteRange` is a third coordinate record beside
`ScalarRange` and `GraphemeRange`, because Design 52 decision 3 keeps units in
distinct types. Hex, base64 and binary readers are later work and build on these operations. A `Bytes` value has no fixed ceiling beyond the managed heap
budget (a file grant may be larger than the String ceiling); every operation that
produces a `String` keeps the 1,048,576-byte String ceiling.

**8. Incremental decoding is an immutable value, strict; lossy decoding is a
separate whole-value operation.** `Utf8Decoder` carries the pending bytes of an
incomplete sequence, at most three in any decoder the operations return.
`decode utf8 chunk` takes a decoder and a chunk
and returns the decoded text with the next decoder; `end utf8 decoding` reports
pending bytes at end of input. No resource, no `State` and nothing to close: the
decoder is ordinary data that travels with a `repeat` state or a fold, and works
with any chunk producer, including Design 63 readers; its failures are therefore
named after the value, not a stream. `decode utf8 chunk` fails only with
`MalformedUtf8`, Core's case for invalid UTF-8, and `end utf8 decoding` only with
`Truncated`, so each has its own one-case family, `Utf8ChunkIssue` and
`Utf8EndIssue`, as decision 6 gives each parser its own. A malformed chunk
returns the text decoded before it, the byte index in the chunk of the first byte
not consumed (`at`), the number of the chunk's bytes that belong to the
malformed subpart and the number of the decoder's pending bytes that belong to
it, as Design 55 decision 2 requires of partial work; from those three counts a
caller keeping a whole-stream position computes where the subpart began and
ended, and can resume with a fresh decoder. `Utf8Decoder` is a public record, so
a program can build one by hand; its `pending` is validated before any size
check: more than three bytes, or bytes that are not a valid incomplete prefix, is
`MalformedUtf8` with `decoded` `""`, `at` 0, `invalid` 0 and `pending` equal to
the pending byte count, whatever the chunk's size. Only then does the size rule
apply: a chunk decodes to at most its own byte count plus the pending count, so
`decode utf8 chunk` faults on `String bytes` before any decoding when the pending
count plus the chunk's byte count exceeds 1,048,576; a caller that keeps every
chunk at or below 1,048,573 bytes never reaches that fault, whatever a valid
decoder holds, and `slice bytes` produces such chunks from a larger Bytes value.
`decode utf8 lossy` replaces each maximal invalid subpart with U+FFFD (Unicode 16
§3.9), the policy R012 reserves for "a separately named lossy operation". The
strict whole-value `decode utf8` and its `DecodeIssue` are unchanged.

**9. Text has two projections, both with a stated loss, and no display
operation.** `plain text` (Core) stays the string projection; it loses language,
annotations, provenance, span and section structure, and the difference between a
paragraph boundary and two literal line feeds. `paragraph strings` keeps
paragraph identity and loses the rest; `make paragraph text` is its inverse for
literal content, and joins Core's `make plain text` and `make text`. Neither
normalizes, folds or rewrites content, and no operation flattens a Text
implicitly (Design 52 decision 5). How a Text is shown on a terminal is the
presentation profile's decision.

**10. Kernel where the Rava form would be quadratic, would allocate managed
values the caller discards for an answer that needs less, or needs data or a
representation the language cannot reach; ordinary Rava otherwise.** The library
prefers ordinary definitions. Four operations are ordinary Rava in the bundled
sources: `contains substring` (one `find substring` call plus a match), `new utf8 decoder`,
`end utf8 decoding` and `make paragraph text` (a query over the items). The
other 35 are kernel operations, for one of four stated reasons: the Rava form
would be quadratic (split, replace, join, pad, paragraph projection: repeated
`concatenate`, `append` or scalar slicing); it would allocate managed values the
caller discards for an answer that needs less (`has prefix` and `has suffix`,
whose `O(p)` answer over `remove prefix` and `remove suffix` would allocate an
`O(b − p)` remainder per test, since Design 52 makes every public slice own its
bytes; `reverse graphemes`, whose ordinary form would allocate one managed String
per grapheme for a result of `b` bytes; and `equal ignoring case`, whose two-fold
form materializes two Strings for a `Bool` and, because full case folding expands
U+0130 from two bytes to three, would fault on `String bytes` for two valid 1 MiB
inputs, so the kernel folds scalar by scalar and compares without materializing
either side); it needs Unicode property data or the private Bytes/Text
representation (trim, prefix and suffix removal, every Bytes operation); or it
is arbitrary-precision conversion that would otherwise allocate one managed
integer per digit (parsing and rendering). The annex names the reason per
operation. The kernels call no crate beyond those Design 75 decision 4 records:
number conversion uses `num-bigint` 0.4.8 and `num-traits` 0.2.19, which the first String kernels already call and which
that decision adds to the bridge dependency manifest; lossy decoding uses `std::str::Utf8Chunks` from the pinned
Rust 1.96.0 toolchain; `White_Space` comes from `PropList.txt` through the
existing data generator. Design 61 admission is not exercised.

**11. Exhaustion stays a fault, computed before work, and work is counted per
byte.** Every String, Text and Bytes kernel of this design does work that is a
stated function of its input and result sizes, which the String ceiling and the
memory budgets bound. Under Design 75 decision 5, such a kernel has no per-call work maximum: the
earlier `String work` maximum no longer applies to it, and no `Bytes work` family
exists. This decision
defines the ticks those kernels count, which are their published cost and count
toward the execution-step budget when a host sets one, and the checks they make
before work.

Output size is known before any byte is copied for `repeat string`, `replace
all`, `join strings`, `pad start`, `pad end`, `render decimal` and `bytes`; an
operation whose result would exceed the String ceiling, the managed heap budget
or the `integer bit length` budget stops with the existing budget fault before
allocating, and its inputs are untouched. R011 fixes that a budget is not
a typed failure, so `repeat string(value: "ab", times: 1_000_000)` is an
execution fault, not an `Outcome`.

A kernel charges one byte tick per input byte on its first scan, per needle
byte and per output byte written. A later pass over input bytes already scanned
is not charged again, whether it only sums the output size or re-matches the
input while it copies; the copy is charged through its output bytes, and the
needle is charged once. A String kernel's byte ticks are therefore at most
`b + p + o`, and no kernel charges the bytes of more than three Strings, so
every String and Text kernel charges at most 3,145,728 byte ticks. `replace all`
reaches that bound when `in`, `matching` and `with` are each 1,048,576 bytes:
its match pass charges `b + p`, its copy pass `o`.

Node ticks are the charges `Runtime::tick` makes while a kernel reads and builds
managed values, as the shared tick table gives them: 3 per List node read and 1
for the empty end, 5 per List node built and 1 for the empty list, `n + 2` per
record of `n` fields, 1 per variant, 1 per String, 4 per `Nat` or `Index` (an
`Int` and its one-field record) and 1 per projected field outside a List read.
A kernel's cost is its byte ticks plus its node ticks. A call's bulk values
cost at most 2.5 node ticks per live value: a List of Strings built costs 6
ticks for every three values, a List of `Nat` 9 for every four, and a List read
3 for every two. `replace all` at its worst case counts 3,145,728 byte ticks and
1 node tick for its result. Every String, Text and Bytes operation of this design
therefore completes on any input and result within the String ceiling
(`RAVA_MAX_STRING_BYTES`, 1,048,576 by default) and the memory budgets. The earlier
1,048,576-tick `String work` maximum made `replace all` over a 600 KiB input with
a 600 KiB result, and `scalar count` of a String of exactly the ceiling, fault
below the documented ceiling; decision 5 of Design 75 removes that maximum for
the earlier kernels as well. Every kernel polls task cancellation
every 65,536 ticks. The two decoders produce a String, so they fault on `String
bytes` before any pass when their input cannot fit the String ceiling. The annex
states the counted passes per operation.

Numbers keep the existing `integer bit length` budget of 1,048,576 bits: before
conversion, `parse integer` and `parse natural` fault when ⌈d × log2 10⌉ bits
(decimal) or 4d bits (hexadecimal) exceed it, and `parse number` faults when
⌈(d + e) × log2 10⌉ exceeds it, where d counts mantissa digits (both sides of the
point, or numerator and denominator) and e is the exponent's magnitude. An
exponent whose magnitude has more than six significant digits (at least
1,000,000, above 315,652, the largest magnitude whose value alone fits 1,048,576
bits) faults on `integer bit length` from its digit count, without being read;
otherwise e is read into a native integer and the estimate is computed natively,
so no scratch grows with the input before the check.

**12. No new syntax.** Every operation is a labelled call. There is no Bytes
literal: `bytes(from:)` and `encode utf8` construct bytes, and a later hex form will be a call as well.

**13. Case-insensitive search of plain text uses full case folding and reports
original positions.** This is a library decision shared with pattern matching: patterns fold simply; plain-text operations fold
fully, as `fold string case` and `equal ignoring case` already do (Design 52).
`find ignoring case(in:, matching:, starting:)` finds the leftmost range
`[s, e)` of the original text, `s` at or after `starting`, whose full case
folding equals the full case folding of `matching`. `s` and `e` are always
scalar boundaries of the original text: a candidate whose folded start or end
falls inside the folding of one original scalar is skipped. So `strasse` finds
`Straße` at `[0, 6)`, and `stras` finds nothing in `Straße`, because its folded
end falls between the two `s` of `ß`. An empty `matching` is found at
`starting`, as `find substring` finds it. The result has `find substring`'s
shape, `Outcome of (Option of ScalarRange) because StringSearchIssue`, and
`starting` beyond the end is `SearchStartOutsideString`, as there. No
normalization is applied: callers normalize both texts first when spellings may
differ in composition, as for `equal ignoring case`. It is a kernel: the folding
is carried with a map from folded positions back to original scalars.

## Shape

Labels follow Design 75 decision 7. Two uses are specific to this design:
`value:` names the value repeated or padded (`repeat string`, `pad start`, `pad
end`), and `to:` in `pad start` and `pad end` is the target grapheme count.
`separator:` names the same value in `split string`, `split string once` and
`join strings`; `at:` keeps its existing meaning of an `Index`.

### Rava.String additions

Existing declarations are unchanged. New types:

```rava
public type NumberBase is either
  Decimal
  or Hexadecimal

public type UnexpectedScalar has
  at of Index

public type NeedleIssue is either
  EmptyNeedle

public type IntegerParseIssue is either
  Unexpected with UnexpectedScalar

public type NaturalParseIssue is either
  Unexpected with UnexpectedScalar
  or Negative

public type NumberParseIssue is either
  Unexpected with UnexpectedScalar
  or ZeroDenominator

public type PlacesNeeded has
  needed of Nat

public type DecimalRenderingIssue is either
  NonTerminating
  or MorePlacesNeeded with PlacesNeeded
```

`UnexpectedScalar.at` is the scalar index of the first scalar that cannot
continue the grammar, or the scalar count when the input ends early, so `""`
gives `Unexpected` with `at` 0. `Negative` belongs to `parse natural` alone, for
a value below zero (`-0` is zero); `ZeroDenominator` to `parse number` alone.

| Operation | Result | Kind |
| --- | --- | --- |
| `split string(of: String, separator: String)` | `List of String` | kernel |
| `split string once(of: String, separator: String)` | `Option of (Pair of String and String)` | kernel |
| `split lines(of: String)` | `List of String` | kernel |
| `trim whitespace(from: String)` | `String` | kernel |
| `trim leading whitespace(from: String)` | `String` | kernel |
| `trim trailing whitespace(from: String)` | `String` | kernel |
| `remove prefix(from: String, prefix: String)` | `Option of String` | kernel |
| `remove suffix(from: String, suffix: String)` | `Option of String` | kernel |
| `has prefix(in: String, prefix: String)` | `Bool` | kernel |
| `has suffix(in: String, suffix: String)` | `Bool` | kernel |
| `contains substring(in: String, matching: String)` | `Bool` | Rava |
| `replace all(in: String, matching: String, with: String)` | `String` | kernel |
| `replace first(in: String, matching: String, with: String)` | `String` | kernel |
| `join strings(in: List of String, separator: String)` | `String` | kernel |
| `repeat string(value: String, times: Nat)` | `String` | kernel |
| `pad start(value: String, to: Nat, filler: String)` | `String` | kernel |
| `pad end(value: String, to: Nat, filler: String)` | `String` | kernel |
| `reverse graphemes(of: String)` | `String` | kernel |
| `equal ignoring case(left: String, right: String)` | `Bool` | kernel |
| `find ignoring case(in: String, matching: String, starting: Index)` | `Outcome of (Option of ScalarRange) because StringSearchIssue` | kernel |
| `checked split string(of: String, separator: String)` | `Outcome of (List of String) because NeedleIssue` | Rava |
| `checked replace all(in: String, matching: String, with: String)` | `Outcome of String because NeedleIssue` | Rava |
| `parse integer(from: String)` | `Outcome of Int because IntegerParseIssue` | kernel |
| `parse natural(from: String)` | `Outcome of Nat because NaturalParseIssue` | kernel |
| `parse number(from: String)` | `Outcome of Number because NumberParseIssue` | kernel |
| `render integer(value: Int, base: NumberBase)` | `String` | kernel |
| `render natural(value: Nat, base: NumberBase)` | `String` | kernel |
| `render fraction(value: Number)` | `String` | kernel |
| `render decimal(value: Number, places: Nat)` | `Outcome of String because DecimalRenderingIssue` | kernel |

The spelling grammar shared by parsing and rendering, which is normative:

```text
sign      := "+" | "-"
decimal   := DIGIT ("_"? DIGIT)*            DIGIT is U+0030–U+0039
hex       := HEX ("_"? HEX)*                HEX is 0–9, a–f, A–F
exponent  := ("e" | "E") sign? DIGIT+
integer   := sign? ( "0x" hex | decimal )
number    := sign? ( decimal "/" decimal
                   | decimal ("." decimal)? exponent? )
```

`parse integer` and `parse natural` accept `integer`. `parse number` accepts
`integer` without the `0x` form, and accepts an exponent after an integer
mantissa (`1e3`, `1e+3`) as well as after a fraction (`1.5e3`); the source lexer
accepts only the latter. Rendering never writes a sign of `+`, a grouping
underscore or an exponent; `render integer` writes `-0xff` for −255 in
`Hexadecimal`, `render fraction` writes `1/10`, `-3/4` and `5`, and
`render decimal(value: 1.5, places: 2)` writes `1.50`. Whitespace is never
accepted; a caller trims first.

### Rava.Bytes

```rava
domain Rava.Bytes

public type ByteRange has
  start of Index
  and until of Index

public type ReversedByteRange has
  start of Index
  and until of Index

public type OutsideByteRange has
  start of Index
  and until of Index
  and length of Nat

public type ByteRangeIssue is either
  ReversedRange with ReversedByteRange
  or OutsideBytes with OutsideByteRange

public type OutsideByteSearch has
  start of Index
  and length of Nat

public type ByteSearchIssue is either
  SearchStartOutsideBytes with OutsideByteSearch

public type InvalidByteValue has
  at of Index
  and value of Nat

public type ByteValueIssue is either
  OutOfRange with InvalidByteValue

public type Utf8Decoder has
  pending of Bytes

public type DecodedChunk has
  decoded of String
  and decoder of Utf8Decoder

public type MalformedUtf8Chunk has
  decoded of String
  and at of Index
  and invalid of Nat
  and pending of Nat

public type Utf8ChunkIssue is either
  MalformedUtf8 with MalformedUtf8Chunk

public type TruncatedUtf8 has
  pending of Nat

public type Utf8EndIssue is either
  Truncated with TruncatedUtf8
```

`Utf8Decoder` is a public record because callers name it in their own
declarations (the `Progress` record in the third example) and the compiler
rejects a private type named outside its module. A program constructs decoders
with `new utf8 decoder`; a hand-built decoder whose `pending` is not a valid
incomplete prefix of at most three bytes decodes as `MalformedUtf8` with an empty
`decoded`, `at` 0, `invalid` 0 and `pending` equal to its pending byte count,
and that validation precedes the size check of decision 8, so a 2 MiB
`pending` with an empty chunk is `MalformedUtf8`, not a fault.
`InvalidByteValue.value` is the one reason field that carries an input
element; it is a number, safe as default evidence, and lets a caller report
the element without indexing the list again.

| Operation | Result | Kind |
| --- | --- | --- |
| `byte count(of: Bytes)` | `Nat` | kernel |
| `byte at(in: Bytes, at: Index)` | `Option of Nat` | kernel |
| `slice bytes(from: Bytes, range: ByteRange)` | `Outcome of Bytes because ByteRangeIssue` | kernel |
| `bytes(from: List of Nat)` | `Outcome of Bytes because ByteValueIssue` | kernel |
| `byte list(of: Bytes)` | `List of Nat` | kernel |
| `concatenate bytes(left: Bytes, right: Bytes)` | `Bytes` | kernel |
| `find bytes(in: Bytes, matching: Bytes, starting: Index)` | `Outcome of (Option of ByteRange) because ByteSearchIssue` | kernel |
| `decode utf8 lossy(from: Bytes)` | `String` | kernel |
| `new utf8 decoder()` | `Utf8Decoder` | Rava |
| `decode utf8 chunk(from: Bytes, using: Utf8Decoder)` | `Outcome of DecodedChunk because Utf8ChunkIssue` | kernel |
| `end utf8 decoding(using: Utf8Decoder)` | `Outcome of Unit because Utf8EndIssue` | Rava |

`bytes(from:)` is named for the carrier it builds, as a vector constructor `vector(from:)` would be. In `MalformedUtf8Chunk`, `decoded` is the text decoded from
the pending bytes and this chunk before the malformed sequence, `at` is the byte
index in this chunk of the first byte not consumed into `decoded` (0 when the
malformed sequence began in the pending bytes), `invalid` is the number of bytes
of this chunk that belong to the malformed maximal subpart, and `pending` is the
number of the decoder's pending bytes that belong to it. With pending `E2` and
chunk `41`, the subpart is `E2` alone: `at` 0, `invalid` 0, `pending` 1. With
pending `E2` and chunk `82 41`, the subpart `E2 82` crosses the boundary: `at` 0,
`invalid` 1, `pending` 1. Decoding resumes with a fresh decoder at `at` plus
`invalid`; a whole-stream byte position of the subpart's start is the position
of this chunk plus `at` minus `pending`.

### Rava.Text

```rava
domain Rava.Text
```

| Operation | Result | Kind |
| --- | --- | --- |
| `paragraph strings(of: Text)` | `List of String` | kernel |
| `make paragraph text(from: List of String, language: String)` | `Outcome of Text because TextIssue` | Rava |

`paragraph strings` visits content in order: a `Paragraph` becomes one String
(`Literal` contributes its text, `LineBreak` one LF, `Span` its children in
order), a `Section` contributes its paragraphs and nothing else, and an empty
paragraph contributes `""`. For every Text, `plain text(from: t)` equals
`join strings(in: paragraph strings(of: t), separator: "\n\n")`. `make paragraph
text` takes the list a Text is made from under `from:`, as Core's `make plain
text(from:)` takes its String. It builds one `Paragraph` holding one `Literal`
per item, with empty annotations and provenance, and validates `language`
through `make text`; its only reachable failure is `TextIssue.InvalidLanguage`.
For every list `items`, `paragraph strings` of `make paragraph text(from: items,
language: "und")` is `items` again.

### Limits

| Limit | Value |
| --- | --- |
| String input or result | 1,048,576 UTF-8 bytes (existing ceiling); output size is checked before growth |
| Bytes value | managed heap budget only (67,108,864 bytes by default); each byte is charged once, plus the existing 208-byte record and buffer charge |
| Chunk for `decode utf8 chunk` | after pending validation, pending count plus chunk byte count at most 1,048,576, checked before decoding; chunks of at most 1,048,573 bytes always pass with a valid decoder |
| List results | every piece is a managed String (the existing charge model); `byte list` charges one managed Nat per byte |
| Numeric values | existing `integer bit length` budget of 1,048,576 bits; `parse integer` and `parse natural` estimate ⌈d × log2 10⌉ bits (4d for hexadecimal) and `parse number` ⌈(d + e) × log2 10⌉ bits from the digit counts and the exponent magnitude before converting; an exponent of more than six digits faults from its digit count alone |
| `times`, `to`, `places` | arbitrary `Nat`; the resulting output size is compared with the String ceiling before work; for `pad start` and `pad end` an empty filler or a value already at `to` returns before any size is computed |
| Decoder pending bytes | at most 3 in a decoder the operations return; a hand-built decoder with more is `MalformedUtf8` before any size check |
| Text traversal | existing depth 128, 16,384 nodes, 1 MiB content and 1 MiB projected output |
| Work, String, Text and Bytes kernels | No per-call maximum (Design 75 decision 5). Cost in ticks: byte ticks at most `b + p + o`, at most 3,145,728, plus node ticks, the `Runtime::tick` charges of decision 11; they count toward the execution-step budget when a host sets `RAVA_MAX_STEPS`. The decoders first fault on `String bytes` when their input cannot fit the String ceiling |

## Examples

The five programs below are the package in
[`examples/text-tools`](../../examples/text-tools/rava.toml); each prints its
stated output on both engines.

**Success and declared failure — settings from lines.** Expected output: `998`.

```rava
domain Example1
import Rava.String as Strings

type Setting has
  name of String
  and value of Int

type SettingIssue is either
  MissingSeparator
  or InvalidValue with Strings.IntegerParseIssue

def parse setting(item line of String) ret Outcome of Setting because SettingIssue =
  when call Strings.split string once(of: line, separator: "=")
    is absent then
      return imperfect with MissingSeparator
    is present with parts then
      let name be call Strings.trim whitespace(from: parts.left)
      let spelling be call Strings.trim whitespace(from: parts.right)
      when call Strings.parse integer(from: spelling)
        is perfect with value then
          return perfect with Setting { name: name, value: value }
        is imperfect with issue then
          return imperfect with InvalidValue with issue

def main() ret String =
  let source be "retries = 3\r\nlimit = 1_000\ntimeout = -5\n"
  let lines be call Strings.split lines(of: source)
  let parsed be call map outcomes(in: lines, using: function parse setting)
  when call collect perfect(in: parsed)
    is perfect with settings then
      let total be from settings as setting
        then calculate sum of setting's value
      return call Strings.render integer(value: total, base: Strings.NumberBase.Decimal)
    is imperfect with issues then
      return "invalid configuration"
```

The CR LF line, the grouped `1_000` and the trailing terminator are handled by
decisions 4 and 6; a line such as `limit = 1 000` would make the whole result
`"invalid configuration"` through `InvalidValue` with `Unexpected` at scalar
index 1 of the trimmed spelling.

**Absence — prefixes and bytes.** Expected output:
`ravalang.org...., no scheme, 0xa9, absent`: the host after the scheme is
padded to sixteen graphemes, and `é` has no third byte.

```rava
domain Example2
import Rava.String as Strings
import Rava.Bytes as Bytes

def scheme(of url of String) ret String =
  when call Strings.remove prefix(from: url, prefix: "https://")
    is present with rest then
      return call Strings.pad end(value: rest, to: 16, filler: ".")
    is absent then
      return "no scheme"

def hex byte(in payload of Bytes, at offset of Nat) ret String =
  when call Bytes.byte at(in: payload, at: call index(value: offset))
    is present with byte then
      return call Strings.render natural(value: byte, base: Strings.NumberBase.Hexadecimal)
    is absent then
      return "absent"

def main() ret String =
  let payload be call encode utf8(from: "é")
  let parts be [call scheme(of: "https://ravalang.org"), call scheme(of: "ravalang.org"), call hex byte(in: payload, at: 1), call hex byte(in: payload, at: 2)]
  return call Strings.join strings(in: parts, separator: ", ")
```

**Declared failure with partial work — decoding chunks.** Expected output:
`café <malformed>`: the accent split across the two chunks decodes, the space
decodes, and the byte 255 stops the second chunk with `decoded` = `"é "`,
`at` = 2, `invalid` = 1 and `pending` = 0. The caller's own failure,
`DecodeStop`, carries the text accumulated up to the stop, so the partial work
survives the failure as Design 55 decision 2 asks; its `DecodeIssue` joins the
two one-case families of the two operations, and each `when` over them has
exactly the arms the operation can produce.

```rava
domain Example3
import Rava.Bytes as Bytes

type Progress has
  decoder of Bytes.Utf8Decoder
  and decoded of String

type DecodeIssue is either
  MalformedInput with Bytes.MalformedUtf8Chunk
  or TruncatedInput with Bytes.TruncatedUtf8

type DecodeStop has
  decoded of String
  and issue of DecodeIssue

def decode chunks(items of List of Bytes) ret Outcome of String because DecodeStop =
  let finished be repeat with state be (items, Progress { decoder: call Bytes.new utf8 decoder(), decoded: "" })
    when state
      is (remaining, progress) then
        when remaining
          is empty then
            finish with progress
          has first as chunk and rest as tail then
            when call Bytes.decode utf8 chunk(from: chunk, using: progress's decoder)
              is perfect with piece then
                next with (tail, Progress { decoder: piece's decoder, decoded: call concatenate(left: progress's decoded, right: piece's decoded) })
              is imperfect with issue then
                when issue
                  is Bytes.Utf8ChunkIssue.MalformedUtf8 with detail then
                    return imperfect with DecodeStop { decoded: call concatenate(left: progress's decoded, right: detail's decoded), issue: MalformedInput with detail }
  when call Bytes.end utf8 decoding(using: finished's decoder)
    is perfect with done then
      return perfect with finished's decoded
    is imperfect with issue then
      when issue
        is Bytes.Utf8EndIssue.Truncated with detail then
          return imperfect with DecodeStop { decoded: finished's decoded, issue: TruncatedInput with detail }

def main() ret String =
  let first be call Bytes.bytes(from: [99, 97, 102, 195])
  let second be call Bytes.bytes(from: [169, 32, 255, 33])
  when call collect perfect(in: [first, second])
    is imperfect with issues then
      return "a byte was outside 0 to 255"
    is perfect with chunks then
      when call decode chunks(items: chunks)
        is perfect with decoded then
          return decoded
        is imperfect with stop then
          when stop's issue
            is MalformedInput with detail then
              return call concatenate(left: stop's decoded, right: "<malformed>")
            is TruncatedInput with detail then
              return call concatenate(left: stop's decoded, right: "truncated")
```

With `[169, 32, 33]` as the second chunk the output is `café !`; with
`[169, 32, 226]` it is `café truncated`, because `end utf8 decoding` finds one
pending byte after `café ` was decoded.

**Text projection and decimal spelling.** Expected output:
`2: First point.` followed by two line feeds, `Second point.: 1.50 and 2/3`.

```rava
domain Example4
import Rava.Text as Texts
import Rava.String as Strings

def spell(amount of Number) ret String =
  when call Strings.render decimal(value: amount, places: 2)
    is perfect with spelling then
      return spelling
    is imperfect with issue then
      when issue
        is Strings.DecimalRenderingIssue.NonTerminating then
          return call Strings.render fraction(value: amount)
        is Strings.DecimalRenderingIssue.MorePlacesNeeded with detail then
          return call Strings.render fraction(value: amount)

def two thirds() ret Number =
  when 2.0 / 3.0
    is perfect with value then
      return value
    is imperfect with issue then
      return 0.0

def main() ret String =
  let lines be call Strings.split lines(of: "First point.\nSecond point.\n")
  when call Texts.make paragraph text(from: lines, language: "en")
    is imperfect with issue then
      return "invalid language tag"
    is perfect with document then
      let count be call size(of: call Texts.paragraph strings(of: document))
      let amounts be call Strings.join strings(in: [call spell(amount: 1.5), call spell(amount: call two thirds())], separator: " and ")
      return call Strings.join strings(in: [call Strings.render natural(value: count, base: Strings.NumberBase.Decimal), call plain text(from: document), amounts], separator: ": ")
```

A caller that wants `0.67` rather than `2/3` rounds first:
`call round number(value: amount, places: 2, mode: RoundingMode.NearestTiesEven)`
and then renders the rounded value, which is a terminating decimal by
construction.

## Deliberately not in this cut

- **Regular expressions, scalar-predicate splitting and scanning combinators.**
  Splitting by a predicate needs a function-taking kernel operation or a
  pattern language; both belong to the pattern design, which builds on the
  matching rule and coordinates fixed here.
- **Hex, base64 and binary readers and writers.** A later design owns textual
  byte encodings and endian/width readers; `Rava.Bytes` gives it the
  construction, slicing and search it needs.
- **Locale spellings, collation and title casing.** Thousands separators,
  decimal commas, other digit scripts and locale ordering are locale work with
  an explicit locale and data version (Design 52 decision 5).
- **Display width.** A padded field is a grapheme count; columns belong to
  the presentation profile.
- **A Bytes literal, a `Char` type and byte mutation.** Design 52 excludes the
  last two from the foundation; a literal is syntax and this cut needs none.
- **Streaming over readers.** `decode utf8 chunk` composes with any chunk
  producer; a reader-driven text stream is a Design 63 resource contract.
- **Number words and approximate (`Float64`) spellings.** Approximate
  spellings are a later cut in `Rava.String`, beside the spelling grammar,
  `NumberBase` and the parse/render family they extend, once the Float64 profile
  and its error bounds are fixed, with `exact number` as their exact input.
  Number words are locale work.
- **A `Failure<E,C>` context for parse failures.** The reason families here
  carry their own coordinates; callers that need a source line add context
  through Design 55's `Failure` record.
- **A Nat-to-Int widening operation.** Core's `as integer` is
  [Design 117](117-nat-arithmetic-and-nested-patterns.md); `render natural` lets
  counts be rendered without it.

## Changes to earlier records

1. **STANDARD-LIBRARY.md, the search rule (decision 2).** The rule of
   `find substring` becomes the rule of every substring operation, and gains
   empty-match progression: after an empty match the scan advances one scalar,
   so an empty needle matches at every scalar boundary, both ends included, in
   splitting, replacement, prefix, suffix and containment. Pattern operations
   inherit it.
2. **STANDARD-LIBRARY.md limits paragraph, the `String work` maximum
   (decision 11).** The maximum is removed for every String, Text and Bytes
   kernel, the earlier ones included, by Design 75 decision 5 and its change 4.
   This design's kernels are one reason for it: `replace all` at the ceiling
   counts 3,145,728 byte ticks, and the earlier `scalar count` could not count a
   String of exactly the ceiling.
3. **Design 52 decision 2, the Unicode data manifest (decision 3).**
   `PropList.txt` of Unicode 16.0.0 joins the pinned inputs of
   `stdlib/unicode/inputs.json` as a deliberate download of 144,253 bytes, with
   the URL and SHA-256 given under Consequences. The data-manifest digest
   changes, and with it the bridge digest. The file in `stdlib/unicode/16.0.0/`
   matches the recorded size and SHA-256.

## Consequences

| Location | Change |
| --- | --- |
| `docs/spec/v0.1/STANDARD-LIBRARY.md` | New sections for the 26 `Rava.String` additions, `Rava.Bytes` and `Rava.Text`, with the spelling grammar, matching rule, whitespace set, line terminators and limits above; the search rule changes as listed under Changes to earlier records. |
| `docs/spec/v0.1/LIBRARY.md` | No change of its own: the module list is Design 75's change 5; `decode utf8`, `encode utf8` and the Text operations in §6 and §8 are unchanged. |
| `docs/spec/v0.1/SPECIFICATION.md` | No rule changes. R012's "separately named lossy operation" is `decode utf8 lossy`. |
| `stdlib/Rava/String.rava`, new `stdlib/Rava/Bytes.rava` and `stdlib/Rava/Text.rava` | Public types and wrappers; the four ordinary definitions carry real bodies. |
| `stdlib/modules.json` | Two new entries, `Rava.Bytes` and `Rava.Text`, with no dependencies (Design 75 decision 9). |
| `stdlib/bridge-signatures.json` | Schema-2 entries: `Rava.String` at 200–225, `Rava.Bytes` at 226–234 and `Rava.Text` at 235, plus the record and variant types of §Shape as `types` entries of their modules. |
| `stdlib/bridge-dependencies.json` | No rows of its own: `num-bigint` 0.4.8 and `num-traits` 0.2.19 are added by Design 75 decision 4. |
| `stdlib/unicode/inputs.json`, `stdlib/unicode/16.0.0/PropList.txt`, `tools/generate_string_unicode.py` | New input row `{"path": "stdlib/unicode/16.0.0/PropList.txt", "url": "https://www.unicode.org/Public/16.0.0/ucd/PropList.txt", "bytes": 144253, "sha256": "53d614508e2a0b2305a8aa21cd60d993de9326cdf65993660dfcce4503548583"}`, a deliberate download of 144,253 bytes (file header `PropList-16.0.0.txt`, dated 2024-05-31); the generator writes the 25-scalar `White_Space` table into `string_data.rs`. The data-manifest digest changes. |
| `crates/rava-core/src/strings.rs`, `collections.rs` | Operation table entries for the 35 codes; `check` gains the primitive carriers `Bool` (for `has prefix`, `has suffix` and `equal ignoring case`; `strings.rs::check` knows only `String`, `Int`, `Nat`, `Index` and the three generic carriers today), `Bytes` (the Core record identified through its `Bytes` display name, as `byte_data` is), `Text`, `Number` and `Pair<A,B>` (the role-3 record with `left` and `right`, for `split string once`) beside the new `Rava.String.*` and `Rava.Bytes.*` nominal carriers; `CollectionOp` cases for the three blocks. |
| `crates/rava-runtime/src/string.rs`, `string_unicode.rs`, new `bytes.rs`, `text.rs` | Kernels with the ticks of decision 11 and the costs of the annex, charged to the family counters of Design 75 decision 5; Bytes kernels read `byte_buffers` and publish complete buffers; the Text walk gains the paragraph projection. |
| `crates/rava-reference`, `crates/rava-codegen` | Dispatch of the 35 codes. |
| `crates/rava-stdlib`, `tools/check_stdlib.py` | Payload includes the new sources and `PropList.txt`; catalog and bridge identities regenerate. |
| `rava.lock` files with `[standard]` admission (schema 2) | Bundle and bridge identities change; existing locks report `E_LOCK_STALE` until `rava lock`. Markdown profile identities are unchanged; schema-1 locks are untouched. |
| `tools/diagnostics/catalog.json` | No change: no new diagnostic codes or families, and the catalog's entries hold no budget resource or maximum. The resources these kernels can raise are `String bytes`, `String scratch bytes`, `execution step`, `managed value bytes`, `Bytes storage`, `integer bit length`, `integer multiplication work bits` and `rational intermediate work bits`; the Explanation renderer reads a maximum from the fault. |
| `examples/text-tools/` | The four example programs and the workaround as a package with `[standard] modules = ["Rava.String", "Rava.Bytes", "Rava.Text"]`. |
| Tests | `crates/rava-runtime/tests/standard_string.rs` extended; new `standard_bytes.rs` and `standard_text.rs`; `crates/rava-compiler/tests/standard_library.rs` admission and intrinsic-refusal cases; reference/native parity fixtures under `tools/verification`. |

## Tests

Each test names the decision it checks. Every semantic case runs through the
reference runner and a native executable and compares complete values; every
cost case records visits, allocations and peak managed bytes for doubling sizes.
Admission, codes, schema, budgets and label checks shared with the other bundled
modules are Design 75's tests 1–8.

1. **Modules (1).** Each module admits alone and together; `_rava_bytes_byte_count`
   and `_rava_text_paragraph_strings` spelled in project code, in a copied
   `Rava.Bytes` or `Rava.Text` source and as a function value are refused; a
   project domain `Rava.Bytes` without admission resolves to the project source;
   standalone import of all three works without a manifest.
2. **Matching rule (2).** For each of `split string`, `split string once`,
   `replace all`, `replace first`, `remove prefix`, `remove suffix`, `has
   prefix`, `has suffix`, `contains substring` and `find bytes`: empty needle,
   empty input, needle equal to input, overlapping candidates (`aaa` with `aa`),
   a needle inside a grapheme (`e` + U+0301 with `\u{301}`), decomposed against
   composed spellings (no match), and NUL inside both. `join strings` of the
   pieces of `split string` with the same `separator` reproduces the input
   exactly. The same empty needle gives the same result whether it is written
   in the source or received at run time. `checked split string` and `checked
   replace all` return `imperfect with EmptyNeedle` for an empty needle and
   otherwise exactly the unchecked result, for every case above.
3. **Whitespace (3).** Each of the 25 `White_Space` scalars alone and at both
   ends is trimmed; U+200B, U+FEFF and U+180E are kept; an all-whitespace
   input trims to `""`; leading and trailing forms trim only their side. The
   generated table equals the `White_Space` lines of the pinned `PropList.txt`.
4. **Lines (4).** `"a\r\n\nb"` (three lines), `"a\r"` (one line), `"\n"`
   (one empty line), `""` (no lines), `"a\n\n"` (two lines, `"a"` and `""`:
   only the piece after the final terminator is omitted), `"a\r\nb"` (two
   lines, the pair is one terminator), and NEL/LS/PS/VT/FF kept inside a line.
5. **Graphemes (5).** Padding and reversing keep flags, ZWJ sequences, Indic
   conjuncts and CR LF intact; `pad start(value: "", to: 3, filler: "ab")` is
   `"aba"`; an empty filler leaves the value; a value at or above `to` is
   unchanged; reversing an input twice reproduces it.
6. **Spellings (6).** The table of accepted and rejected spellings: `+5`, `-0`,
   `1_000`, `0xFF`, `0xff`, `1e3` and `1e+3` (1000, accepted although the
   source lexer rejects them), `1.5e3`, `1.5e-2`, `1_0e5` (1,000,000), `2/4`
   (reduced), `1/0` (`ZeroDenominator`), `.5`, `12.`, `1__0`, `_1`, `1_`,
   `1e1_0` (`Unexpected` at scalar index 3), `" 5"`, `"٥"`, `""` (`Unexpected`
   at 0), `0x` in `parse number`, a 5,000-digit integer (accepted; the source
   lexer stops at 4,096 characters), and `-3` in `parse natural` (`Negative`),
   each with its exact `at`; each family's cases are exactly those its parser
   produces, so a `when` over `IntegerParseIssue` has one arm. Rendering: every
   value rendered by `render integer`, `render natural`, `render fraction` and
   `render decimal` parses back to itself; `render decimal` of `1/8` with 2
   places is `MorePlacesNeeded` with `needed` 3, of `1/3` is `NonTerminating`,
   of `-1/2` with 0 places is `MorePlacesNeeded`, of `12` with 2 places is
   `12.00`; `round number` then `render decimal` never fails for a terminating
   mode.
7. **Bytes (7).** Counts, selection at and past the end, reversed and outside
   ranges with their payload coordinates, `bytes(from:)` with 255, 256 and a
   huge `Nat` (`OutOfRange` with its index), `byte list` round trip,
   concatenation with empty operands, and a 2 MiB Bytes value: `byte count`,
   `slice bytes` and `find bytes` succeed with no work fault, and `decode utf8
   lossy` faults on `String bytes` before traversal.
8. **Decoding (8).** A four-byte scalar split at every one of its three
   internal boundaries across two chunks; pending `E2` with chunk `41`
   (`at` 0, `invalid` 0, `pending` 1); pending `E2` with chunk `82 41`
   (`at` 0, `invalid` 1, `pending` 1); pending `F0 9F` with chunk `41`
   (`at` 0, `invalid` 0, `pending` 2); a malformed sequence starting inside
   a chunk (`at`, `invalid`, `pending` 0 and `decoded` exact); resumption
   from `at` plus `invalid` reproduces `decode utf8 lossy` minus its U+FFFD;
   an overlong sequence, a surrogate encoding and a code point above U+10FFFF
   are malformed in both strict and lossy forms with maximal-subpart
   replacement; a hand-built decoder with invalid pending bytes reports its
   `pending` count, a hand-built decoder with a 2 MiB `pending` and an empty
   chunk is `MalformedUtf8` with `pending` 2,097,152 and not a fault, and a
   valid decoder with pending bytes and an empty chunk returns `decoded` `""` and
   an equal decoder; `end utf8 decoding` with 0, 1, 2 and 3 pending bytes; a
   1,048,577-byte chunk faults on `String bytes` before decoding, a
   1,048,576-byte chunk decodes with an empty decoder and faults with one
   pending byte, and a 1,048,573-byte chunk decodes with three pending bytes;
   concatenating chunk texts equals strict `decode utf8` of the concatenated
   bytes whenever the latter succeeds.
9. **Text (9).** The `plain text` equality with `join strings` of `paragraph
   strings` for nested sections, spans, line breaks, empty paragraphs and empty
   sections; the `make paragraph text` round trip including items that contain
   `"\n\n"`; an invalid language tag is `InvalidLanguage`; a Text with 16,385
   nodes faults without partial output.
10. **Kernel and Rava parity (10).** The four ordinary definitions (`contains
    substring`, `new utf8 decoder`, `end utf8 decoding` and `make paragraph
    text`) produce the same results as an independent kernel oracle on the
    corpus of tests 2, 8 and 9; `has prefix` and `has suffix` record no
    allocation beyond the `Bool` on a 1 MiB input; `equal ignoring case` agrees
    with the equality of two `fold string case` results on the CaseFolding.txt
    conformance corpus (statuses C and F), including `ß` against `SS` and
    `Straße` against `STRASSE`, and answers `true` for two 1 MiB inputs of
    U+0130 whose folds would each exceed the String ceiling, with no String
    allocation; the bundled sources contain no empty placeholder bodies (Design
    56 §4).
11. **Exhaustion before work (11).** `repeat string` with `times` 2^70, `replace
    all` whose expansion crosses the ceiling, `pad start` with `to` 2^40 and
    `filler: " "`, `render decimal` with `places` 2^30, `parse integer` of
    400,000 digits, `parse number` of `1e400000` and of `1e1000000` (all three
    `integer bit length`, with no allocation; the last from the exponent's
    digit count alone) and `bytes(from:)` beyond the heap budget each stop
    with the named budget fault, leave their inputs unchanged and allocate no
    result; `pad start` with `to` 2^40 and an empty filler returns the value.
    At the ceiling, `replace all` over a 1,048,576-byte input with a needle
    that does not occur and `join strings` whose result is exactly 1,048,576
    bytes succeed with no work fault; `replace all` with `in` equal to
    `matching` at 1,048,576 bytes and `with` of 1,048,576 bytes succeeds with
    exactly `b + p + o` = 3,145,728 byte ticks plus its node ticks; `scalar
    count` and `grapheme count` of a 1,048,576-byte String return 1,048,576;
    `decode utf8 lossy` over 1,048,576 valid bytes succeeds; with
    `RAVA_MAX_STEPS` set below a kernel's ticks, the call faults on `execution
    step` with its inputs intact; with `RAVA_MAX_STRING_BYTES` set to 2 MiB,
    `join strings` builds a 2 MiB String.
12. **Adversarial cost (2, 5, 6, 10).** Doubling families for ASCII, four-byte
    scalars, one 100,000-scalar grapheme cluster, `aaaa…` searched for `aaab`,
    a separator that is a prefix of itself repeated, a 1 MiB input split at
    every scalar (k = 1,048,576 pieces, which must fault on the value budget
    rather than complete slowly), decimal parsing at 10^3, 10^4 and 10^5 digits,
    and hexadecimal parsing at the same sizes. One-pass operations stay linear
    in input plus output; the campaign fixes timing ceilings per target before
    measurement.
13. **Case-insensitive search (13).** `find ignoring case` finds `Straße` for
    `strasse` and `STRASSE` at `[0, 6)`; finds nothing for `stras` in `Straße`
    (the folded end falls inside `ß`); finds `ß` for `SS` and `ss`; finds `ǰ`
    (U+01F0, folding to two scalars) only as a whole; respects `starting`, and
    reports `SearchStartOutsideString` beyond the end; agrees with `equal
    ignoring case` on every whole-string match of the Unicode 16
    `CaseFolding.txt` corpus; finds an empty `matching` at `starting`.
14. **The examples.** The four programs and the workaround in `examples/text-tools`
    compile in a package with all three modules admitted, and print the stated
    outputs on both engines and both qualified targets.
