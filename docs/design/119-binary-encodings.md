# Design 119 — Binary representations and text encodings

## Authority and scope

Implemented as part of [Design 118](118-stdlib-after-rc3.md)'s third group. `Rava.Binary`
supplies deterministic binary representations; the neighbouring Bytes, IO, Codec and security
APIs keep their existing contracts. [Designs 53](53-values-and-cost-contracts.md) and
[55](55-failure-and-evidence-contracts.md) govern values, budgets and protected evidence.

`Rava.Binary` provides eight pure operations. Hex and base64 follow the alphabets
and canonical-bit rules of [RFC 4648](https://www.rfc-editor.org/rfc/rfc4648.html),
with every policy explicit. Integer representations use fixed widths and two's
complement. Float64 conversion preserves every bit, including signed zero and
NaN payloads. Encoding changes representation; it confers no host authority.

## Types and operations

The policy types are closed ordinary variants:

- `HexCase`: `Lower`, `Upper`.
- `Base64Alphabet`: `Standard`, `UrlSafe`.
- `Base64Padding`: `Padded`, `Unpadded`.
- `ByteOrder`: `BigEndian`, `LittleEndian`.
- `IntegerWidth`: `Bits8`, `Bits16`, `Bits32`, `Bits64`, `Bits128`.
- `Signedness`: `Unsigned`, `Signed`.

`HexIssue` contains `InvalidScalar with Index` and `OddLength`.
`Base64Issue` contains `InvalidScalar with Index`, `InvalidPadding with Index`,
`InvalidLength` and `NonCanonicalBits with Index`. Indexes are zero-based Unicode
scalar indexes into the encoded input. Reasons omit input contents.
`IntegerEncodingIssue` contains `OutOfRange`. `BinarySize` is a record with
`expected of Nat` and `actual of Nat`; `BinarySizeIssue` contains `WrongSize with
BinarySize`.

| Code | Operation and labels | Result |
| --- | --- | --- |
| 279 | `encode hex(from: Bytes, lettercase: HexCase)` | String |
| 280 | `decode hex(from: String)` | Outcome of Bytes because HexIssue |
| 281 | `encode base64(from: Bytes, alphabet: Base64Alphabet, padding: Base64Padding)` | String |
| 282 | `decode base64(from: String, alphabet: Base64Alphabet, padding: Base64Padding)` | Outcome of Bytes because Base64Issue |
| 283 | `write integer(value: Int, width: IntegerWidth, signedness: Signedness, order: ByteOrder)` | Outcome of Bytes because IntegerEncodingIssue |
| 284 | `read integer(from: Bytes, width: IntegerWidth, signedness: Signedness, order: ByteOrder)` | Outcome of Int because BinarySizeIssue |
| 285 | `write float(value: Float64, order: ByteOrder)` | Bytes |
| 286 | `read float(from: Bytes, order: ByteOrder)` | Outcome of Float64 because BinarySizeIssue |

All have `requires []`. Public labelled wrappers dispatch through the schema-2
bridge at the codes above; private intrinsic names follow the existing module
convention. There is no implicit Core binding or host-selected byte order.

## Meaning and failure order

Hex encoding emits two ASCII digits per byte in the chosen case. Decoding accepts
both cases, checks the first invalid scalar before odd length, and accepts the
empty string. Prefixes, separators and whitespace are invalid scalars.

Base64 encoding emits no whitespace or line breaks. Padded mode emits the exact
zero, one or two final equals signs; unpadded mode emits none. Decoding first
scans in scalar order for the first invalid alphabet scalar or misplaced padding:
`=` in unpadded mode, or an alphabet character after the first `=`, gives
`InvalidPadding` at that position. Other characters give `InvalidScalar`.
Then check structure: padded total length is a multiple of four, with at most two
padding scalars and a matching final quantum; unpadded length modulo four may be
zero, two or three. An impossible quantum or missing padding is `InvalidLength`;
excess padding is `InvalidPadding` at the third equals sign. Finally, unused bits
in the last alphabet scalar must be zero, otherwise `NonCanonicalBits` identifies
that scalar. The complete precedence is scalar/padding scan, excess padding,
length/final-quantum structure, then unused bits. In padded mode `Zg===` gives
`InvalidPadding(4)`, `A===` gives `InvalidPadding(3)`, `Zg=` gives `InvalidLength`,
`Zg===!` gives `InvalidScalar(5)`, and `Zh==` gives `NonCanonicalBits(1)`.
Empty input is valid in both modes. No alphabet mixing or automatic
padding repair occurs.

Integer width selects exactly 1, 2, 4, 8 or 16 bytes. Unsigned admission is
`0 <= value < 2^width`; signed admission is `-2^(width-1) <= value < 2^(width-1)`.
Refuse out-of-range inputs before conversion. Negative signed values use two's
complement. Decoders require exactly the selected number of bytes and never
ignore a suffix; `WrongSize` reports expected and actual lengths. Float decoding
requires exactly eight bytes. Integer decoding checks the runtime numeric limit
before publishing the resulting Int, as other exact operations do. The limit
applies to the decoded magnitude, so sixteen `ff` bytes interpreted as signed
require one bit for -1; unsigned requires 128 bits. Float64 retains the existing
numeric budget for its stored bit-pattern Int.

## Costs, ownership and limits

Inputs are immutable and borrowed; outputs own their storage. No resource opens,
closes or moves, and no ambient state is read. Written argument order is unchanged.
No operation retries or commits external work. Runtime faults leave no published
partial value; existing call transactions release temporary state.

Hex/base64 perform linear work in input plus output bytes. Compute encoded output
size and admit String/temporary storage before copying. Decode validates input
before admitting its exact output buffer. Charge one work tick per examined or
emitted byte; scalar validation charges each scalar's UTF-8 byte length. Poll
cancellation at the existing work interval. Integer and float conversions have
at most sixteen representation bytes; checking an Int's sign/bit length avoids
copying an arbitrary-size rejected value. Runtime String, Bytes, numeric,
temporary-memory and managed-value limits retain their existing R011 faults.
There is no new work-budget category or third-party dependency.

## Verification and compatibility

Run the RFC hex/base64 vectors, all 256 single bytes, deterministic variable-length
round trips, both alphabets and padding policies, noncanonical low bits, malformed
padding, invalid Unicode and exact scalar positions. Cover every integer width,
endian/signedness combination at both boundaries and immediately outside them;
wrong-size input and numeric-budget refusal; all IEEE classes and NaN payload
round trips. Check output limits before growth, cancellation and scratch cleanup.
Compile checked public examples and execute the public matrix through both engines.
Include bridge identity/layout refusals and extracted-payload composition.

Names, labels, policy/case order, strictness and bit preservation are public
contracts. Additional widths or streaming state require a later additive design.
The present memory-valued operations compose with existing IO byte reads/writes
and explicit Codec functions.

Acceptance also includes oversized wrong-size input without an input copy,
exact/one-over output limits for each base64 quantum and hex, malformed decoding
before output admission, and independent endian vectors in addition to round trips.
