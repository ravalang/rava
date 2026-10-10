# Design 52 — String operation contracts

**Status:** Part of [Design 52](../52-text-and-unicode-contracts.md), implemented in
Rava 0.0.2. Signatures below are contract notation. All names belong to the
explicitly imported bundled String library (`Rava.String`). They do not extend the
implicit Core prelude.

## Shared rules and types

Every operation evaluates arguments once in written order, has an empty effect
set, preserves immutable input values, and returns a fully initialized value.
Results use Unicode 16.0.0. No host locale, environment, clock or network input
affects them. Pure value calls have no external commit/cancellation protocol;
engine limits follow R011. Input contents are excluded from automatic diagnostic
facts; coordinates, units, requested forms and counts are safe default evidence.

```text
ScalarRange   = record { start: Index, until: Index }
GraphemeRange = record { start: Index, until: Index }
NormalizationForm = NFC | NFD | NFKC | NFKD
StringRangeIssue =
    ReversedRange { start: Index, until: Index }
  | OutsideString { start: Index, until: Index, length: Nat }
StringSearchIssue = SearchStartOutsideString { start: Index, length: Nat }
```

All records and case payloads are public, immutable and structurally comparable.
Coordinate payloads use the unit named by the operation. The diagnostic adapter
retains that operation identity. Index is the existing opaque zero-based carrier;
constructing a range proves neither its order nor membership in a particular
string. Ranges contain no hidden source handle. Arbitrarily large Nat indexes
are compared against bounded input lengths before conversion to native integers.

Let `b` be input UTF-8 bytes, `p` needle bytes, `o` output bytes, and `k` output
elements. Work for Nat representations is additional to traversal when indexes
exceed native integer size. Complexity bounds include Unicode lookup and adapter
work; normal runtime tracing is reported separately.

## Operations

| Signature | Result and absence/failure | Work / additional storage |
| --- | --- | --- |
| `utf8 byte count(of: String) -> Nat` | Encoded byte count, zero for empty. No declared failure. | Constant carrier work with current UTF-8 storage; no copied encoding. |
| `scalar count(of: String) -> Nat` | Number of scalars, zero for empty. No declared failure. | `O(b)` / constant traversal storage. |
| `grapheme count(of: String) -> Nat` | Number of default extended clusters, zero for empty. No declared failure. | `O(b)` / constant traversal state. |
| `scalar at(in: String, at: Index) -> Option<String>` | One scalar; absent at or beyond scalar length. | At most `O(b)` / selected scalar bytes. |
| `grapheme at(in: String, at: Index) -> Option<String>` | One whole extended cluster; absent at or beyond cluster count. | At most `O(b)` / selected cluster bytes. |
| `slice scalars(from: String, range: ScalarRange) -> Outcome<String, StringRangeIssue>` | Exact half-open scalar slice. ReversedRange takes precedence, then OutsideString when either bound exceeds scalar length. Valid equal bounds, including length, return empty. | `O(b + o)` / result bytes, no retained input buffer. |
| `slice graphemes(from: String, range: GraphemeRange) -> Outcome<String, StringRangeIssue>` | Same range rules, using extended clusters in the original input. | `O(b + o)` / result bytes, no retained input buffer. |
| `scalars(of: String) -> List<String>` | Each scalar in order; empty gives empty List. No declared failure. | `O(b + k)` / `O(b + k)` result storage. |
| `graphemes(of: String) -> List<String>` | Each extended cluster in order; empty gives empty List. No declared failure. | `O(b + k)` / `O(b + k)` result storage. |
| `word segments(of: String) -> List<String>` | All nonempty spans between default word boundaries, including punctuation/whitespace spans. Empty gives empty List. No declared failure. | `O(b + k)` / `O(b + k)` result storage. |
| `words(of: String) -> List<String>` | Keep word segments containing at least one Unicode Alphabetic scalar or General_Category=Decimal_Number scalar. Empty/punctuation-only input gives empty List. No declared failure. | `O(b + k)` / selected bytes plus List nodes. |
| `find substring(in: String, matching: String, starting: Index) -> Outcome<Option<ScalarRange>, StringSearchIssue>` | First exact occurrence beginning at/after the scalar starting index. Start beyond scalar length fails. No occurrence is absent. Empty needle succeeds with an empty range at the valid start, including the end. | `O(b + p)` / `O(p)` search scratch. |
| `normalize string(from: String, form: NormalizationForm) -> String` | Explicit selected normalization. Empty stays empty. No declared failure. | `O(b + o + sum(c_i log c_i))` / `O(b + o)` bounded scratch and result; `c_i` are canonical-reordering segment sizes. |
| `uppercase string(from: String) -> String` | Full default uppercase. Empty stays empty. No declared failure. | `O(b + o)` / `O(b + o)` scratch and result. |
| `lowercase string(from: String) -> String` | Full default lowercase, with context rules. Empty stays empty. No declared failure. | `O(b + o)` / `O(b + o)` scratch and result. |
| `fold string case(from: String) -> String` | Default full case folding using CaseFolding C/F mappings, without Turkic tailoring. Empty stays empty. No declared failure. | `O(b + o)` / `O(o)` result. |

