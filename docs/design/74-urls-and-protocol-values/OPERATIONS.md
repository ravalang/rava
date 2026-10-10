# Design 74 — Operation records

**Status:** The operation records of [Design 74](../74-urls-and-protocol-values.md),
implemented with the representation and codes of
[Design 121](../121-url-and-http-runtime-reconciliation.md): private nominal carriers replace the
tagged roots described below, and the kernels take codes 300–314 (`Rava.Url`) and 315–323
(`Rava.Http`) in this order. One record per public operation, in the library's fourteen-field
operation record. Every
operation here is a pure value operation, so §1 states the fields they share
once and each record repeats only what differs. Signatures use Rava spelling;
`O<T,E>` abbreviates `Outcome of T because E`. Records appear in the order of
the tables in Design 74 §Shape. The annex order is the provisional code order
within the blocks of [Design 75](../75-shared-foundations-of-the-bundled-library.md)
decision 2, `Rava.Url` 267–281 and `Rava.Http` 282–290, except for
`query parameters`, which keeps its table position and takes the last
`Rava.Url` code.

## 1. Shared fields of every operation in this design

| Field | Shared content |
| --- | --- |
| Identity | Owning module as stated; capability ID NET-03; introduced in language version 0.0.1, with the release recorded in STANDARD-LIBRARY.md. Supported profiles macOS arm64 and Linux arm64 GNU, reference and native execution. Kernel operations name their bridge intrinsic (Design 75 decision 1) and a code in their module's block (Design 75 decision 2), assigned by Design 121 in each module's order. Ordinary operations are Rava definitions in the bundled source. |
| Signature | Labels and types exactly as written; no generics; effect set `requires []`. |
| Meaning | Arguments evaluate once in written order; the result is a fully initialized immutable value; repeated calls with equal inputs give equal results; no observable state changes. The URL grammar is the WHATWG URL Standard as implemented by `url` 2.5.8 with the strict rules of Design 74 decision 3; the UTS 46 and NFC data are Unicode 16.0.0 through the ICU4X 2.0 pin of Design 74 decisions 5 and 14, the version Design 52 pins for every String operation. |
| Origin/configuration | Every value comes from the caller's arguments. No environment, locale, clock, grant, network or configuration is read; there are no defaults or precedence. Nothing is fetched or resolved. |
| Absence | As stated per operation. Empty inputs are valid values. |
| Failure | As stated per operation; every reason family is closed and public, and each family holds only the cases its operation produces (`ParseUrlIssue` and `ResolveUrlIssue` nest the shared `UrlIssue`). Input contents never enter a reason; scalar indexes and case identities do. |
| Execution faults | R011 budget faults, distinct from the declared failures: `String bytes` (the 1,048,576-byte ceiling on any String result: for the encoders the output size, at most `3b` plus separators, is checked before any output byte is written, and a `Bytes` input above the ceiling faults before any pass; for the parsers the canonical text is built in scratch and its length is checked before a managed String is allocated), `String scratch bytes` (the parser's scratch, at most `3b + 253` bytes), no per-call work maximum (Design 75 decision 5); the ticks of Design 74 decision 13 count toward the execution-step budget when a host sets one ( one tick per input byte per pass and per output byte, plus `p = h²` before the parser runs for an input authority of `h` scalars that needs conversion, plus the construction charge `c`, the `Runtime::tick` steps of Design 70 annex §9 for reading the argument roots and lists and building the result; at most `2b + o + p + c`, or `2·b_ref + b_base + o + p + c` for `resolve url`), `managed value bytes` (the managed heap budget, 67,108,864 by default) for pairs, lists, records and Strings. Faults leave inputs untouched, leave no managed result and release scratch. A forged opaque `_root` is `InvalidKind`, an implementation-defect fault reported by the module's root reader (Design 74 decision 12). |
| Authority/privacy | Inapplicable: pure value operations need no grant and export no credential. A `Url`, `HeaderValue` or `Cookie` carries data and confers no authority. Diagnostics may show scalar indexes, case identities, counts and set names; URL text, header values and cookie contents are protected by default (Design 55, R055), because they commonly carry tokens. Header names are safe evidence. |
| Ownership/lifecycle | Inputs are borrowed immutable values and remain valid; results own their storage and retain no view of an input; nothing is opened, closed or consumed. Affine values never appear in these signatures. Opaque values transfer between tasks as ordinary immutable data. |
| Cancellation/commit | Inapplicable: no admission, deadline, external work or retry. A budget fault ends the call without partial publication. |
| Cost | As stated per operation. Letters: `b` input UTF-8 bytes, `h` host text scalars, `o` output bytes, `q` query bytes, `k` result elements, `n` input list elements, `s` segment or parameter bytes, `c` the construction charge of Design 74 decision 13. A tagged root costs 19 ticks to build and 11 to read for `Url`, `HeaderName` and `HeaderValue`, 26 and 15 for `Cookie`; an `Outcome` variant costs 1; a failure result costs at most 10 in place of the value, and writes no result bytes. Every managed String result is charged 128 bytes plus twice its length; every List node, Pair and record is charged as today. An opaque value is one role-33 record over one or two Strings. |
| Interoperability | Canonical texts, names and values are ASCII in managed String storage; the four opaque types are module-owned `tagged root` types (Design 75 decision 6) with the roots `["Rava.Url.Url", canonical]`, `["Rava.Http.HeaderName", name]`, `["Rava.Http.HeaderValue", text]` and `["Rava.Http.Cookie", name, value]`, read on every kernel entry through the module's root reader (Design 74 decision 12). Both engines dispatch the same runtime kernel through the closed bridge (Design 56 §4 as amended by Design 75 decisions 1–3) and must agree on every value and fault. The crates supply the URL parser (`url` 2.5.8 with its syntax-violation callback), UTS 46 (`idna` 1.1.0 over `idna_adapter` 1.2.1, `icu_normalizer` 2.0.1 and `icu_properties` 2.0.2 with their 2.0 data crates, Unicode 16.0.0, per Design 74 decision 14) and the encoders (`percent-encoding` 2.3.2, `form_urlencoded` 1.2.2); the strict pre-scan and the three positioned decoders are the runtime's own code, because the crates decode leniently and report no position. All are pinned in `Cargo.lock` and listed in the bridge dependency manifest (Design 75 decision 4); nothing crosses to foreign code outside the process. |
| Compatibility | Names, labels, types, variant cases, result ordering, the strict-parse rules, the canonical serialization, the encode sets, the form codec, the field and cookie grammars and the documented bounds are public API (the language-version rules, R076). A change in the pinned URL parser or UTS 46 data that changes any canonical text is a data compatibility change with a release boundary and rerun fixtures (test 2). Adding a case to a reason family breaks exhaustive callers and needs a release boundary. |
| Verification/docs | Executable examples in Design 74 §Examples, type-checked against the stub package; cases in Design 74 §Tests, referenced by number below; STANDARD-LIBRARY.md documents each operation with its grammar, unit and cost. |

Kernel operations are typed and lowered exactly as `Rava.String`'s: the `Operation` entry
in `rava-core` names labels and pattern types, `validate_operation` checks the
nominal carriers, the module's root reader checks the opaque roots, and the
runtime reads inputs through the metered String reader.

## 2. Types

Declared in Design 74 §Shape. `Rava.Url` declares `Host`, `UrlComponents`,
`UrlIssue`, `ParseUrlIssue`, `ResolveUrlIssue`, `SegmentIssue`, `EncodeSet`,
`PercentIssue`, `EscapedTextIssue` and `QueryIssue`, and the opaque `Url`.
`Rava.Http` declares `Header`, `HeaderNameIssue`, `HeaderValueIssue`,
`CookieIssue` and `CookieHeaderIssue`, and the opaque `HeaderName`,
`HeaderValue` and `Cookie`. Public records and variants are immutable and
structurally comparable. The opaque types are module-owned tagged roots; their
equality is structural over the root and they have no ordering (Design 74
decision 12). Every `Strings.UnexpectedScalar.at` is a scalar index
into the operation's input String named in the record.

The strict pre-scan shared by `parse url` and `resolve url`, applied to the
input before the WHATWG parser runs, in scalar order: a scalar U+0000–U+0020,
U+007F, `"`, `<`, `>` or `\` is `InvalidScalar` at its index; a `%` not
followed by two hexadecimal digits (either case) is `MalformedEscape` at the
`%`. The first violation in scalar order is reported. Immediately after the
scan and before the parser runs, the authority text (for an input with an
authority: from after `//` to the first `/`, `?` or `#`, credentials and port
included) longer than 1,024 scalars is `HostTooLong`. The parser's remaining
outcomes map as follows: the syntax violations `EmbeddedCredentials` and
`UnencodedAtSign` are `EmbeddedCredentials`; `ExpectedDoubleSlash` is
`ExpectedAuthority`; `NonUrlCodePoint` is accepted; the parse errors
`EmptyHost`, `InvalidPort`, `InvalidIpv4Address`, `InvalidIpv6Address` map to
their cases, `IdnaError` and `InvalidDomainCharacter` to `InvalidHost`,
`RelativeUrlWithoutBase` to `RelativeReference` and
`RelativeUrlWithCannotBeABaseBase` to `OpaqueBase`; a `file` scheme is
`UnsupportedScheme` before host parsing; a non-ASCII label longer than 1,000
scalars, refused by the converter, and a domain that fails the DNS lengths
after conversion are `InvalidHost`. A syntax violation recorded by the
callback is reported in preference to any later parse error or success, and
the first recorded violation in input order wins, so `https:///x`, which the
parser would repair to `https://x/`, is `ExpectedAuthority`. The order of
checks is: pre-scan, `HostTooLong`, scheme (`UnsupportedScheme`,
`RelativeReference`/`OpaqueBase`), authority form (`ExpectedAuthority`,
`EmbeddedCredentials`), host (`EmptyHost`, `InvalidIpv6`, `InvalidIpv4`,
`InvalidHost`), port (`InvalidPort`).

