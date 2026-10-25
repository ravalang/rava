# Design 74 — URLs and protocol values

**Status:** Implemented as `Rava.Url` (26 operations) and `Rava.Http` (9), with the decisions
of [Design 121](121-url-and-http-runtime-reconciliation.md): kernel codes 300–323 on the
schema-2 bridge and private nominal carriers in place of the proposed generic tagged roots. The
URL code stays on Unicode 16 with the ICU4X 2.0 pin (decisions 5 and 14). Capability NET-03.
Governing records: SPECIFICATION R009, R011–R013, R015,
R025–R027, R053–R055 and R065; LIBRARY §1, §8 (SafeUrl and ApplicationUrls) and
§10 (provider origins); STANDARD-LIBRARY.md (bundled modules, `Rava.String`,
the closed bridge); [Design 75](75-shared-foundations-of-the-bundled-library.md),
which defines the mechanisms this note shares with Designs 70–73: bridge naming
and admission, code allocation, bridge schema 3, the bridge dependency manifest,
work budgets, module-owned opaque types, labels, names and catalog dependencies;
[Design 52](52-text-and-unicode-contracts.md) with its
[operation annex](52-text-and-unicode/OPERATIONS.md); [Design 53](53-values-and-cost-contracts.md);
[Design 55](55-failure-and-evidence-contracts.md); [Design 56](56-bundled-standard-library.md);
[Design 27](27-html-markdown-and-jsx.md) (the document URL profile) and
[Design 30](30-provider-authority-and-transport.md) (provider origins).
Prerequisite: [Design 72](72-string-and-bytes-completion.md), whose
`UnexpectedScalar` record and `render natural` this note uses. The fourteen-field record of
every operation is in the [operations annex](74-urls-and-protocol-values/OPERATIONS.md); this
note carries the decisions, the types, the examples and the tests.

## The problem

A Rava program can hold a URL only as a `String`, a `SafeUrl` or a provider
endpoint. `SafeUrl` (LIBRARY §8, Design 27) admits an absolute HTTPS URL or a
granted application path and exposes nothing but its text; provider endpoints
are validated HTTPS origins inside an opaque grant (Design 30). Nothing reads a
host, a port or a query out of a URL, nothing builds one from a base and a
parameter, nothing percent-encodes a value, nothing resolves a relative link,
and nothing says whether a `String` is a valid header name. The `url` crate
2.5.8 has been pinned since M06-02 and does all of this for `safe url` and for
the provider transport, behind the runtime, out of reach of programs.

Reading the host of a link today is a search and two slices:

```rava
domain Workaround
import Rava.String as Strings

def host of link(link of String) ret Option of String =
  when call Strings.find substring(in: link, matching: "https://", starting: call index(value: 0))
    is imperfect with issue then
      return absent
    is perfect with scheme then
      when scheme
        is absent then
          return absent
        is present with prefix then
          when prefix's start's value is 0
            is false then
              return absent
            is true then
              when call Strings.find substring(in: link, matching: "/", starting: call index(value: 8))
                is imperfect with issue then
                  return absent
                is perfect with found then
                  let until be when found
                    is absent then
                      yield call index(value: call Strings.scalar count(of: link))
                    is present with range then
                      yield range's start
                  when call Strings.slice scalars(from: link, range: Strings.ScalarRange { start: call index(value: 8), until: until })
                    is imperfect with issue then
                      return absent
                    is perfect with host then
                      return present with host

def main() ret Option of String =
  return call host of link(link: "https://Api.Example.COM:443/v1/search?q=caf%C3%A9")
```

It answers `present("Api.Example.COM:443")`: the case is wrong for a host, the
default port is still there, a `?` before the first `/` would end up in the
host, an IPv6 address with a port would be cut inside its brackets, and a
`user:secret@` prefix would be reported as part of the host. Every program that
handles links, callbacks, webhooks, API pagination or form data rewrites this.

## Decisions

**1. Two bundled modules: `Rava.Url` owns URLs, percent encoding and form
encoding; `Rava.Http` owns header and cookie values.** A URL, a percent-encoded
value and an `application/x-www-form-urlencoded` list are one family: the last
two are the encodings a URL's components are written in. Header names, header
values and cookies are HTTP field values; they have no place in a URL module and
no need of one, so a program that validates headers admits `Rava.Http` alone.
`Rava.Url` is named for the type it owns and `Rava.Http` for its domain, by
Design 75 decision 8. the HTTP client (HTTP client) extends `Rava.Http` with the client, as
Design 72 extends `Rava.String`, and the header and cookie types defined here are
the ones its requests and responses carry. Both modules depend on `Rava.String`
(Design 75 decision 9) for `UnexpectedScalar` and, in `Rava.Url`, for
`render natural`. Their intrinsics, admission and codes follow Design 75
decisions 1–3, with the provisional blocks `Rava.Url` 267–281 and `Rava.Http`
282–290.

