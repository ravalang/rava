# Design 122 — CSV values and explicit codecs

Implemented as part of [Design 118](118-stdlib-after-rc3.md)'s third group. This is the CSV
profile; TOML is [Design 123](123-toml-values-and-codecs.md), and YAML, XML and other formats
are separate packages. [Designs 52](52-text-and-unicode-contracts.md),
[53](53-values-and-cost-contracts.md), [55](55-failure-and-evidence-contracts.md) and
[60](60-explicit-codecs.md) govern text, cost, failures and explicit codecs.

## Public operations and values

Add `Rava.Csv`, exposing ordinary immutable `List of (List of String)` rows.
The first row has the same status as every other row. Applications select headers,
column meaning and domain conversion explicitly, using Rava.Codec where useful.
Rows may differ in length; no cell becomes a number, null or boolean implicitly.

| Operation | Result |
| --- | --- |
| `parse csv(from: String)` | `Outcome of (List of (List of String)) because CsvIssue` |
| `render csv(rows: List of (List of String))` | `Outcome of String because CsvIssue` |
| `csv codec()` | `Codecs.ValueCodec of (String, List of (List of String), CsvIssue)` |

The codec is an ordinary Rava record. Its encoder adapts the callback label
`value:` to the public renderer's `rows:` label. The first two operations
use bridge codes 324 and 325 on schema 2. No private carrier, host grant, file
operation or new syntax is needed. All inputs are borrowed immutable values.

`CsvLocation` has `at`, `row` and `column`, each a zero-based Core Index. `at`
counts source Unicode scalars; row and column identify the logical record and
field, so a newline within a quoted field does not change the logical row.
`CsvIssue` has `Unexpected` and `UnclosedQuote`, each carrying CsvLocation,
and `EmptyRow` carrying the zero-based row Index. An unclosed quoted field reports
the source's end position. Render returns EmptyRow for a zero-field row; parsing
always produces at least one field per record.

## The rava-csv-0.1 profile

The quoting rules follow [RFC 4180](https://www.rfc-editor.org/rfc/rfc4180): comma
separates fields, a leading double quote opens a quoted field, and two consecutive
quotes inside it encode one quote. A quote in an unquoted field, or data after a
closing quote before the separator/end, is Unexpected. Spaces remain data.

This UTF-8 profile accepts LF and CRLF record endings; a bare CR outside quotes
is Unexpected. Inside quotes, every Unicode scalar, including CR and LF, is
retained exactly. Other Unicode scalars are ordinary field data, including control
characters; the codec performs no spreadsheet formula interpretation or rewriting.
A leading BOM is field data. A trailing record ending does not add another row.
Empty input is zero rows; a blank line is one row containing one empty String.

Rendering uses CRLF after every record. Fields containing comma, quote, CR or LF
are quoted, as are empty fields; quotes are doubled. Zero rows render as empty
text. Thus parsing rendered admitted rows reproduces them exactly. Parsing and
rendering preserve values while normalizing quoting and record separators.
The renderer rejects zero-field rows because the syntax cannot distinguish them
from a row containing one empty field under this profile.

## Work, storage and failure

Parsing validates syntax and counts rows/fields before managed publication.
The parser is iterative and polls cancellation through charged byte/scalar visits.
It performs no repair and reports the first syntax error in input order. Rendering
checks row shape and sizes the complete output before writing it. Result String
bytes, managed values, heap, execution steps and collection-entry bounds retain their host settings ([Design 75](75-shared-foundations-of-the-bundled-library.md) decision 5). Each row and the outer list observe the collection
bound. No independent per-call work budget is introduced.

Scratch covers each live field/row descriptor vector and decoded buffer, including
old/new storage during growth. Publication transfers compact Strings or shares
existing managed values. Execution faults roll back partial output. Syntax/shape
failures retain typed locations without echoing protected field contents.

## Qualification and delivery

Keep a fixed corpus produced by Python's independent CSV reader/writer for the
shared grammar, with explicit profile cases for empty input, blank lines and bare
CR. Exercise Unicode, embedded record endings, doubled quotes, empty fields,
ragged rows, malformed/truncated quotes and trailing separators. Round-trip every
admitted value through both reference and native execution and compose the
ordinary ValueCodec. Test precise scalar/row/column evidence, exact output and
scratch limits, cancellation, rollback, private bridge admission and forged layouts.

Check operation metadata/examples and release payload identities.

## Review decisions

For b source/output bytes, f fields and r rows, direct codec work is O(b+f+r),
including each empty field and row. Parser descriptors use O(f+r) scratch, plus
one decoded field and the row/output handle vectors. Rendering retains O(f+r)
handles and quoting flags beside O(output bytes) storage. Managed construction
and tracing retain Design 53's separate charges. A collection limit of two admits
two rows of two fields; it does not cap the aggregate four fields.

Execution admission and syntax/shape checks follow written traversal order.
Parsing checks the current row/column limits before scanning that field, then
reports its first malformed scalar; descriptor allocation follows full syntax
validation. Rendering admits the outer list, then each row; an empty row fails
before its output-size calculation. Output sizing of earlier rows can therefore
fault before a later empty row. Typed failure construction itself requires the
usual managed storage. Checked size overflow is a String-bytes execution fault.

Python certifies value equivalence only for the shared grammar. Rava's canonical
empty-field quoting, blank-line interpretation and scalar/logical coordinates
have separate exact expectations. Retain the review witnesses: two empty fields
render as seven bytes; `é,"a\nb"x` fails at scalar 7, row 0, column 1;
`é,"a\nb` reports an unclosed quote at scalar 6, row 0, column 1.

Rendering counts each List before allocating its exact handle vector, so no
geometric growth or uncharged spare handle capacity remains. After validation
and sizing, each decoded String and the complete rendered String must fit their
managed-value charge before output copying begins. Scratch admission and managed
admission remain distinct. Quote expansion uses checked arithmetic too.