## 3. Rava.Url

### parse url — kernel, provisional code 267, `_rava_url_parse_url`

- **Signature:** `parse url(from: String) -> O<Url, ParseUrlIssue>`.
- **Meaning:** The strict pre-scan, then the WHATWG basic URL parser without a
  base, then the canonical serialization (Design 74 decision 3). The result's
  text is ASCII; `render url` of it is that text, and parsing that text again
  gives an equal value.
- **Absence:** Not applicable: there is no empty URL, and an empty input has
  no scheme, so it is `RelativeReference`.
- **Failure:** `RelativeReference` for an input without a valid scheme;
  `Invalid` with the `UrlIssue` case of §2.
- **Cost:** Pre-scan `b` ticks; host conversion `p = h²` ticks before the
  parser runs when the authority of `h ≤ 1,024` scalars contains a non-ASCII
  scalar, a `%` or an `xn--` label, otherwise 0; one parser pass, `b` ticks,
  parsing and serializing into scratch (`String scratch bytes`, at most
  `3b + 253`); the canonical text's length checked against the ceiling, then
  `o` ticks to copy it into the managed result, so a fault leaves no managed
  result; construction `c = 20`, the root and the `perfect` variant. At most
  `2b + o + p + c`, with no per-call maximum (Design 75 decision 5). Result one
  opaque record over one String. Kernel: the
  parser and UTS 46 are in the runtime.