`words` is the bundled counting policy: its List size is the default word count.
It is deliberately defined by segmentation and a property predicate, so packages
can implement different linguistic policies explicitly. It does not count every
punctuation span as a word. Unicode properties come from the pinned UCD.

Substring search matches exact scalar sequences, including those inside a larger
grapheme. It performs no folding or normalization. Its returned coordinates refer
to the original input, so slicing that ScalarRange returns the needle exactly.
Applications requiring grapheme-aligned, normalized or locale-sensitive matches
use a separately specified operation. No default in this API hides a transform.

The normalization bound sums sorting work over reordering segments and is at
most `O(b + o + b log b)` overall. A linear bounded-class algorithm also satisfies
it. Full casing can use bounded auxiliary context tables to avoid repeated
lookahead scans. Segment results copy their bytes and contain no input-retaining
views. Capacity checks include all List nodes, String headers and copied bytes;
even a one-byte-per-scalar input can exhaust the managed value budget.

## Examples and implementation checks

These are the contract results:

| Input / operation | Expected result |
| --- | --- |
| `e` followed by U+0301 | UTF-8 bytes 3, scalars 2, extended graphemes 1 |
| CR followed by LF | UTF-8 bytes 2, scalars 2, extended graphemes 1 |
| `🇦🇴` | UTF-8 bytes 8, scalars 2, extended graphemes 1 |
| NFC of `e` followed by U+0301 | `é`; original input remains unchanged |
| Full uppercase / case fold of `Straße` | `STRASSE` / `strasse` |
| Full lowercase of `ΟΣ` | `ος` with final sigma |
| Default lowercase of U+0130 | `i` followed by U+0307, independent of process locale |
| Search `ana` in `banana` from scalar index 0 / 2 | ScalarRange `[1,4)` / `[3,6)` |
| Search empty in `abc` from 3 / 4 | Empty range `[3,3)` / SearchStartOutsideString |
| Scalar slice `[1,2)` of `e` + U+0301 | The combining mark alone |
| Grapheme slice `[0,1)` of `e` + U+0301 | The entire original spelling |

Implementation acceptance uses official conformance data and operation-specific
examples on both engines, including numeric-coordinate limits and output
expansion failure. The data sources are the Unicode 16
[UCD](https://www.unicode.org/Public/16.0.0/ucd/ReadMe.txt),
[case mappings](https://www.unicode.org/Public/16.0.0/ucd/CaseFolding.txt),
[special casing](https://www.unicode.org/Public/16.0.0/ucd/SpecialCasing.txt), and
[default segmentation](https://www.unicode.org/reports/tr29/tr29-45.html).
The tests record exact dependency/data identities and check the cost bounds on
adversarial inputs.