**2. `Url` is an opaque value holding one canonical text, and conveys no
authority.** The value is the WHATWG serialization of a parsed URL (decision 3).
Two `Url` values are equal exactly when their canonical texts are equal; there
is no ordering, as for `SafeUrl`, `Html` and `Json`. A `Url` is data: passing
one to a function grants nothing (Design 54: "paths, URLs and
dependency installation convey data, not authority"). The document profile keeps
its own type: a `SafeUrl` is made from a `Url` by `safe url(from: render
url(value: link))`, through the same validator as today, and this note adds no
bridge between the two types, so the validator remains the only way into a
document. A provider's normalized HTTPS origin (Design 30) is the text
`origin(of:)` returns for the same URL, so a program can compare a link with the
authority it was granted; an SMTP endpoint (`smtp://host:port`, LIBRARY §10) is
not an origin in this sense and `origin(of:)` is absent for it. `Url` has no
user or password component: embedded credentials are rejected at parsing
(decision 4), because R055 keeps secrets in grants and the URL Standard itself
flags them as a validation error.

**3. Parsing is the WHATWG URL parser made strict; the canonical text is the
standard's serialization.** `parse url` runs the basic URL parser of the
[URL Standard](https://url.spec.whatwg.org/) as implemented by the pinned `url`
crate 2.5.8, the parser `safe url`, the provider origins and every browser
already use, so a Rava program, a document and a transport agree on what a URL
means. RFC 3986 alone was the alternative; it leaves hosts, IDNA, `\`, dot
segments in `%2e` spelling and non-ASCII input to each implementation, and would
make `Rava.Url` disagree with `safe url`. The standard is lenient where a
browser repairs typed input; Rava is not. Every input the standard would repair
is a typed failure with the scalar index of the first offending scalar:
scalars U+0000–U+0020 and U+007F anywhere (the standard strips leading and
trailing controls and spaces, and tabs and newlines everywhere), `"`, `<`, `>`
and `\` (`InvalidScalar`; the standard percent-encodes the first three and turns
`\` into `/` in special schemes), and a `%` not followed by two hexadecimal
digits (`MalformedEscape`; the standard keeps it literally). Non-ASCII scalars,
`^`, `|`, `{`, `}`, `` ` ``, `[`, `]` and `'` are valid input in a path, a
query or a fragment: the standard percent-encodes or keeps them without
changing their meaning (`{`, `}` and `` ` `` become `%7B`, `%7D` and `%60` in
a path; `^`, `|`, `[`, `]` and `'` stay), and its serialization can contain
the ASCII ones. In a host, `^`, `|`, `[` and `]` are forbidden host code
points and give `InvalidHost`. The serialization lowercases the scheme and the
host, converts the host to ASCII (decision 5), removes a default port, resolves
`.` and `..` segments including their `%2e` spellings, gives a special-scheme
URL a path of at least `/`, and percent-encodes with the standard's
per-component sets, writing the escapes it adds with uppercase hexadecimal
digits and keeping every escape already in the input as written, so
`https://a/%c3%a9` and `https://a/%C3%A9` are different canonical texts and
different `Url` values until `normalized url` (decision 9). The canonical text
is ASCII, it contains no rejected scalar and every `%` in it is followed by two
hexadecimal digits, so for every `Url` value `u`, `parse url(from: render
url(value: u))` is `perfect with u`, and for every canonical text `t`, `render
url` of its parse is `t`. `safe url` (Design 27) keeps its current rule: it
rejects whitespace, controls and `\` but still accepts `"`, `<` and `>` by
encoding them, so `safe url(from: "https://a/<b>")` is perfect where `parse
url` of the same String is `InvalidScalar`; in the direction that matters,
`parse url(from: url text(value: s))` is perfect for every HTTPS `SafeUrl`
`s`, because its text is already encoded. `resolve url(reference:, against:)`
runs the same parser with the base's canonical text as base, including the
standard's special-scheme relative forms (`https:page` against an `https` base
is relative).

**4. Embedded credentials and the `file` scheme are rejected; every other
scheme is data.** Any `@` in the authority is `EmbeddedCredentials`: a `user:password@`
prefix, a user without a password (`https://u@a/`) and an empty user
(`https://@a/`), which the standard would drop silently. The `file` scheme is
`UnsupportedScheme`: its grammar (empty hosts, `localhost` removal, Windows
drive letters) has no consumer in Rava, where files are reached through
`RelativePath` under a grant and `SafeUrl` never becomes a file path; a later
design can admit it with its own rules. `http`, `https`, `ws`, `wss` and `ftp`
are the special schemes with an authority, a default port and an origin.
`mailto`, `data`, `urn`, `tel` and any other syntactically valid scheme
(`ALPHA *( ALPHA / DIGIT / "+" / "-" / "." )`) parse as non-special URLs whose
path may be opaque and whose host, when present, is opaque.

**5. Hosts are typed and bounded, and host conversion runs on the Unicode
version Design 52 pins.** `Host` is `Domain`, `Ipv4`, `Ipv6` or `Opaque`. A
domain is converted with UTS 46 ToASCII as the `url` crate configures it
(nontransitional processing, BIDI and joiner checks, the forbidden domain code
points denied, hyphen positions allowed) and stored as its lowercase ASCII form,
`xn--r8jz45g.jp` for `例え.jp`. The UTS 46 mapping and NFC data come from `idna`
1.1.0 over ICU4X. The ICU4X crates in `Cargo.lock` today (2.3.0, and every 2.1
and 2.2 release) carry Unicode 17.0.0 property data: U+323B0, assigned in
Unicode 17 and unassigned in 16, converts to `xn--031o.jp` under them. Rava's
String operations run on Unicode 16.0.0 (Design 52), and one toolchain has one
Unicode identity, so host conversion moves to the ICU4X 2.0 line, whose data is
Unicode 16.0.0; decision 14 gives the exact pin, its download and every place
it changes. The alternative, a mixed profile in which hosts follow Unicode
17.0.0 and Strings 16.0.0, is rejected: a program would accept a host
containing a scalar its own String operations report as unassigned, and the
data manifest would carry two Unicode versions. When Design 52 moves its pin,
the ICU4X pin moves with it.

Why one version matters, concretely. Today, with ICU4X 2.3.0 in the lock,
`safe url(from: "https://\u{323B0}.jp/")` succeeds and a provider endpoint with
that host passes `rava check`, while `words(of: "\u{323B0}")` returns `[]` and
`\p{Han}` does not match it, because every text operation treats U+323B0 as
unassigned. The same program therefore disagrees with itself about one
character, and a later `cargo update` of ICU4X would change which hosts Rava
accepts with no record, which Design 52 decision 2 forbids ("the host Rust, OS or
ICU version cannot choose the public result"). Under the pin, that host and its
ASCII spelling `xn--031o.jp` are `InvalidHost` everywhere (the converter
decodes every `xn--` label and checks it again), and they become valid on the
day Rava moves all of its text to Unicode 17 as one recorded compatibility
event.

Alternatives (Design 75 decision 10). Hosts on Unicode 17 and text on 16 is the
mixed profile rejected above. Moving all of Rava to Unicode 17 now is a Design
52 upgrade with its own compatibility record and downloads, outside this unit.
`idna`'s other back end (`idna_adapter` 1.1, over unicode-rs data) has not been
checked for its Unicode version and is larger and slower by its own README; and
Rava could generate its own UTS 46 tables from Unicode 16's `IdnaMappingTable.txt`
and drop ICU4X from the host path, which would make Rava own the mapping, the
bidirectional and joiner checks. The pin is the smallest change that makes the
manifest's `unicode = "16.0.0"` true for hosts.

Rava adds two bounds the standard omits. The authority text, after `//` and
before the first `/`, `?` or `#`, including any credentials and port, is
measured immediately after the pre-scan and before the parser runs: more than
1,024 scalars is `HostTooLong`, whatever else the authority contains. This
bounds the host-conversion charge of decision 13 at 1,024² = 1,048,576 ticks,
and no host that resolves is that long. A single non-ASCII label longer than
1,000 scalars is `InvalidHost`, the pinned converter's Punycode input limit,
stated here because it is observable. After conversion, a domain must satisfy
the DNS lengths (each label 1–63 bytes, at most 253 bytes in all, a trailing
dot allowed): otherwise `InvalidHost`, so that equality of canonical texts
never admits a spelling that can never be resolved. `InvalidHost` also covers a
forbidden host code point in an opaque host (`foo://a^b`), which is why the
case is not named `InvalidDomain`. An IPv4 host is parsed by the standard's IPv4
number parser, which accepts shorthand, hexadecimal and octal parts (`1.2.3` is
`1.2.0.3`, `0x7f.1` is `127.0.0.1`; this is a reading, not a repair decision 3
rejects), and stored as dotted decimal; `256.1.1.1` and `1.2.3.4.5` are
`InvalidIpv4`. An IPv6 host is stored as the URL Standard's IPv6 serializer
writes it, without brackets: lowercase hexadecimal groups without leading zeros,
the first longest run of two or more zero groups compressed to `::`, and never
a dotted IPv4 tail, so `[::ffff:1.2.3.4]` is stored as `::ffff:102:304`;
`host text(of:)` writes the brackets back. A port above 65,535 is
`InvalidPort`; an explicit default port is removed and reported by
`effective port(of:)`.

**6. Projections return encoded text; construction takes decoded text and
encodes everything, including `%`; decoding is a separate call.** `path`,
`segments`, `query` and `fragment` are the exact encoded substrings of the
canonical text, so reading them never fails and never guesses an encoding.
`append path segment`, `append query parameter`, `replace query parameters` and
`replace fragment` take ordinary Strings and percent-encode them with the sets
of decision 8, which encode `%` and `\`; a parsed-back value is therefore always
the value that was given: `percent decode string` of the fragment of `replace
fragment(in: u, with: present with f)` is `perfect with f`, and `query
parameters(of: append query parameter(to: u, name: n, value: v))` ends with
`(n, v)`. The alternative, decoded projections, would make every projection an
`Outcome` (a `%FF` in a path is valid URL syntax and invalid UTF-8) and would
hide the encoding a caller is about to write back. `append path segment` adds a
new last segment, replacing a trailing empty segment: `https://a/v1/` and
`https://a/v1` both become `https://a/v1/x`, and a trailing slash is restored
by appending `""`. A segment equal to `.` or `..` is `DotSegment`, because the
standard resolves those at parsing and the value could not round-trip; a URL
with an opaque path (`mailto:x`) has no segment to append to, `OpaquePath`.
`segments` is absent for an opaque or empty path and otherwise the path without
its leading `/`, split at `/`, so `/` gives `[""]`.

**7. Query parameters are `List of (Pair of String and String)` in
`application/x-www-form-urlencoded`, decoded strictly.** Order and duplicates
are data (`?tag=a&tag=b`), so the carrier is a list of pairs and not a
`Dictionary`; `checked dictionary` is one call away for a caller who wants
uniqueness. `encode form` is the standard's serializer: `*`, `-`, `.`, `_`,
ASCII letters and digits unchanged, space as `+`, every other byte as `%XX`,
pairs joined with `&`. `decode form` is the standard's parser made strict:
sequences split at `&`, empty sequences skipped, the first `=` separates name
from value, `+` becomes space, escapes are decoded, and the bytes must be UTF-8.
The standard replaces invalid UTF-8 with U+FFFD; Rava reports `MalformedUtf8`
at the escape that begins the invalid sequence, in the spirit of R012's strict
`decode utf8`, and a caller who wants replacement decodes the bytes with Design 72's
`decode utf8 lossy` after `percent decode`. `decode form(from: encode form(from:
ps))` is `perfect with ps` for every list `ps`. `append query parameter` and
`replace query parameters` use `encode form`; `query parameters(of:)` is
`decode form` over `query(of:)`, but a canonical text has no malformed escape,
so its family is its own, `QueryIssue` with the single case `MalformedUtf8`,
whose `at` is the scalar index into `query(of:)`. It is a kernel for that
reason: an ordinary Rava body over `decode form` would have to write a
`MalformedEscape` arm that cannot run, and Design 72 decision 6 asks each family
to hold exactly the cases its operation produces.

**8. Percent encoding uses four named sets; every set encodes `%` and `\`;
decoding is strict and positioned.** `EncodeSet` is `Component`, `Path`, `Query`
or `Fragment`, defined byte by byte in the Shape section. `Component` encodes
everything except RFC 3986's unreserved bytes (`A–Z a–z 0–9 - . _ ~`) and is the
set for a value that must survive inside any component. `Path`, `Query` and
`Fragment` are the sets the pinned parser applies to those components, extended
by `%` and `\` so that an encoded value decodes to itself and never contains a
scalar decision 3 rejects. Hexadecimal digits are uppercase. `percent decode`
returns `Bytes` and fails only on a malformed escape (`PercentIssue`);
`percent decode string` additionally requires UTF-8 and reports `MalformedUtf8`
at the first escape of the invalid sequence. It shares `EscapedTextIssue`
with `decode form`: both produce exactly the same two cases with the same
positions, so one family serves both and a caller converting between their
results writes no identity match. `+` is not a space outside form encoding.
Every position in this note is a scalar index into the operation's input, the
unit Design 72 fixed for `UnexpectedScalar`.

**9. Normalization beyond the canonical form is one explicit operation.**
`normalized url` applies RFC 3986 §6.2.2.1 and §6.2.2.2 to the path, query,
fragment and opaque host of a canonical text: hexadecimal digits of every escape
in uppercase, and escapes of unreserved bytes decoded (`%7E` to `~`, `%41` to
`A`). Case of scheme and host, default ports and dot segments are already
canonical (§6.2.2.3 and §6.2.3). The result parses back to itself and the
operation is idempotent. Equality stays textual: `https://a/%7Euser` and
`https://a/~user` are different `Url` values and equal after normalization,
because a server may distinguish them and the standard does not decode.

**10. Header names and values follow RFC 9110 field syntax, stored as ASCII, with
no message parsing.** `HeaderName` is a nonempty `token` (`tchar` is `!`, `#`, `$`, `%`, `&`, `'`,
`*`, `+`, `-`, `.`, `^`, `_`, `` ` ``, `|`, `~`, a digit or an ASCII letter)
stored in ASCII lowercase, the case-insensitive
identity HTTP gives field names and the spelling HTTP/2 requires. `HeaderValue`
holds U+0009 and U+0020–U+007E, without leading or trailing space or tab;
`obs-text` (bytes 0x80–0xFF) is excluded because a `String` cannot carry it
unambiguously and RFC 9110 §5.5 asks recipients to treat it as opaque; a
constructor from received `Bytes` belongs to the HTTP client with the rest of message
reading. Empty values are valid. `Header` is a public record of a name and a
value. Nothing here reads or writes a request line, a status line or a message;
those are the HTTP client and the socket package.

**11. Cookies are RFC 6265 name/value pairs, with the `Cookie` header rendered
and parsed; `Set-Cookie` is deferred.** `cookie(name:, value:)` checks a `token`
name (case preserved: cookie names are case-sensitive) and a value of
`cookie-octet`s (0x21, 0x23–0x2B, 0x2D–0x3A, 0x3C–0x5B, 0x5D–0x7E), optionally
wrapped in one pair of double quotes, stored as written. `cookie header(from:)`
writes `name=value` pairs joined by `; `, the RFC 6265 §4.2.1 cookie-string;
`parse cookie header` reads a `HeaderValue` back strictly, splitting at `;`,
trimming space and tab around each pair and requiring `=` in each. `Set-Cookie`
attributes (`Expires`, `Max-Age`, `Domain`, `Path`, `Secure`, `HttpOnly`,
`SameSite`) and cookie storage need an HTTP-date rendering owned by the time
unit and a domain-matching policy that depends on the public suffix list, a
versioned data dependency; they are the HTTP client's.

**12. The four opaque types are tagged roots; kernels where the language
cannot reach the representation or the parser, ordinary Rava otherwise.**
`Url`, `HeaderName`, `HeaderValue` and `Cookie` are module-owned opaque types in
the `tagged root` representation of Design 75 decision 6, declared as `opaque`
entries of their modules in the bridge table. They are not Core shapes: unlike
`SafeUrl`, they have no entry in Core's shape table (`rava-core/src/resources.rs`)
and exist only while their module is linked. Their roots are
`["Rava.Url.Url", canonical]`, `["Rava.Http.HeaderName", lowercase name]`,
`["Rava.Http.HeaderValue", text]` and `["Rava.Http.Cookie", name, value]`, every
element after the tag a String.

- **Equality.** The runtime's existing structural equality over role-33 records
  compares the `_root` values element by element, with no code of its own. `Url`
  values are therefore equal when their canonical texts are equal, header names
  when their lowercase spellings are, header values when their texts are, and
  cookies when both name and value are. No type supports order.
- **Task transfer.** A root transfers between tasks as immutable data, exactly
  as `SafeUrl`'s does.
- **Validation.** Core verification (`validate_operation`) checks each argument's
  nominal type against the bridge signature. Every kernel then reads its opaque
  arguments through one root reader per module, `url_root` in
  `crates/rava-runtime/src/url.rs` and `http_root` in `http.rs`. The reader
  checks role 33, the qualified type the bridge registered, the tag, the arity
  and that every other element is a String; any mismatch is `InvalidKind`. A
  stored canonical text that fails to reparse is also `InvalidKind`, because
  only a forged root can hold one.

Constructors, projections and every operation that runs the WHATWG parser,
UTS 46, the form codec or the percent codec are kernels: 15 in `Rava.Url`, 9 in
`Rava.Http`. The library prefers ordinary definitions, and Design 72 decision 10
states the tests. Eleven `Rava.Url` operations are ordinary Rava in the bundled
source: the seven component projections over `components`, `host text`,
`effective port`, `origin` and `percent encode string`. A projection through
`components` parses the canonical text once and allocates the whole record for
one field. A URL is at most a few kilobytes in every protocol that carries one,
so that cost is accepted in exchange for one kernel and one shape a `when ...
has fields` can match. The annex gives the reason per operation and orders each
module's kernels by table order, with `query parameters` last of its module;
that order fills the blocks of decision 1.

**13. Exhaustion is a fault; size bounds that are contracts are typed.** Inputs
and results are Strings under the 1,048,576-byte ceiling. For the percent and
form encoders the output size is at most `3b` (plus the separators of a form)
and is checked against the ceiling before any output byte is written; `percent
encode` takes `Bytes`, which Design 72 bounds only by the managed heap, so
when its input exceeds 1,048,576 bytes it faults on `String bytes` before any
pass, because the output is never shorter than the input. For the same reason
an encoder's size pass stops with that fault as soon as the running output size
passes the ceiling, so it reads at most 1,048,577 input bytes even when its
argument is a list of Strings. For the parsers the
canonical text's size is not computable before the parser runs (host
conversion, dot-segment removal and per-component encoding all change it): the
parser produces it in scratch, bounded by `3b + 253` bytes and charged as
`String scratch bytes`, and its length is checked against the ceiling before a
managed String is allocated, so a fault leaves no managed result and the input
unchanged.

Every kernel of both modules does work that is a stated function of its input
and result sizes, which the String ceiling and the typed authority limit of
decision 5 bound. Under Design 75 decision 5,
such a kernel has no per-call work maximum. This note defines its ticks, which
are its published cost, count toward the execution-step budget when a host sets
one, and are what the tests hold each kernel to; every kernel polls task
cancellation every 65,536 ticks:

- One tick per input byte per pass. The pre-scan is one pass over an input
  String. The parser is one pass that parses and serializes into scratch:
  `b` for `parse url`, and `b_base + b_ref` for `resolve url`, which reparses the
  base's canonical text first. A kernel that reparses a `Url` charges one pass
  over its canonical text.
- One tick per output byte, charged as the result is written. For a parser the
  result is written by copying the canonical text into managed storage after the
  length check, so a text above the ceiling faults on `String bytes` before any
  output tick is charged.
- Host conversion. When an input String's authority contains a non-ASCII scalar,
  a `%` or a label beginning `xn--` in any case, the cases in which UTS 46 runs
  the Punycode codec, the kernel charges `h²` ticks before the parser runs,
  where `h` is the authority's scalar count. The charge is `p`. It is at most
  1,048,576 by the `HostTooLong` bound of decision 5. Reparsing a stored
  canonical text charges no conversion: its host already passed the DNS lengths
  and is at most 253 bytes, and its reverification is part of the pass.
- Construction. Every other `Runtime::tick` the kernel makes is counted too, at
  the step costs of Design 70 annex §9: reading the opaque roots and
  lists of its arguments and building its result. Their sum is the kernel's
  construction charge `c`, stated in its annex record. Allocating a String or a
  `Bytes` value, building a variant and reading a variant argument cost 1 each;
  a record of `f` fields costs `f + 2`; a List of `n` elements costs `5n + 1` to
  build and `3n + 1` to read, plus 2 per Pair element for projecting its sides.
  A tagged root of `e` elements, tag included, costs `7e + 5` to build (the `e`
  Strings, a String `DataNode` variant for each, the List, the Array variant and
  the one-field role-33 record) and `4e + 3` to read (the `_root` field, the
  Array payload, the List and one String payload per element): 19 and 11 for a
  `Url`, `HeaderName` or `HeaderValue`, 26 and 15 for a `Cookie`. `parse url`
  builds a root and its `perfect` variant, `c = 20`; `resolve url` also reads
  the base's root, `c = 31`. A failure result is built instead of the value and
  costs at most 10: the `imperfect` variant, at most two issue variants and an
  `UnexpectedScalar`, 7 with its `Index` and `Nat`.

`parse url` therefore costs `2b + o + p + c` ticks, and `resolve url`
`2·b_ref + b_base + o + p + c`. Every other kernel except `cookie` makes at most
two passes over its inputs and writes each output byte once, and its annex
record states its cost; `cookie` costs `2(b_name + b_value) + 27`. Every kernel
completes, or returns its typed failure, for every input within the String
ceiling and the memory budgets: the largest possible charge, a `resolve url` of
three full-size Strings with a converted 1,024-scalar host, is 5,242,911
ticks. A list kernel's `c` grows with its list and
is bounded by the `collection entries` ceiling and the memory budgets like any
List.

The bounds that are part of the URL's meaning are typed failures: `HostTooLong`,
`InvalidHost` for the label cap and the DNS lengths, `InvalidPort`. No other
declared limit exists below the ceiling: a 2 KiB query string, an 8 KiB header
value and a 4 KiB cookie are ordinary values, and the transport limits of the HTTP client
are its own contract.

**14. No new syntax, no new lock profile and no new crate name; six locked
crates change version.** Every operation is a labelled call. The crates this
design runs on are `url` 2.5.8, `idna` 1.1.0 over `idna_adapter` and the ICU4X
crates, `percent-encoding` 2.3.2 and `form_urlencoded` 1.2.2. All are in
`Cargo.lock` and in the runtime's trusted implementation today through
`rava-format`, `rava-services`, `rava-host` and `rava-tooling`. The crates
supply the URL parser, UTS 46 and the encoders. The strict pre-scan and the three
positioned decoders (`percent decode`, `percent decode string`, `decode form`)
are the runtime's own code, because `percent-encoding` and `form_urlencoded`
decode leniently (a `%` without two hexadecimal digits is kept, invalid UTF-8
becomes U+FFFD) and report no position. They are tested against the crates'
lenient decoders on inputs without escapes. The crates' rows join the bridge
dependency manifest of Design 75 decision 4; Shape lists them.

Decision 5's pin changes six packages in `Cargo.lock`:

| Crate | Locked today | Pinned | Why |
| --- | --- | --- | --- |
| `idna_adapter` | 1.2.2 | 1.2.1 | 1.2.2 requires ICU4X `^2.2`; 1.2.1 requires `^2` |
| `icu_normalizer` | 2.3.0 | 2.0.1 | latest 2.0 release |
| `icu_normalizer_data` | 2.3.0 | 2.0.0 | `icu_normalizer` 2.0.1 requires `~2.0.0` |
| `icu_properties` | 2.3.0 | 2.0.2 | latest 2.0 release |
| `icu_properties_data` | 2.3.0 | 2.0.1 | `icu_properties` 2.0.2 requires `~2.0.0` |
| `icu_collections` | 2.3.0 | 2.0.0 | both 2.0 components require `~2.0.0` |

`icu_provider` 2.3.1 and `icu_locale_core` 2.3.0 stay, because the 2.0
components require `^2.0.0` of each and carry no Unicode data. So do the support
crates, whose locked versions satisfy every requirement of the 2.0 line:
`zerovec` 0.11.8, `yoke` 0.8.3, `zerofrom` 0.1.8, `zerotrie` 0.2.5, `tinystr`
0.8.4, `writeable` 0.6.4, `potential_utf` 0.1.6, `litemap` 0.8.3, `displaydoc`
0.2.7, `utf8_iter` 1.0.4 and `smallvec` 1.16.0. No package enters or leaves the
lock. `crates/rava-runtime/Cargo.toml` states the pin as exact-version direct
dependencies, each `icu_*` one with `default-features = false`, since the
defaults of `icu_normalizer` would add `utf16_iter` and `write16`. Cargo
resolves one version per semver-compatible range across the workspace, so every
crate that links `url` gets the pinned data. `idna_adapter` 1.2.1 is in the
local cargo cache. The five ICU4X archives are a deliberate download of 430,720
bytes, recorded under Shape, and pass Design 61 admission as version changes of
trusted dependencies. Admission also checks that `icu_properties` 2.0.2 reports
U+323B0 as unassigned.

The five archives and `IdnaTestV2.txt` match the sizes and SHA-256 values recorded under Shape.
A probe program built offline against `icu_properties` 2.0.2 and `icu_properties_data` 2.0.1
reports U+323B0 as `Unassigned` and U+1C89 (added in Unicode 16) as `UppercaseLetter`: the 2.0
data is Unicode 16. It resolved with the locked `icu_provider` 2.3.1, `icu_locale_core` 2.3.0 and
support crates, with no other package added.

The pin changes host handling in every place that links `url`. A host
containing a scalar assigned only in Unicode 17.0.0 becomes invalid in each of
the following:

- **`Rava.Url`.** `InvalidHost`.
- **`safe url`.** In `rava-format` (`markup.rs`, Design 27), `url::Url::parse`
  fails and the validator reports its existing authority failure
  (`UrlProblem::Authority`).
- **Provider endpoints.** In `rava-services` (`provider.rs`, Design 30), grant
  validation refuses the endpoint with the `origin-syntax` constraint.
- **Mail recipients.** In `rava-services` (`mail.rs`), `url::Host::parse` fails
  and the recipient is `InvalidRecipient`.
- **The HTTP and SMTP clients.** In `rava-host` (`transport.rs`, `smtp.rs`) and
  in `reqwest` 0.12.28 and `tower-http` 0.6.11, which link the same `url`, a
  target whose origin holds such a host is `Denied`. Validated origins never
  hold one.
- **Language server document URIs.** In `rava-tooling` (`workspace.rs`), a
  `file:` URI with such a host is refused as a workspace URI.

`rava-services`' `intelligence/recorded.rs` accepts two fixed ASCII hosts and
does not change. `rava-compiler` declares `url` but calls none of it. Any other
difference between the Unicode 16.0.0 and 17.0.0 UTS 46 data changes the same
places in the same way. Test 5's run of the Unicode 16.0.0 `IdnaTestV2.txt`
fixes the pinned behaviour. That file is not in `stdlib/unicode/16.0.0` today
and is a deliberate download, recorded under Shape.

The lock `profiles` map is unchanged: the URL data profile is the pinned crate
versions, identified through the bridge digest and the data manifest.

## Shape

### Rava.Url

```rava
domain Rava.Url
import Rava.String as Strings

public type Host is either
  Domain with String
  or Ipv4 with String
  or Ipv6 with String
  or Opaque with String

public type UrlComponents has
  scheme of String
  and host of Option of Host
  and port of Option of Nat
  and path of String
  and segments of Option of (List of String)
  and query of Option of String
  and fragment of Option of String

public type UrlIssue is either
  InvalidScalar with Strings.UnexpectedScalar
  or MalformedEscape with Strings.UnexpectedScalar
  or ExpectedAuthority
  or EmptyHost
  or HostTooLong
  or InvalidHost
  or InvalidIpv4
  or InvalidIpv6
  or InvalidPort
  or EmbeddedCredentials
  or UnsupportedScheme

public type ParseUrlIssue is either
  Invalid with UrlIssue
  or RelativeReference

public type ResolveUrlIssue is either
  Invalid with UrlIssue
  or OpaqueBase

public type SegmentIssue is either
  DotSegment
  or OpaquePath

public type EncodeSet is either
  Component
  or Path
  or Query
  or Fragment

public type PercentIssue is either
  MalformedEscape with Strings.UnexpectedScalar

public type EscapedTextIssue is either
  MalformedEscape with Strings.UnexpectedScalar
  or MalformedUtf8 with Strings.UnexpectedScalar

public type QueryIssue is either
  MalformedUtf8 with Strings.UnexpectedScalar
```

`Url` is opaque (decision 12). `UrlIssue` holds the cases both `parse url` and
`resolve url` produce; `RelativeReference` (a scheme-less input with no base)
belongs to `parse url` alone and `OpaqueBase` (a relative reference against a
base with an opaque path, unless the reference is only a fragment) to
`resolve url` alone, so each operation's family holds exactly the cases it
produces, as Design 72 decision 6 requires; the shared core is nested, as
Design 55 decision 1 composes typed causes. `PercentIssue` is distinct from
`EscapedTextIssue` for the same reason: bytes cannot be malformed UTF-8.
`EscapedTextIssue` serves both `percent decode string` and `decode form`, which
produce the same two cases; `QueryIssue` holds the one case a canonical query
can produce. Every `at` is a scalar index into the operation's input String
(for `query parameters`, into `query(of:)`); for `MalformedUtf8` it is the index
of the `%` that begins the invalid byte sequence.

| Operation | Result | Kind |
| --- | --- | --- |
| `parse url(from: String)` | `Outcome of Url because ParseUrlIssue` | kernel |
| `resolve url(reference: String, against: Url)` | `Outcome of Url because ResolveUrlIssue` | kernel |
| `render url(value: Url)` | `String` | kernel |
| `components(of: Url)` | `UrlComponents` | kernel |
| `scheme(of: Url)` | `String` | Rava |
| `host(of: Url)` | `Option of Host` | Rava |
| `host text(of: Host)` | `String` | Rava |
| `port(of: Url)` | `Option of Nat` | Rava |
| `effective port(of: Url)` | `Option of Nat` | Rava |
| `path(of: Url)` | `String` | Rava |
| `path segments(of: Url)` | `Option of (List of String)` | Rava |
| `query(of: Url)` | `Option of String` | Rava |
| `query parameters(of: Url)` | `Outcome of (List of (Pair of String and String)) because QueryIssue` | kernel |
| `fragment(of: Url)` | `Option of String` | Rava |
| `origin(of: Url)` | `Option of String` | Rava |
| `append path segment(to: Url, segment: String)` | `Outcome of Url because SegmentIssue` | kernel |
| `append query parameter(to: Url, name: String, value: String)` | `Url` | kernel |
| `replace query parameters(in: Url, with: List of (Pair of String and String))` | `Url` | kernel |
| `replace fragment(in: Url, with: Option of String)` | `Url` | kernel |
| `normalized url(of: Url)` | `Url` | kernel |
| `percent encode(from: Bytes, set: EncodeSet)` | `String` | kernel |
| `percent encode string(from: String, set: EncodeSet)` | `String` | Rava |
| `percent decode(from: String)` | `Outcome of Bytes because PercentIssue` | kernel |
| `percent decode string(from: String)` | `Outcome of String because EscapedTextIssue` | kernel |
| `encode form(from: List of (Pair of String and String))` | `String` | kernel |
| `decode form(from: String)` | `Outcome of (List of (Pair of String and String)) because EscapedTextIssue` | kernel |

Labels follow Design 75 decision 7. Two are specific to this module:
`reference:` names the String `resolve url` resolves and `against:` its base.
The construction operations are verb-first because `with` opens a generic
clause and cannot begin an unescaped phrase.

`origin` is present for the five special schemes: `scheme://host` with
`:port` when an explicit non-default port is present, the ASCII origin
serialization Design 30 stores for provider endpoints. `effective port` is the
explicit port, otherwise 80 for `http` and `ws`, 443 for `https` and `wss`, 21
for `ftp`, and absent for other schemes. `host text` writes an `Ipv6` host
between brackets and the other cases as stored.

The encode sets, byte by byte. Controls are 0x00–0x1F, 0x7F and every byte
0x80–0xFF, and belong to every set.

| Set | Encoded bytes |
| --- | --- |
| `Component` | every byte except `A–Z`, `a–z`, `0–9`, `-`, `.`, `_`, `~` |
| `Path` | controls, space, `"`, `<`, `>`, `` ` ``, `#`, `?`, `{`, `}`, `/`, `%`, `\` |
| `Query` | controls, space, `"`, `#`, `<`, `>`, `'`, `%`, `\` |
| `Fragment` | controls, space, `"`, `<`, `>`, `` ` ``, `%`, `\` |

`Path` is the pinned parser's special path-segment set, which already holds
`%` and `\`; `Query` is its special-query set plus `%` and `\`; `Fragment` is
its fragment set plus `%` and `\`. `append path segment` uses `Path`;
`replace fragment` uses `Fragment`; the query constructions use `encode form`.
Form encoding keeps `*`, `-`, `.`, `_`, letters and digits, writes space as `+`
and every other byte as `%XX`.

### Rava.Http

```rava
domain Rava.Http
import Rava.String as Strings

public type Header has
  name of HeaderName
  and value of HeaderValue

public type HeaderNameIssue is either
  InvalidScalar with Strings.UnexpectedScalar

public type HeaderValueIssue is either
  InvalidScalar with Strings.UnexpectedScalar

public type CookieIssue is either
  InvalidName with Strings.UnexpectedScalar
  or InvalidValue with Strings.UnexpectedScalar

public type CookieHeaderIssue is either
  MissingEquals with Strings.UnexpectedScalar
  or InvalidName with Strings.UnexpectedScalar
  or InvalidValue with Strings.UnexpectedScalar
```

`HeaderName`, `HeaderValue` and `Cookie` are opaque (decision 12). In
`CookieIssue` the index is into the argument that failed (`name:` or `value:`);
in `CookieHeaderIssue` every index is into the header value's text, and
`MissingEquals` points at the first scalar of the pair without `=`. An empty
name is `InvalidName` (or `InvalidScalar` for a header name) at 0, the
convention Design 72 fixed for an input that ends before the grammar is
satisfied.

| Operation | Result | Kind |
| --- | --- | --- |
| `header name(from: String)` | `Outcome of HeaderName because HeaderNameIssue` | kernel |
| `header name text(value: HeaderName)` | `String` | kernel |
| `header value(from: String)` | `Outcome of HeaderValue because HeaderValueIssue` | kernel |
| `header value text(value: HeaderValue)` | `String` | kernel |
| `cookie(name: String, value: String)` | `Outcome of Cookie because CookieIssue` | kernel |
| `cookie name(of: Cookie)` | `String` | kernel |
| `cookie value(of: Cookie)` | `String` | kernel |
| `cookie header(from: List of Cookie)` | `HeaderValue` | kernel |
| `parse cookie header(from: HeaderValue)` | `Outcome of (List of Cookie) because CookieHeaderIssue` | kernel |

`header name text` returns the lowercase spelling; `header name(from:
"Content-Type")` and `header name(from: "content-type")` are equal values.
`cookie header` of an empty list is the empty value; `parse cookie header` of
the empty value is `[]`; for every list `cs`, `parse cookie header(from: cookie
header(from: cs))` is `perfect with cs`.

### Bridge types

The four opaque types are `types` entries of schema 3 (Design 75 decision 3):

```json
{ "kind": "opaque", "name": "Rava.Url.Url", "generics": [], "visibility": "public",
  "representation": "tagged root", "fields": [ { "name": "_root", "type": "DataNode" } ] }
```

`Rava.Http.HeaderName`, `Rava.Http.HeaderValue` and `Rava.Http.Cookie` have the
same entry under their own names. Every other type of the two type blocks above
is a public `record` or `variant` entry of its module.

### Dependency rows

The rows this note adds to `stdlib/bridge-dependencies.json` (Design 75
decision 4). Each `url` is
`https://static.crates.io/crates/<name>/<name>-<version>.crate`, and each
`sha256` equals the `Cargo.lock` checksum at that version.

| Name | Version | Bytes | SHA-256 | Source today |
| --- | --- | --- | --- | --- |
| `url` | 2.5.8 | 86,512 | `ff67a8a4397373c3ef660812acab3268222035010ab8680ec4215f38ba3d0eed` | locked, cached |
| `idna` | 1.1.0 | 148,747 | `3b0875f23caa03898994f6ddc501886a45c7d3d62d04d2d90788d47be1b1e4de` | locked, cached |
| `idna_adapter` | 1.2.1 | 10,389 | `3acae9609540aa318d1bc588455225fb2085b9ed0c4f6bd0d9d5bcd86f1a0344` | cached |
| `icu_normalizer` | 2.0.1 | 61,620 | `8b24a59706036ba941c9476a55cd57b82b77f38a3c667d637ee7cabbc85eaedc` | download |
| `icu_normalizer_data` | 2.0.0 | 68,101 | `00210d6893afc98edb752b664b8890f0ef174c8adbb8d0be9710fa66fbbf72d3` | download |
| `icu_properties` | 2.0.2 | 58,231 | `f5a97b8ac6235e69506e8dacfb2adf38461d2ce6d3e9bd9c94c4cbc3cd4400a4` | download |
| `icu_properties_data` | 2.0.1 | 159,735 | `298459143998310acd25ffe6810ed544932242d3f07083eee1084d83a71bd632` | download |
| `icu_collections` | 2.0.0 | 83,033 | `200072f5d0e3614556f94a9930d5dc3e0662a652823904c3a75dc3b0af7fee47` | download |
| `icu_provider` | 2.3.1 | 52,447 | `d27bbb9d3abbefac45d55f647c9de1d44aafcd1186eb91879afef17c396c3e73` | locked, cached |
| `icu_locale_core` | 2.3.0 | 80,250 | `d56e28588da92eee5c3201a6eff33fabdd49b62269c8938d4ff050ce4d900deb` | locked, cached |
| `percent-encoding` | 2.3.2 | 11,583 | `9b4f627cb1b25917193a259e49bdad08f671f8d9708acfd5fe0a8c1455d87220` | locked, cached |
| `form_urlencoded` | 1.2.2 | 9,347 | `cb4cb245038516f5f85277875cdaa4f7d2c9a0fa0468de06ed190163b1581fcf` | locked, cached |

The five rows marked download total 430,720 bytes. The data manifest gains one
`inputs` row in `stdlib/unicode/inputs.json`, also a deliberate download:

| Path | URL | Bytes | SHA-256 |
| --- | --- | --- | --- |
| `stdlib/unicode/16.0.0/idna/IdnaTestV2.txt` | `https://www.unicode.org/Public/idna/16.0.0/IdnaTestV2.txt` | 775,810 | `ffcf59f6e97d765caa5ac8315e9511ba3b42955a554cbc431e4c016f20d25ca9` |

### Limits

| Limit | Value |
| --- | --- |
| Input and result Strings | 1,048,576 UTF-8 bytes (existing ceiling); an encoded result's size (at most `3b` plus separators) is checked before any output byte is written; a canonical text is built in parser scratch (`String scratch bytes`, at most `3b + 253`) and its length is checked before a managed String is allocated |
| `percent encode` input | a `Bytes` value above 1,048,576 bytes faults on `String bytes` before any pass (the output is never shorter than the input), as `decode utf8 lossy` does in Design 72 |
| Authority text | at most 1,024 scalars, credentials and port included, measured before the parser runs (`HostTooLong`, typed) |
| Domain | one non-ASCII label at most 1,000 scalars before conversion; labels 1–63 bytes and at most 253 bytes after ToASCII, trailing dot allowed (`InvalidHost`, typed) |
| Port | 0–65,535 (`InvalidPort`, typed) |
| Work | No per-call maximum (Design 75 decision 5). Cost in ticks: one per input byte per pass and per output byte, plus `h²` for an authority needing conversion (at most 1,048,576 under `HostTooLong`), plus the construction charge `c` of Design 70 annex §9's `Runtime::tick` steps, stated per kernel in the annex: `2b + o + p + c` for `parse url`, `2·b_ref + b_base + o + p + c` for `resolve url`, `2(b_name + b_value) + 27` for `cookie`. The ticks count toward the execution-step budget when a host sets `RAVA_MAX_STEPS`. Every kernel completes, or returns its typed failure, for every input within the String ceiling and the memory budgets |
| Header name, header value, cookie, cookie header | no declared limit below the String ceiling |
| Query parameters and cookies per header | no declared limit; each pair and each cookie is charged as managed values under the existing heap budget |

## Examples

All four programs below and the workaround were first type-checked with `rava check
--manifest` against a stub package whose `Rava.Url`, `Rava.Http` and `Rava.String` carried
exactly the signatures of this note, and the annex's bodies for the eleven ordinary operations
over stand-in kernels. A second manifest added a program that calls `header value text(of:)`,
and its check reported the wrong label. With the real modules the stated outputs run on both
engines.

**Success — building a search URL.** Expected output:
`https://api.example.com/v1/search%20results?q=caf%C3%A9+%26+cr%C3%A8me&page=2 from https://api.example.com`.
The base's scheme and host are lowercased and its default port removed; the
segment is percent-encoded; the parameters are form-encoded, with `&` as `%26`
and space as `+`; the origin is the text a provider grant would hold.

```rava
domain Example1
import Rava.Url as Urls
import Rava.String as Strings

type SearchIssue is either
  InvalidBase with Urls.ParseUrlIssue
  or UnusableSegment with Urls.SegmentIssue

def search url(base of String, term of String, page of Nat) ret Outcome of Urls.Url because SearchIssue =
  when call Urls.parse url(from: base)
    is imperfect with issue then
      return imperfect with InvalidBase with issue
    is perfect with root then
      when call Urls.append path segment(to: root, segment: "search results")
        is imperfect with issue then
          return imperfect with UnusableSegment with issue
        is perfect with located then
          let searched be call Urls.append query parameter(to: located, name: "q", value: term)
          let spelling be call Strings.render natural(value: page, base: Strings.NumberBase.Decimal)
          return perfect with call Urls.append query parameter(to: searched, name: "page", value: spelling)

def main() ret String =
  when call search url(base: "HTTPS://Api.Example.COM:443/v1/", term: "café & crème", page: 2)
    is imperfect with issue then
      return "no search url"
    is perfect with located then
      let text be call Urls.render url(value: located)
      when call Urls.origin(of: located)
        is absent then
          return text
        is present with origin then
          return call Strings.join strings(in: [text, origin], separator: " from ")
```

**Absence — components that a URL may lack.** Expected output:
`https [::1] 8443 intro; mailto no host no port no fragment; http xn--r8jz45g.jp 80 no fragment`.
The IPv6 host is written back with its brackets, the `mailto` URL has no host
and no default port, and the Japanese domain is stored in its ASCII form with
the `http` default port supplied by `effective port`.

```rava
domain Example2
import Rava.Url as Urls
import Rava.String as Strings

def describe(link of String) ret String =
  when call Urls.parse url(from: link)
    is imperfect with issue then
      return "invalid"
    is perfect with url then
      let parts be call Urls.components(of: url)
      let host be when parts's host
        is absent then
          yield "no host"
        is present with found then
          yield call Urls.host text(of: found)
      let port be when call Urls.effective port(of: url)
        is absent then
          yield "no port"
        is present with number then
          yield call Strings.render natural(value: number, base: Strings.NumberBase.Decimal)
      let fragment be when parts's fragment
        is absent then
          yield "no fragment"
        is present with text then
          yield text
      return call Strings.join strings(in: [parts's scheme, host, port, fragment], separator: " ")

def main() ret String =
  let lines be [call describe(link: "https://[::1]:8443/docs#intro"), call describe(link: "mailto:team@example.com"), call describe(link: "http://例え.jp/")]
  return call Strings.join strings(in: lines, separator: "; ")
```

**Declared failure — resolving links into document URLs.** Expected output:
`https://docs.example.org/api/v2?x=1; not an https document; credentials in url; invalid character at 21`.
The first reference resolves against the base and passes the document
validator unchanged; the second resolves but is not HTTPS, so `safe url`
rejects it; the third carries credentials; the fourth has a space at scalar
index 21. The caller's `LinkIssue` keeps the typed `ResolveUrlIssue` as its
cause, and the `when` over `UrlIssue` has exactly the eleven arms the parser
can produce.

```rava
domain Example3
import Rava.Url as Urls
import Rava.String as Strings

type LinkIssue is either
  Unresolvable with Urls.ResolveUrlIssue
  or NotDocumentSafe

def document link(reference of String, base of Urls.Url) ret Outcome of SafeUrl because LinkIssue =
  when call Urls.resolve url(reference: reference, against: base)
    is imperfect with issue then
      return imperfect with Unresolvable with issue
    is perfect with resolved then
      when call safe url(from: call Urls.render url(value: resolved))
        is perfect with safe then
          return perfect with safe
        is imperfect with issue then
          return imperfect with NotDocumentSafe

def explain(issue of LinkIssue) ret String =
  when issue
    is NotDocumentSafe then
      return "not an https document"
    is Unresolvable with detail then
      when detail
        is Urls.ResolveUrlIssue.OpaqueBase then
          return "base has no path hierarchy"
        is Urls.ResolveUrlIssue.Invalid with reason then
          when reason
            is Urls.UrlIssue.InvalidScalar with position then
              return call concatenate(left: "invalid character at ", right: call Strings.render natural(value: position's at's value, base: Strings.NumberBase.Decimal))
            is Urls.UrlIssue.MalformedEscape with position then
              return "malformed percent escape"
            is Urls.UrlIssue.ExpectedAuthority then
              return "expected // after the scheme"
            is Urls.UrlIssue.EmptyHost then
              return "empty host"
            is Urls.UrlIssue.HostTooLong then
              return "host too long"
            is Urls.UrlIssue.InvalidHost then
              return "invalid host"
            is Urls.UrlIssue.InvalidIpv4 then
              return "invalid IPv4 address"
            is Urls.UrlIssue.InvalidIpv6 then
              return "invalid IPv6 address"
            is Urls.UrlIssue.InvalidPort then
              return "invalid port"
            is Urls.UrlIssue.EmbeddedCredentials then
              return "credentials in url"
            is Urls.UrlIssue.UnsupportedScheme then
              return "unsupported scheme"

def report(reference of String, base of Urls.Url) ret String =
  when call document link(reference: reference, base: base)
    is perfect with safe then
      return call url text(value: safe)
    is imperfect with issue then
      return call explain(issue: issue)

def main() ret String =
  when call Urls.parse url(from: "https://docs.example.org/guide/intro.html")
    is imperfect with issue then
      return "invalid base"
    is perfect with base then
      let references be ["../api/v2?x=1", "http://other.example/", "https://user:secret@example.com/", "https://example.com/a b"]
      let lines be from references as reference
        then transform each to call report(reference: reference, base: base) as line
      return call Strings.join strings(in: lines, separator: "; ")
```

**Headers and cookies — construction, round trip and rejection.** Expected
output:
`session=abc123; theme=dark | session, theme | value invalid at 1 | content-type | name invalid at 7`.
The cookie header is rendered and parsed back to the same two cookies; a value
with a space is rejected at the space; a header name is stored lowercase; a
name with a space is rejected at the space.

```rava
domain Example4
import Rava.Http as Http
import Rava.String as Strings

type SessionIssue is either
  InvalidCookie with Http.CookieIssue
  or UnreadableHeader with Http.CookieHeaderIssue

def session header(id of String) ret Outcome of Http.HeaderValue because SessionIssue =
  when call Http.cookie(name: "session", value: id)
    is imperfect with issue then
      return imperfect with InvalidCookie with issue
    is perfect with session then
      when call Http.cookie(name: "theme", value: "dark")
        is imperfect with issue then
          return imperfect with InvalidCookie with issue
        is perfect with theme then
          return perfect with call Http.cookie header(from: [session, theme])

def cookie names(in header of Http.HeaderValue) ret Outcome of String because SessionIssue =
  when call Http.parse cookie header(from: header)
    is imperfect with issue then
      return imperfect with UnreadableHeader with issue
    is perfect with cookies then
      let names be from cookies as cookie
        then transform each to call Http.cookie name(of: cookie) as name
      return perfect with call Strings.join strings(in: names, separator: ", ")

def position(of detail of Strings.UnexpectedScalar) ret String =
  return call Strings.render natural(value: detail's at's value, base: Strings.NumberBase.Decimal)

def check value(text of String) ret String =
  when call Http.cookie(name: "session", value: text)
    is perfect with cookie then
      return "valid value"
    is imperfect with issue then
      when issue
        is Http.CookieIssue.InvalidName with detail then
          return call concatenate(left: "name invalid at ", right: call position(of: detail))
        is Http.CookieIssue.InvalidValue with detail then
          return call concatenate(left: "value invalid at ", right: call position(of: detail))

def check name(text of String) ret String =
  when call Http.header name(from: text)
    is perfect with name then
      return call Http.header name text(value: name)
    is imperfect with issue then
      when issue
        is Http.HeaderNameIssue.InvalidScalar with detail then
          return call concatenate(left: "name invalid at ", right: call position(of: detail))

def main() ret String =
  when call session header(id: "abc123")
    is imperfect with issue then
      return "invalid session cookie"
    is perfect with header then
      when call cookie names(in: header)
        is imperfect with issue then
          return "unreadable cookie header"
        is perfect with names then
          let parts be [call Http.header value text(value: header), names, call check value(text: "a b"), call check name(text: "Content-Type"), call check name(text: "Content Type")]
          return call Strings.join strings(in: parts, separator: " | ")
```

## Deliberately not in this cut

- **A conversion operation between `Url` and `SafeUrl`.** `safe url(from:
  render url(value:))` is the conversion, through the only validator, and the
  reverse is `parse url(from: url text(value:))` for an HTTPS `SafeUrl`; a
  relative application path (`/reports/x`) is `RelativeReference`, as it has
  no scheme. A dedicated operation would be a second path into the document
  profile to keep in step with Design 27.
- **The `file` scheme, embedded credentials and a `user info` component.**
  Decision 4; a `file` profile needs its own design and credentials belong to
  grants.
- **`Set-Cookie`, cookie jars and domain matching.** Decision 11; HTTP-date
  rendering and the public suffix list are their own data contracts.
- **Header values from received bytes, `obs-text`, structured field values (RFC
  8941), media-type parsing (`Content-Type`) and message framing.** the HTTP client reads
  messages and owns their byte-level tolerances; media types are a protocol value
  a later cut of this unit can add beside headers.
- **Domain display (`ToUnicode`), confusable detection and IP address types.**
  A Unicode host display is a presentation decision with homograph risk, and
  typed addresses arrive with the socket package's DNS and sockets; `Host` keeps ASCII text
  so that both can build on it.
- **Bounded URL lengths below the String ceiling.** No protocol fixes one;
  the HTTP client's request limits and Design 27's 4,096-byte document limit stay with
  their owners.
- **Lenient parsing modes and a "URL from user input" repair.** A program that
  wants the browser's repairs trims, replaces `\` and encodes explicitly with
  the operations here, and sees each repair in its own code.
- **A `Failure<E,C>` context.** The families carry their positions; a caller
  adds a source line through Design 55's record when the evidence projectors ship.

## Changes to earlier records

Changes 1, 2 and 3 are Unicode 16 with the pin, its stated reach into every feature that handles
URLs, and the test data. Change 4 is LIBRARY's:

1. **[Design 52](52-text-and-unicode-contracts.md), the Unicode identity.** UTS 46
   host conversion joins Design 52's Unicode 16.0.0 identity. `Cargo.lock` pins
   `idna_adapter` 1.2.1, `icu_normalizer` 2.0.1, `icu_normalizer_data` 2.0.0,
   `icu_properties` 2.0.2, `icu_properties_data` 2.0.1 and `icu_collections`
   2.0.0 (decision 14), and the pin moves whenever Design 52's does.
2. **The pin's reach: [Design 27](27-html-markdown-and-jsx.md),
   [Design 30](30-provider-authority-and-transport.md) and every other `url`
   user.** A host containing a scalar assigned only in Unicode 17.0.0 becomes
   invalid in `safe url`, provider endpoints, mail recipients, the HTTP and SMTP
   clients and language server document URIs, as decision 14 lists. Designs 27
   and 30 gain header notes saying so.
3. **Design 52's data manifest.** `IdnaTestV2.txt` of Unicode 16.0.0 joins the
   `inputs` of `stdlib/unicode/inputs.json` as a deliberate download of 775,810
   bytes, and the data-manifest digest changes.
4. **LIBRARY.md §8 and §10.** §8 gains one sentence: a `SafeUrl` is obtained
   from a `Url` through `safe url` over its rendered text. §10 names the
   provider origin as the text `origin(of:)` returns, with no change of rule.

## Consequences

| Location | Change |
| --- | --- |
| `docs/spec/v0.1/STANDARD-LIBRARY.md` | New sections for `Rava.Url` (26 operations, the strict-parse rules, the encode sets, form encoding, normalization, the host bounds) and `Rava.Http` (9 operations, the field and cookie grammars); the limits paragraph records `HostTooLong`, the 1,000-scalar label cap and the host-conversion charge; the Unicode paragraph records that host conversion follows UTS 46 on the same Unicode 16.0.0 data. |
| `docs/spec/v0.1/LIBRARY.md` | §8 and §10 as listed under Changes to earlier records. The bundled-library listing is Design 75's. |
| `docs/spec/v0.1/SPECIFICATION.md` | No rule changes. R055's "secrets remain references" is the reason `Url` has no credentials. |
| `docs/design/27-html-markdown-and-jsx.md`, `30-provider-authority-and-transport.md` | Header notes pointing here for the general URL value and for the Unicode 16.0.0 host data: their validators keep their rules, and from the pin on they reject hosts containing a scalar assigned only in Unicode 17.0.0. |
| `stdlib/Rava/Url.rava`, `stdlib/Rava/Http.rava` | Public types and wrappers; the eleven ordinary definitions carry real bodies. |
| `stdlib/modules.json` | Two entries, each with dependency `Rava.String` (Design 75 decision 9). |
| `stdlib/bridge-signatures.json` | Two schema-3 module entries: `Rava.Url` at 267–281 and `Rava.Http` at 282–290, the four `tagged root` opaque type entries and the public records and variants of Shape. |
| `stdlib/bridge-dependencies.json`, `stdlib/bridge-sources.json` | The twelve rows of Shape; the sources `url.rs` and `http.rs`. The bridge digest changes. |
| `stdlib/unicode/inputs.json`, `stdlib/unicode/16.0.0/idna/IdnaTestV2.txt` | The `IdnaTestV2.txt` input row and file. The data-manifest digest changes. |
| `Cargo.lock`, `crates/rava-runtime/Cargo.toml` | Decision 14's pin as exact-version direct dependencies of `rava-runtime`, the `icu_*` ones without default features, and direct dependencies on `url`, `percent-encoding` and `form_urlencoded` at their locked versions. The six version changes apply to the whole workspace. |
| `crates/rava-core/src/collections.rs`, `metadata.rs` | `CollectionOp` variants for the 24 codes (Design 75); `validate_operation` checks the `Rava.Url.*` and `Rava.Http.*` nominal carriers, `Bytes` and `Pair<String,String>` lists where Design 72 has not already added them. No entry in Core's shape table. |
| `crates/rava-runtime/src/` new `url.rs`, `http.rs` | Kernels with the annex's costs: the root readers `url_root` and `http_root`, the strict pre-scan and positioned decoders, the `url` parser with its syntax-violation callback mapped to `UrlIssue`, the authority bound and the host-conversion charge before the parser, the roots built directly at the construction charges of decision 13, the encoders over `percent-encoding` and `form_urlencoded`, the header and cookie grammars. |
| `crates/rava-compiler` | Registers the four opaque types from their bridge entries while linking their module (Design 75 decision 6). |
| `crates/rava-reference`, `crates/rava-codegen` | Dispatch of the 24 codes through the shared kernels. |
| `crates/rava-stdlib`, `tools/check_stdlib.py` | Payload includes the two sources; catalog and bridge identities regenerate. |
| `rava.lock` files with `[standard]` admission (schema 2) | Bundle, bridge and data-manifest identities change; existing locks report `E_LOCK_STALE` until `rava lock`. The `profiles` map is unchanged. |
| The capability map | NET-03 records the surface as designed, then implemented, then qualified. |
| The diagnostic catalog | No change: no new diagnostic codes; the faults are `String bytes`, `String scratch bytes` and `managed value bytes`, whose defaults live in STANDARD-LIBRARY.md and whose host settings are those of Design 75 decision 5. |
| A protocol-values guide (new) | Guide with the four programs, the strict-parse table and the RFC profile fixtures of test 2. |
| `examples/packages/protocol-values/` | The stub package with the stub modules and the wrong-label manifest removed: the four programs and the workaround as a package with `[standard] modules = ["Rava.Url", "Rava.Http", "Rava.String"]`. |
| Tests | New `crates/rava-runtime/tests/standard_url.rs` and `standard_http.rs`; `crates/rava-compiler/tests/standard_library.rs` admission and intrinsic-refusal cases; reference/native parity fixtures and the retained RFC profile fixtures under `tools/verification/fixtures/url-*.json`. |

## Tests

Each test names the decision it checks. Every semantic case runs through the
reference runner and a native executable and compares complete values (Design
51 §3); every cost case records ticks, allocations and peak managed bytes for
doubling sizes as Design 53 requires.

1. **Modules (1).** Each module admits alone and together; admitting `Rava.Url`
   admits `Rava.String`; `_rava_url_parse_url` spelled in project code, in a
   copied `Rava.Url` source and as a function value is refused; a project
   domain `Rava.Http` without admission resolves to the project source;
   standalone import works without a manifest.
2. **RFC profile fixtures (3, 5, 9).** The WHATWG `urltestdata.json`
   (retained at its commit hash) run through `parse url` and `resolve url`:
   every entry whose input contains a scalar decision 3 rejects, a malformed
   escape, credentials or the `file` scheme is the stated typed failure; every
   other entry with `failure: false` gives exactly the expected `href`,
   `protocol`, `hostname`, `port`, `pathname`, `search` and `hash`, except the
   hosts that fail DNS lengths, which are `InvalidHost`; every entry with
   `failure: true` is imperfect with the mapped case; an entry whose `base`
   Rava rejects (a `file:` base, or one containing a scalar decision 3
   rejects) is asserted as that base's typed failure and its input is not
   run. The RFC 3986 §5.4 normal
   and abnormal resolution examples against `http://a/b/c/d;p?q`. The RFC 3986
   §6.2.2 normalization examples through `normalized url`. The fixtures are
   retained with the design and rerun on every Unicode or crate update.
3. **Round trips (3, 6, 7, 8, 9, 11).** For a corpus of canonical texts, `parse
   url` then `render url` is the identity; for every parsed value, rendering
   then parsing is equal; `decode form` of `encode form` and `percent decode
   string` of `percent encode string` (each set) are identities over Strings
   containing every ASCII byte, NUL, non-ASCII, `%`, `+`, `&`, `=`, `\` and
   empty values; `parse cookie header` of `cookie header` is the identity over
   quoted and unquoted values; `normalized url` is idempotent and its result
   parses to itself; for every HTTPS `SafeUrl` `s` of Design 27's corpus,
   `parse url(from: url text(value: s))` is perfect, while `safe url(from:
   "https://a/<b>")` is perfect and `parse url` of the same String is
   `InvalidScalar` at 10.
4. **Strict parsing (3, 4).** Leading and trailing spaces, an interior tab, a
   newline, NUL, `"`, `<`, `>` and `\` each report `InvalidScalar` at their
   scalar index; `%zz`, `%2`, a `%` at the end report `MalformedEscape` at the
   `%`; `https:example.com`, `http:/x` and `https:///x` are
   `ExpectedAuthority` (the third is a recorded violation the parser would
   otherwise repair to `https://x/`); `https://` and `https://#f` are
   `EmptyHost`; `https://a:99999/`, `https://a:x/` are `InvalidPort`;
   `https://u:p@a/`, `https://u@a/`, `https://@a/` and `https://a@b@c/` are
   `EmbeddedCredentials`; `file:///etc/hosts` and `FILE:x` are
   `UnsupportedScheme`; `example.com/x` is `RelativeReference`;
   ``https://a/^|{}`[]'`` gives ``https://a/^|%7B%7D%60[]'``;
   `HTTPS://EXAMPLE.COM:443` gives `https://example.com/`;
   `https://a/b/%2E%2E/c` gives `https://a/c`; `https://a/%c3%a9` gives
   `https://a/%c3%a9`, is not equal to the parse of `https://a/%C3%A9`, and
   `normalized url` of it gives `https://a/%C3%A9`.
5. **Hosts (5, 13).** `例え.jp` gives `xn--r8jz45g.jp`; `ExAmPlE.com.` keeps its
   trailing dot; a label of 64 bytes, a total of 254 bytes, `a..b`, one label
   of 1,001 non-ASCII scalars and `foo://a^b` are `InvalidHost`; a 63-byte
   label, a 253-byte total and one label of 1,000 non-ASCII scalars pass; an
   authority text of 1,025 scalars, with and without a `u:p@` prefix, is
   `HostTooLong` before conversion and before `EmbeddedCredentials`; an
   authority of 1,024 scalars made of one label of 1,000 `例` and ASCII labels
   is charged exactly 1,048,576 conversion ticks and is `InvalidHost` by label
   length (Punycode never shortens a label, so no 1,024-scalar host of letters
   passes the DNS lengths); an authority of 1,024 scalars of which 1,021 are
   U+00AD, ignored by UTS 46, around `a.b` converts to `a.b` and passes; an
   ASCII authority without `xn--` is charged no conversion ticks;
   `[::1]` gives `[::1]`, `[::ffff:1.2.3.4]` gives `[::ffff:102:304]`,
   `[1::]` gives `[1::]` and `[0:0:0:0:0:0:0:1]` gives `[::1]`; `1.2.3` gives
   host `1.2.0.3`, `0x7f.1` gives `127.0.0.1`, `256.1.1.1` and `1.2.3.4.5` are
   `InvalidIpv4`; `foo://Ex%41mple` keeps the opaque host `Ex%41mple`; the
   Unicode 16.0.0 `IdnaTestV2.txt` entries with the crate's configuration
   agree with the kernel, and U+323B0 followed by `.jp`, a scalar assigned
   only in Unicode 17, is `InvalidHost`.
6. **Construction (6).** `append path segment` on `https://a/`, `https://a`,
   `https://a/v1/` and `https://a/v1` with `x`, `""`, `a b`, `a/b`, `%`, `\`
   and `é`; `.` and `..` are `DotSegment`; `mailto:x` is `OpaquePath`; `append
   query parameter` on absent, empty and nonempty queries; `replace query
   parameters` with `[]` removes the query; `replace fragment` with absent,
   `present with ""` and a value containing `#` and `%`; the parsed-back laws of
   decision 6 hold for every case.
7. **Forms and percent codecs (7, 8).** `a=1&&b=2&c` gives
   `[("a","1"),("b","2"),("c","")]`; `=b`, `a=b=c`, `a+b=c%2Bd`; `%FF` is
   `MalformedUtf8` at its index and `%C3` followed by `é` at the `%`; `%zz` is
   `MalformedEscape`; `+` decodes literally in `percent decode`; each set
   encodes exactly its listed bytes and nothing else, with uppercase digits;
   `Component` of `é` is `%C3%A9`.
8. **Headers and cookies (10, 11).** Every `tchar` is accepted in a name and
   every other ASCII scalar, space and a non-ASCII scalar are rejected at their
   index; names lowercase; `""` is rejected at 0; values accept tab and every
   scalar 0x20–0x7E, reject CR, LF, NUL, DEL, U+0080 and leading or trailing
   space or tab at the index; cookie values with `;`, `,`, space, `"` inside,
   `\`, a lone opening quote and a valid quoted value; `parse cookie header` of
   `a=1; b=2`, `a=1;b=2`, ` a=1 ;  b=2 `, `a=1;;b=2` (`MissingEquals`), `a`
   (`MissingEquals`), `a=1; =2` (`InvalidName`), `a=1; b=c d` (`InvalidValue`),
   each with its index.
9. **Opaque roots and Rava parity (12).** The eleven ordinary definitions agree
   with an independent kernel oracle on the corpus of tests 2–7; the bundled
   sources contain no empty placeholder bodies (Design 56 §4). For each of the
   four types, a root with the wrong tag, the wrong arity or a non-String
   element is `InvalidKind` at the root reader, and so are a `SafeUrl` root
   passed as `Url`, a `HeaderValue` root passed as `HeaderName` and a `Url` root
   whose text does not reparse. Equal and unequal values compare the same on
   both engines and after task transfer, and each type is unknown to a program
   that does not admit its module.
10. **Exhaustion before work (13).** A 1,048,576-byte input of non-ASCII path
    scalars faults on `String bytes` before any managed allocation and before
    any output tick, with no managed result and the input unchanged; a
    1,048,576-byte ASCII URL parses with exactly `2b + o + c` recorded ticks;
    `resolve url` of a 1,048,576-byte reference made of `./` repeated, against a
    base of 1,048,562 bytes ending in `/?a`, succeeds with exactly its formula's
    ticks and no work fault; `resolve url` of the reference `//例え.jp/`
    followed by 1,048,553 `a` (an authority of 5 scalars charged 25 ticks, a
    result of exactly 1,048,576 bytes) against an `https` base of 1,048,543
    bytes succeeds; `parse url` of that reference with `https:` prefixed
    succeeds; `cookie` of a 1,048,576-byte name and a 1,048,576-byte value
    succeeds with `2(b_name + b_value) + 27` ticks; with `RAVA_MAX_STEPS` set
    one below a call's ticks, the call faults on `execution step` with the
    inputs intact and no managed result; on the corpus of tests 2–8, every
    kernel call records exactly its input passes, output bytes, conversion
    charge and the construction charge its annex record gives for its result;
    `percent encode` of 1,048,576 bytes of 0xFF faults on `String bytes` before
    any output byte, and of 2,097,152 bytes of `a` faults on `String bytes`
    before any pass; `encode form` whose result is exactly 1,048,576 bytes
    succeeds; the cookie header of 100,000 cookies is charged per cookie and
    completes within the heap budget or faults on it, never slowly.
11. **Adversarial cost (5, 13).** Doubling families for ASCII paths, non-ASCII
    paths, long query strings with `&` only, `%` runs, IPv6 hosts, domains of
    1,024 scalars with maximal distinct letters and with 1,000 ignorable
    scalars, 10,000 relative references against one base, and cookie headers
    of 10,000 pairs. Parsing, encoding and decoding stay linear in input plus
    output; host conversion stays under its charge; the campaign fixes timing
    ceilings per target before measurement.
12. **The examples.** The four programs and the workaround type-check against
    the stub package today, compile in a package with the three modules
    admitted, and print the stated outputs on both engines and both qualified
    targets.
13. **The pin and its reach (5, 14).** `Cargo.lock` holds exactly one version of
    each crate in decision 14's table, at the pinned version, holds
    `icu_provider` 2.3.1 and `icu_locale_core` 2.3.0, and holds neither
    `utf16_iter` nor `write16`; every Shape row matches `Cargo.lock` (Design 75
    test 4) and the `IdnaTestV2.txt` row matches its file. With the host
    U+323B0 followed by `.jp`: `safe url` of `https://` and that host is
    imperfect; a provider endpoint with that host is refused with
    `origin-syntax`; a mail recipient at that domain is `InvalidRecipient`; and
    the transport and SMTP clients answer `Denied` for an origin that bypasses
    grant validation in a test build.