- **Verification:** Tests 2, 3, 4, 5, 10, 11.

### resolve url — kernel, provisional code 268, `_rava_url_resolve_url`

- **Signature:** `resolve url(reference: String, against: Url) -> O<Url, ResolveUrlIssue>`.
- **Meaning:** The strict pre-scan of `reference`, then the WHATWG basic URL
  parser with the base's canonical text as base, then the canonical
  serialization. A reference with a scheme parses as `parse url` does, except
  for the standard's special-scheme relative forms; a reference that is only a
  fragment applies to any base; `..` above the root stays at the root, as the
  standard specifies.
- **Absence:** An empty reference gives a value equal to the base without its
  fragment.
- **Failure:** `OpaqueBase` when the base has an opaque path and the reference
  has no scheme and is not only a fragment; `Invalid` with the `UrlIssue` case
  of §2.
- **Cost:** Pre-scan `b_ref` ticks; host conversion `p` for an authority the
  reference supplies, as `parse url` charges it; one parser pass over the
  base's canonical text and the reference, `b_base + b_ref` ticks; the copy of
  the result, `o` ticks, after the length check as in `parse url`;
  construction `c = 31`, the base's root read, the result's root built and the
  `perfect` variant. At most `2·b_ref + b_base + o + p + c`, with no per-call
  maximum (Design 74 decision 13, test 10). Result one opaque record.
- **Verification:** Tests 2, 4, 10, 11.

### render url — kernel, provisional code 269, `_rava_url_render_url`

- **Signature:** `render url(value: Url) -> String`.
- **Meaning:** The canonical text.
- **Absence:** Not applicable.
- **Failure:** None declared.
- **Cost:** One copy, `o` ticks; construction `c = 12`, the root read and the
  String; result `O(o)`. Kernel: projection of the private root.
- **Verification:** Test 3.

### components — kernel, provisional code 270, `_rava_url_components`

- **Signature:** `components(of: Url) -> UrlComponents`.
- **Meaning:** The canonical text reparsed and projected: `scheme` lowercase;
  `host` as `Host` (`Domain` ASCII lowercase, `Ipv4` dotted decimal, `Ipv6` as
  the URL Standard's IPv6 serializer writes it without brackets, `::ffff:102:304`
  for `[::ffff:1.2.3.4]`, `Opaque` the percent-encoded host of a non-special
  scheme); `port` the explicit port only; `path` the encoded path; `segments`
  the path without its leading `/` split at `/`, present only when the path
  begins with `/`; `query` and `fragment` the encoded text after `?` and `#`
  without those delimiters.
- **Absence:** `host` absent for a URL without an authority (`mailto:x`) or
  with an empty one (`foo:///x`); `port` absent when none is written or the
  default was removed; `segments` absent for an opaque or empty path; `query`
  and `fragment` absent when their delimiter is absent, present with `""` when
  the delimiter is present and empty.
- **Failure:** None declared; a stored canonical text always parses.
- **Cost:** Reparse `b` ticks; copies `o ≤ 2b` ticks, since the path is
  copied whole and again as its segments; construction at most `c = 6k + 33`
  for `k` segments: the root read, 11, the record of seven fields, 9, the
  Strings, Options, `Host` variant and port `Nat`, 12 at most, and the segment
  List, `6k + 1` with its Strings. Result one record, up to five Strings, one List of `k` Strings.
  Kernel: the component boundaries are the parser's.
- **Verification:** Tests 2, 5.

### scheme, host, port, path, path segments, query, fragment — ordinary Rava

- **Signatures:** `scheme(of: Url) -> String`; `host(of: Url) -> Option of
  Host`; `port(of: Url) -> Option of Nat`; `path(of: Url) -> String`; `path
  segments(of: Url) -> Option of (List of String)`; `query(of: Url) -> Option of
  String`; `fragment(of: Url) -> Option of String`.
- **Meaning:** Each is `components(of:)` followed by the projection of the
  field of the same name (`segments` for `path segments`).
- **Absence:** As the field.
- **Failure:** None declared.
- **Cost:** The cost of `components`; the other fields become unreachable after
  the call. Ordinary Rava: one field projection; the allocation of the whole
  record is accepted for a value of a few kilobytes (Design 74 decision 12).
- **Verification:** Tests 2, 5, 9.

### host text — ordinary Rava

- **Signature:** `host text(of: Host) -> String`.
- **Meaning:** `Domain`, `Ipv4` and `Opaque` return their String; `Ipv6`
  returns `[`, the address and `]` through two `concatenate` calls. The result
  is the host as it appears in the canonical text.
- **Absence:** Not applicable.
- **Failure:** None declared.
- **Cost:** At most two concatenations, `O(o)`.
- **Verification:** Tests 5, 9.

### effective port — ordinary Rava

- **Signature:** `effective port(of: Url) -> Option of Nat`.
- **Meaning:** The explicit port when present; otherwise, by scheme, 80 for
  `http` and `ws`, 443 for `https` and `wss`, 21 for `ftp`, through a `when`
  over the scheme String with an `otherwise` arm.
- **Absence:** Absent for any other scheme without an explicit port.
- **Failure:** None declared.
- **Cost:** The cost of `components` plus a constant.
- **Verification:** Tests 2, 9.

### query parameters — kernel, provisional code 281, `_rava_url_query_parameters`

- **Signature:** `query parameters(of: Url) -> O<List of (Pair of String and String), QueryIssue>`.
- **Meaning:** The form decoder of `decode form` over `query(of:)`, with the
  same splitting, `+` and escape rules.
- **Absence:** An absent or empty query gives `perfect with []`.
- **Failure:** `MalformedUtf8` at the scalar index in `query(of:)` of the escape
  beginning the first invalid sequence. A canonical text has no malformed
  escape, so the family holds this one case. Kernel: an ordinary body over
  `decode form` would have to write a `MalformedEscape` arm that cannot run
  (Design 72 decision 6).
- **Cost:** Reparse `b` ticks to locate the query; decode `q` ticks over the
  query's bytes; `o ≤ q` output ticks; construction `c = 11k + 13`: the root
  read, 11, per pair the Pair, its two Strings and the list link, 11, the empty
  list and the `perfect` variant. Result `O(q + k)` with one Pair and two Strings per sequence.
- **Verification:** Tests 6, 7, 9.

### origin — ordinary Rava

- **Signature:** `origin(of: Url) -> Option of String`.
- **Meaning:** For the schemes `http`, `https`, `ws`, `wss` and `ftp`: the
  scheme, `://`, `host text` of the host and, when `port` is present, `:` and
  `render natural(value: port, base: NumberBase.Decimal)`; the text Design 30's
  normalized origins hold.
- **Absence:** Absent for every other scheme (an opaque origin).
- **Failure:** None declared.
- **Cost:** `components` plus at most four concatenations.
- **Verification:** Tests 2, 9; the example `Example1`.

### append path segment — kernel, provisional code 271, `_rava_url_append_path_segment`

- **Signature:** `append path segment(to: Url, segment: String) -> O<Url, SegmentIssue>`.
- **Meaning:** `segment` percent-encoded with the `Path` set becomes the new
  last segment of a hierarchical path; a trailing empty segment is replaced,
  so `/v1/` and `/v1` both give `/v1/x`; appending `""` gives a trailing
  slash. Query and fragment are unchanged. The result's segments end with the
  encoded segment, and `percent decode string` of that last segment is
  `perfect with segment`.
- **Absence:** Not applicable; an empty segment is a valid trailing empty
  segment.
- **Failure:** `DotSegment` when `segment` is `.` or `..`; `OpaquePath` when the
  URL's path is opaque (cannot be a base).
- **Cost:** Reparse `b` ticks; encode `s` ticks with output at most `3s`;
  `o` output ticks; construction `c = 31`, the root read and built and the
  `perfect` variant; result `O(b + 3s + 1)` checked before growth. Kernel:
  parser and encoder.
- **Verification:** Test 6.

### append query parameter — kernel, provisional code 272, `_rava_url_append_query_parameter`

- **Signature:** `append query parameter(to: Url, name: String, value: String) -> Url`.
- **Meaning:** `encode form(from: [(name, value)])` appended to the query:
  as the whole query when the query is absent or empty, otherwise after the
  existing query and `&`. Path and fragment are unchanged. `query parameters`
  of the result ends with `(name, value)`.
- **Absence:** Not applicable; empty names and values are valid (`=` and `a=`).
- **Failure:** None declared.
- **Cost:** Reparse `b` ticks; encode `s` ticks with output at most `3s + 2`;
  `o` output ticks; construction `c = 30`, the root read and built; result
  `O(b + 3s + 2)` checked before growth. Kernel: parser and form codec.
- **Verification:** Test 6.

### replace query parameters — kernel, provisional code 273, `_rava_url_replace_query_parameters`

- **Signature:** `replace query parameters(in: Url, with: List of (Pair of String and String)) -> Url`.
- **Meaning:** The query becomes `encode form(from: with)`; path and
  fragment are unchanged; `query parameters` of the result is `perfect with
  with`.
- **Absence:** An empty list removes the query (no `?`).
- **Failure:** None declared.
- **Cost:** Reparse `b` ticks; a size pass over the `n` pairs then one encode
  pass, `s` ticks, output at most `3s + 2n`, `o` output ticks; construction
  `c = 5n + 31`: the root read and built, 30, and the list read with each
  Pair's sides, `5n + 1`.
  Result checked before growth. Kernel: parser and form codec.
- **Verification:** Test 6.

### replace fragment — kernel, provisional code 274, `_rava_url_replace_fragment`

- **Signature:** `replace fragment(in: Url, with: Option of String) -> Url`.
- **Meaning:** `present with f` sets the fragment to `f` encoded with the
  `Fragment` set, so `percent decode string` of `fragment` of the result is
  `perfect with f`; `absent` removes the fragment and its `#`.
- **Absence:** `present with ""` keeps an empty fragment: the text ends with
  `#`.
- **Failure:** None declared.
- **Cost:** Reparse `b` ticks; encode `s` ticks, output at most `3s + 1`,
  `o` output ticks; construction `c = 31`, the root read and built and the
  `Option` argument read; result checked before growth. Kernel: parser and
  encoder.
- **Verification:** Test 6.

### normalized url — kernel, provisional code 275, `_rava_url_normalized_url`

- **Signature:** `normalized url(of: Url) -> Url`.
- **Meaning:** RFC 3986 §6.2.2.1 and §6.2.2.2 over the path, query, fragment
  and opaque host of the canonical text: hexadecimal digits of every escape
  uppercase; escapes of the unreserved bytes `A–Z a–z 0–9 - . _ ~` decoded.
  No other escape is decoded. The result parses to itself and `normalized url`
  of it is equal to it.
- **Absence:** Not applicable; a text without escapes is unchanged.
- **Failure:** None declared.
- **Cost:** One pass, `b` ticks; `o ≤ b` output ticks; construction `c = 30`,
  the root read and built; result `O(o)`. Kernel: byte-level rewrite of the
  private root.
- **Verification:** Tests 2, 3.

### percent encode — kernel, provisional code 276, `_rava_url_percent_encode`

- **Signature:** `percent encode(from: Bytes, set: EncodeSet) -> String`.
- **Meaning:** Each byte in the set becomes `%` and two uppercase hexadecimal
  digits; every other byte is written as itself. The sets are Design 74 §Shape.
  The result is ASCII.
- **Absence:** Empty bytes give `""`.
- **Failure:** None declared.
- **Execution faults:** When the input byte count exceeds 1,048,576 the
  operation faults on `String bytes` before any pass, because the output is
  never shorter than the input (the rule Design 72 uses for `decode utf8
  lossy`).
- **Cost:** A size pass, `b` ticks, then a copy pass, `o` ticks, `o ≤ 3b`
  checked before any output byte is written; construction `c = 2`, the `set`
  argument read and the String; result `O(o)`. Kernel: private Bytes
  representation.
- **Verification:** Tests 3, 7, 10.

### percent encode string — ordinary Rava

- **Signature:** `percent encode string(from: String, set: EncodeSet) -> String`.
- **Meaning:** `percent encode(from: encode utf8(from: from), set: set)`.
- **Absence:** `""` gives `""`.
- **Failure:** None declared.
- **Cost:** `encode utf8` (`O(b)`) plus `percent encode`.
- **Verification:** Tests 3, 7, 9.

### percent decode — kernel, provisional code 277, `_rava_url_percent_decode`

- **Signature:** `percent decode(from: String) -> O<Bytes, PercentIssue>`.
- **Meaning:** Each `%XX` (either case) becomes the byte `XX`; every other
  scalar contributes its UTF-8 bytes. `+` is a plus sign.
- **Absence:** `""` gives empty bytes.
- **Failure:** `MalformedEscape` at the scalar index of the first `%` not
  followed by two hexadecimal digits.
- **Cost:** One pass, `b` ticks; `o ≤ b` output ticks; construction `c = 2`,
  the `Bytes` value and the `perfect` variant; result `O(o)`. Kernel: private
  Bytes representation.
- **Verification:** Tests 3, 7.

### percent decode string — kernel, provisional code 278, `_rava_url_percent_decode_string`

- **Signature:** `percent decode string(from: String) -> O<String, EscapedTextIssue>`.
- **Meaning:** `percent decode` followed by strict UTF-8 decoding.
- **Absence:** `""` gives `""`.
- **Failure:** `MalformedEscape` as `percent decode`; `MalformedUtf8` at the
  scalar index of the `%` that begins the first maximal invalid byte sequence
  (Unicode 16 §3.9). Both checks run in one pass; the earlier position is
  reported.
- **Cost:** One pass, `b` ticks, validating while copying, `o ≤ b` output
  ticks; construction `c = 2`, the String and the `perfect` variant; result
  `O(o)`.
  Kernel: the position of a UTF-8 failure is not available to a Rava
  composition of `percent decode` and Core's `decode utf8`.
- **Verification:** Tests 3, 7.

### encode form — kernel, provisional code 279, `_rava_url_encode_form`

- **Signature:** `encode form(from: List of (Pair of String and String)) -> String`.
- **Meaning:** The `application/x-www-form-urlencoded` serializer: each pair as
  the encoded name, `=`, the encoded value; pairs joined with `&`; encoding
  keeps `*`, `-`, `.`, `_`, letters and digits, writes space as `+` and every
  other byte of the UTF-8 encoding as `%XX` uppercase. `decode form` of the
  result is `perfect with` the argument.
- **Absence:** An empty list gives `""`; `("", "")` gives `=`.
- **Failure:** None declared.
- **Cost:** A size pass over `n` pairs, `s` ticks, then a copy pass, `o` ticks,
  `o ≤ 3s + 2n` checked before growth; the size pass faults on `String bytes`
  as soon as the running size passes the ceiling; construction `c = 5n + 2`,
  the list read with each Pair's sides and the String; result `O(o)`. Kernel: repeated
  `concatenate` would be quadratic, and the byte set is the codec's.
- **Verification:** Tests 3, 7, 10.

### decode form — kernel, provisional code 280, `_rava_url_decode_form`

- **Signature:** `decode form(from: String) -> O<List of (Pair of String and String), EscapedTextIssue>`.
- **Meaning:** The `application/x-www-form-urlencoded` parser made strict:
  the input split at `&`; empty sequences skipped; in each sequence the first
  `=` separates name from value, a sequence without `=` is a name with value
  `""`; `+` becomes space; escapes are decoded; name and value must be UTF-8.
  Pairs keep input order and duplicates.
- **Absence:** `""` and `&&` give `[]`.
- **Failure:** `MalformedEscape` at the scalar index of the first `%` not
  followed by two hexadecimal digits; `MalformedUtf8` at the scalar index of the
  `%` beginning the first invalid sequence. The earlier position in scalar
  order is reported.
- **Cost:** One pass, `b` ticks; `o ≤ b` output ticks; construction
  `c = 11k + 2`: per pair the Pair, its two Strings and the list link, 11, the
  empty list and the `perfect` variant. Result `O(b + k)` with one Pair and two Strings per sequence.
  Kernel: the codec and positions.
- **Verification:** Tests 3, 6, 7.

## 4. Rava.Http

### header name — kernel, provisional code 282, `_rava_http_header_name`

- **Signature:** `header name(from: String) -> O<HeaderName, HeaderNameIssue>`.
- **Meaning:** `from` must be a nonempty RFC 9110 `token` (`tchar`: `!`, `#`,
  `$`, `%`, `&`, `'`, `*`, `+`, `-`, `.`, `^`, `_`, `` ` ``, `|`, `~`, digits,
  ASCII letters). The value stores the ASCII-lowercase spelling; two names
  differing only in ASCII case are equal.
- **Absence:** Not applicable.
- **Failure:** `InvalidScalar` at the scalar index of the first scalar that is
  not a `tchar`, or at 0 for `""`.
- **Cost:** One pass, `b` ticks; `o = b` output ticks; construction `c = 20`,
  the root and the `perfect` variant; result one opaque record over one String
  of `b` bytes. Kernel: opaque constructor.
- **Verification:** Test 8.

### header name text — kernel, provisional code 283, `_rava_http_header_name_text`

- **Signature:** `header name text(value: HeaderName) -> String`.
- **Meaning:** The stored lowercase spelling.
- **Absence:** Not applicable.
- **Failure:** None declared.
- **Cost:** One copy, `o` ticks; construction `c = 12`, the root read and the
  String. Kernel: projection of the private root.
- **Verification:** Test 8.

### header value — kernel, provisional code 284, `_rava_http_header_value`

- **Signature:** `header value(from: String) -> O<HeaderValue, HeaderValueIssue>`.
- **Meaning:** Every scalar of `from` must be U+0009 or in U+0020–U+007E, and
  the first and last scalars must not be U+0009 or U+0020. The value stores the
  text as given.
- **Absence:** `""` is a valid empty value.
- **Failure:** `InvalidScalar` at the scalar index of the first scalar outside
  the alphabet, or at 0 or the last index for leading or trailing whitespace;
  the earliest index is reported.
- **Cost:** One pass, `b` ticks; `o = b` output ticks; construction `c = 20`,
  the root and the `perfect` variant; result one opaque record over one String.
  Kernel: opaque constructor.
- **Verification:** Test 8.

### header value text — kernel, provisional code 285, `_rava_http_header_value_text`

- **Signature:** `header value text(value: HeaderValue) -> String`.
- **Meaning:** The stored text.
- **Absence:** Not applicable.
- **Failure:** None declared.
- **Cost:** One copy, `o` ticks; construction `c = 12`, the root read and the
  String. Kernel: projection.
- **Verification:** Test 8.

### cookie — kernel, provisional code 286, `_rava_http_cookie`

- **Signature:** `cookie(name: String, value: String) -> O<Cookie, CookieIssue>`.
- **Meaning:** `name` must be a nonempty `token`, stored as given (cookie
  names are case-sensitive). `value` must be a sequence of `cookie-octet`s
  (U+0021, U+0023–U+002B, U+002D–U+003A, U+003C–U+005B, U+005D–U+007E), or
  `"` followed by such a sequence and `"`; stored as given, quotes included.
- **Absence:** An empty value is valid.
- **Failure:** `InvalidName` at the scalar index in `name` of the first scalar
  that is not a `tchar`, or 0 for `""`; `InvalidValue` at the scalar index in
  `value` of the first scalar that is not a `cookie-octet` (outside the quotes
  when the value begins with `"`), or at the scalar count when an opening `"`
  has no closing `"`. `name` is checked before `value`.
- **Cost:** One pass over each, `b = b_name + b_value` ticks; `o = b` output
  ticks; construction `c = 27`, the three-element root and the `perfect`
  variant. At most `2b + 27`. Result one opaque record over two Strings. Kernel: opaque
  constructor.
- **Verification:** Test 8.

### cookie name — kernel, provisional code 287, `_rava_http_cookie_name`

- **Signature:** `cookie name(of: Cookie) -> String`.
- **Meaning:** The stored name.
- **Absence:** Not applicable.
- **Failure:** None declared.
- **Cost:** One copy, `o` ticks; construction `c = 16`, the three-element root
  read and the String. Kernel: projection.
- **Verification:** Test 8.

### cookie value — kernel, provisional code 288, `_rava_http_cookie_value`

- **Signature:** `cookie value(of: Cookie) -> String`.
- **Meaning:** The stored value, quotes included when given.
- **Absence:** Not applicable.
- **Failure:** None declared.
- **Cost:** One copy, `o` ticks; construction `c = 16`, the three-element root
  read and the String. Kernel: projection.
- **Verification:** Test 8.

### cookie header — kernel, provisional code 289, `_rava_http_cookie_header`

- **Signature:** `cookie header(from: List of Cookie) -> HeaderValue`.
- **Meaning:** The RFC 6265 §4.2.1 cookie-string: `name=value` for each cookie
  in list order, joined by `;` and one space. The result is a valid
  `HeaderValue` by construction, because names and values are visible ASCII
  without `;` or spaces. `parse cookie header` of the result is `perfect with`
  the argument.
- **Absence:** An empty list gives the empty value.
- **Failure:** None declared.
- **Cost:** A size pass over `n` cookies then one copy pass, `o` ticks, checked
  before growth, the size pass stopping at the ceiling as `encode form`'s does;
  construction `c = 18n + 20`: the list read, `3n + 1`, each cookie's root
  read, 15, and the result's root built, 19. Result one opaque record over one String. Kernel: the Rava
  form would join and then call `header value`, whose imperfect arm is
  unreachable here but must still be written.
- **Verification:** Tests 3, 8, 10.

### parse cookie header — kernel, provisional code 290, `_rava_http_parse_cookie_header`

- **Signature:** `parse cookie header(from: HeaderValue) -> O<List of Cookie, CookieHeaderIssue>`.
- **Meaning:** The text split at `;`; each piece trimmed of leading and
  trailing U+0020 and U+0009; each piece must contain `=`, the first `=`
  separating a name and a value checked exactly as `cookie` checks them.
  Cookies keep their order.
- **Absence:** The empty value gives `[]`.
- **Failure:** `MissingEquals` at the scalar index of the first scalar of the
  first piece without `=` (an empty piece, from `;;` or a trailing `;`,
  included); `InvalidName` and `InvalidValue` at the scalar index in the header
  text of the offending scalar, or, for a value whose opening `"` has no
  closing `"`, the index just past the last scalar of the piece before
  trimming. Pieces are checked in order and the first failing piece is
  reported.
- **Cost:** One pass, `b` ticks; `o ≤ b` output ticks; construction
  `c = 31k + 13`: the root read, 11, per cookie its root, 26, and the list link,
  5, the empty list and the `perfect` variant. Result `O(b + k)` with one opaque record over two
  Strings per cookie. Kernel: positions in the header text.
- **Verification:** Tests 3, 8, 11.
