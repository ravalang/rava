# Design 27 — HTML, Markdown and JSX

**Status:** Implemented in Rava 0.0.2. Governing contracts: specification rules R059–R061 and R065–R067 and the native document profiles of `LIBRARY.md`. This record makes those interfaces concrete.

## Problem and scope

JSON and Text already preserve structured immutable values across native and reference execution. HTML, Markdown and JSX still stop at the literal envelope. This design completes their body compilers, context-sensitive interpolation, checked document values, rendering, URL policy and pure component calls. Applications can build a report or interface, render it, and persist it through the existing FileWrite workflow.

A document originates in a source literal, an explicit parser, typed subtree composition, or a pure component function. Empty fragments and empty Markdown are valid. Malformed source produces a source diagnostic; malformed external input returns FormatIssue. Format values have private constructors and immutable managed content. Construction and serialization are pure; URL path approval consumes an explicitly supplied authority without making network or filesystem requests.

## Public interfaces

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

Html, Markdown, Ui and SafeUrl remain distinct nominal opaque values with structural equality and no ordering. Html/Ui root storage uses checked immutable text/element/attribute trees. Ordinary attributes retain text; URL attributes retain validated URL identity. Markdown retains a checked CommonMark event/tree representation, including block and inline structure, code content, link destinations/titles and list properties. It is not stored as an unchecked source string. Private storage may reuse managed DataNode carriers with an exact internal schema; the core and runtime validate that schema before use. Record construction/projection cannot forge or expose private roots. Node/attribute source order is preserved; serialized HTML names are lowercase. The exact normalized shapes and opcodes are recorded below.

## URL authority

`safe url` accepts absolute HTTPS URLs with a host and no embedded credentials. Parse with the existing pinned URL implementation; serialize its canonical form. Reject controls, whitespace at either end, malformed percent escapes, backslashes, protocol-relative URLs and every other scheme before canonicalization. URI delimiters supplied through entity escapes are decoded once before checking; inserted strings are never reinterpreted as entities. Format construction does not fetch a URL.

`ApplicationUrls` is an opaque launch grant for one application URL prefix. A manifest entry uses `kind = "application_urls"`, a nonempty slash-rooted `root` such as `/reports/`, and a positive `maximum_bytes` at most 4096. This root is an application namespace string, never a filesystem directory. The host validates and grants it explicitly; it is passed to the entry function like existing capabilities. Its lifetime and host identity follow the existing grant table. The default host gives no implicit application namespace.

`safe application url` accepts HTTPS through the same validator or a slash-rooted application path under the granted prefix. Reject scheme-relative paths, backslashes, dot/dot-dot path segments including percent-encoded forms, encoded separators, controls, malformed encodings and prefix collisions such as `/reports-elsewhere/`. Paths and optional query/fragment keep their URL meanings. Equality of relative SafeUrl includes its approval namespace where needed to retain provenance. Renderers emit its checked URL text and never turn it into a file path. Invalid, revoked or cross-host grants follow the host's established denied/invalid-authority behavior.

Unadorned HTML source URL literals and `parse html` can use HTTPS. Relative literals require an explicit checked SafeUrl hole; `parse application html` validates relative URLs using the supplied grant. Markdown parsing retains link destinations as data; conversion to Html checks them and returns UnsafeUrl where the selected authority does not cover them. The two application-aware conversions provide the matching explicit path.

## HTML body and profile

Parse well-nested fragments with quoted attributes, text nodes, explicit closing tags and the listed HTML void elements. Normalize HTML names to ASCII lowercase. Empty documents, sibling roots and explicit self-closing nonvoid elements are valid. Reject duplicate attributes after normalization, mismatched/unclosed tags, children/closing tags on void elements, malformed escapes and unsupported declarations. Recognize standard named and numeric character references using a pinned HTML entity table; rendering escapes ampersands, angle brackets and attribute quotes exactly once. Source NUL and malformed Unicode follow an explicitly recorded scalar policy consistent with safe serialized HTML.

The executable safe element set is: a, abbr, address, article, aside, b, bdi, bdo, blockquote, br, caption, cite, code, col, colgroup, data, dd, del, details, dfn, div, dl, dt, em, figcaption, figure, footer, h1–h6, header, hgroup, hr, i, img, input, ins, kbd, label, legend, li, main, mark, menu, nav, ol, p, picture, pre, q, rp, rt, ruby, s, samp, section, small, source, span, strong, sub, summary, sup, table, tbody, td, th, thead, time, tr, u, ul, var, wbr. This profile excludes executable/embedded/foreign/custom elements, forms and active document metadata. It includes the ordinary structural elements needed by CommonMark. Browser tree-repair-sensitive nesting must be validated or explicitly normalized, so render/reparse remains within this typed profile.

Allowed attributes are ordinary textual id/class/title/lang/dir/role, aria-* and data-* (nonempty suffix), and supported per-element data attributes such as alt/width/height, colspan/rowspan/scope, start/reversed/type/value, datetime, open, for, name, disabled/checked/readonly/required/multiple, placeholder, min/max/step, loading/decoding and media. Quoted boolean-attribute spellings remain textual presence in this profile. The exact per-element table is recorded below. `href`, `src`, `cite` and permitted `poster`-style URL attributes use SafeUrl. Reject inline style, on* handlers, srcdoc, srcset, is, XML namespaces, unknown attributes and active redirect/embedding attributes. HTML comments may be discarded as inert syntax with the policy recorded; declarations/processing instructions are unsupported.

A child hole accepts String, Text or Html. Text projects its textual content through the existing plain-text operation. An ordinary attribute hole occupies the entire quoted value and accepts String; URL attributes accept SafeUrl. Source literal URLs use the same validator. A quoted value mixing literal text and a hole is rejected. Hole values are already evaluated lexical bindings; insertion builds nodes directly. `$$` escapes a literal dollar in source templates. External parsed strings retain dollar signs as ordinary data. Source escapes and inserted values do not create new holes.

## Markdown

Use cached `pulldown-cmark = 0.13.4`, pinned exactly, with CommonMark options only. CommonMark 0.31.2 is the profile; optional GFM/table/footnote extensions remain disabled. The official 0.31.2 examples provide an independent fixed corpus. HTML rendering format may normalize insignificant serialization choices while preserving the corpus tree/content semantics. Verify base parsing separately from the explicitly recorded Rava safe-profile decisions.

Raw HTML block/inline events are UnsupportedContent; fenced/indented code and code spans containing markup remain content. Literal unsafe raw HTML is E_FORMAT, external parsing returns imperfect(UnsupportedContent). Markdown links/images retain their syntactically parsed destinations and titles; conversion performs URL approval. Code blocks, lists (including tight/loose), headings, emphasis, strong, blockquotes, reference links, images, autolinks, escapes/entities, hard/soft breaks and thematic breaks are all implemented.

Inline holes accept String or Text as literal content, preserving the surrounding parsed context. A Markdown value is accepted only when the hole is the sole content of a block; its blocks are spliced as typed nodes. Whole-block String/Text values form a textual paragraph. Code-context holes may insert String/Text as literal code content, never Markdown subtrees. Hole positions in URLs, link-reference destinations, titles, fence info or structural delimiters are rejected. External strings have no interpolation. Preserve original-byte ranges even when a parsing adapter uses internal tokens; source/entity content cannot forge a hole token. No string-substitution pass reparses inserted content.

`render markdown` emits a deterministic CommonMark serialization with escaped literal text and suitable code fences. Its render/parse round trip preserves document semantics, including hostile interpolation strings, code delimiters, links, empty blocks and list nesting. A cached compatible serializer may be used with explicit validation of escaping; protect literal text from becoming new markup. Conversion to Html walks the checked AST and uses the same safe HTML construction and URL rules. HTML output is deterministic; roundtrip/shape tests compare intentional serialization normalization explicitly.

## JSX components and construction order

Lowercase tags use the Html profile and produce Ui. Intrinsic child holes accept String, Text or Ui; typed Html enters via `ui from html`. Intrinsic attributes follow HTML insertion typing. A fragment `<>...</>` is a Ui child sequence. `ui fragment(children: ...)` provides the corresponding programmatic operation.

A capitalized component tag `Card` maps to ordinary function name `card` by lowercasing the first ASCII letter. `<Cards.Card>` maps to imported `Cards.card`. This is a syntax-to-name convention; the ordinary resolver then enforces visibility, identity, ambiguity, generic constraints and effect rules. Components are public declared pure functions with this signature:

```rava
public def card(properties of CardProperties, children of List of Ui) ret Ui =
  ...
```

`properties` is a concrete or inferable generic nominal record. JSX attributes construct that record using exactly its declared fields; required, unknown, duplicate and incorrectly typed properties receive their ordinary source diagnostics. Literal quoted properties have String type; entire quoted `${name}` properties use the binding's actual type, including records, exact numbers and pure function values when the declared field accepts them. The reserved children parameter is supplied by the JSX body, not an attribute. A self-closing component receives an empty typed children list. A record with no fields follows the language's existing empty-record restrictions; use a meaningful property record rather than introducing a second record grammar.

Attribute bindings are visited left-to-right; children are constructed left-to-right; then the component is called exactly once with the constructed property record and children. Nested children therefore complete before their enclosing component call; siblings retain source order. Generic inference and captured constants use the same elaborated expressions as ordinary calls. Only pure component signatures are accepted even when the enclosing function has effects. Lexical locals/constants referenced exclusively inside literal holes or components remain in dependency and capture analysis. The named component must retain public identity through package lowering.

Ui stores the realized immutable tree. `render ui` emits its static safe HTML, and `ui to html` supplies the equivalent typed Html. There is no JavaScript evaluation or string event-handler execution. Application hosts may display the tree or the serialization. Interactive event and task bindings need a separate typed host contract; this design documents that boundary and generates no event code or network calls.

## Bounds, ownership and implementation

Check at most 1 MiB source input and 1 MiB rendered output, 128 logical nesting levels, 16,384 expanded nodes/events, 256 attributes per element and 4096 URL bytes. Runtime heap/steps/graph limits remain active. Check expansion before allocation, including nested interpolated subtrees and repeated shared values. Reserve parser scratch against input and available heap before invoking external parser code; guard parser nesting and output writing with checked bounded buffers. Report budget exhaustion as E_LIMIT or bounded runtime fault. Failed operations preserve their inputs and release partial managed allocations. Same-node reuse retains physical sharing where practical and still charges each logical output occurrence.

Use shared pure format modules in rava-format, compiler elaboration and module resolution, normalized roles/operations in rava-core, shared managed runtime operations and the existing native ABI. SourceFragment remains the source of diagnostic positions. Format/profile and component dependencies participate in package interface/lock identities. Catalog entries are available only when executable. The official CommonMark corpus and its attribution are a small test fixture with recorded hashes and size.

## Tests

Each format has parser, source, core/runtime, native/reference and failure tests. Include every allowed insertion type, forbidden contexts, Unicode/CRLF spans, escaped dollars, entity-induced attacks, denied schemes and namespace escapes, malformed AST/ABI roots, resource rollback, shared-depth/output limits, component generic/property/visibility/effect errors, parent/child/sibling evaluation ordering and multi-module capture identity. Test native rendering and FileWrite read-back receipts end to end. Test render/parse roundtrips with adversarial text and all supported Markdown structures. Run the CommonMark 0.31.2 corpus with exact policy classification rather than silently skipping mismatches.

The gate runs a fixed source-native acceptance suite, the affected JSON and Text regressions, and documented complete programs. All three formats and relative URL authority are qualified together.

## Sources

Primary external sources: the CommonMark 0.31.2 specification and its `spec.json`, the pulldown-cmark 0.13.4 documentation, and the WHATWG HTML syntax and URL standards. Dependencies and profiles are pinned and the corpus attribution is stored with the fixture.

## Concrete representation and operation assignments

The implementation uses the existing exact nominal runtime-shape validator and
role33 opaque records for Html, Markdown, Ui, SafeUrl and the internal
MarkupAttribute. Their single private `_root: DataNode` fields carry the schemas
below. ApplicationUrls uses the established `_storage: Int` grant slot, validated
against the launch host on every authority-consuming operation. FormatIssue is a
role35 closed runtime variant with the three nullary cases in the order above.

HTML and Ui roots are arrays of nodes. A text node is `["text", String]`; an
element is `["element", lowercaseName, attributes, children]`. An attribute is
`[lowercaseName, value]`, where value is `["text", String]` or
`["url", canonicalUrl, approvalPrefix]`. SafeUrl uses the latter three-item
array; HTTPS has an empty prefix. Relative values retain the approving prefix.
Only the checked URL operation can create SafeUrl. Internal attribute operations
consume an actual nominal SafeUrl and preserve its validated root. Internal
element operations consume nominal attributes and child documents, then validate
the complete nesting. They cannot accept arbitrary DataNode URL proofs.

Markdown roots are arrays of balanced CommonMark event records. Each record is
an array whose first String is its opcode and whose remaining fields carry
textual data or exact list metadata. The supported opcodes are `paragraph`,
`heading`, `blockquote`, `codeblock`, `list`, `item`, `emphasis`, `strong`, `link`,
`image`, corresponding `end` records, and leaf `text`, `code`, `softbreak`,
`hardbreak`, `rule`. Start records retain heading level, code info, ordered-list
start, and link/image destination/title. Link resolution categories normalize
to resolved destinations. Lists retain paragraph events and hence tight/loose
semantics. Tree validation checks balanced matching ends, legal nesting, exact
field counts/types and all bounds before publishing the nominal root.

Collection ABI assignments: SafeUrl73, SafeApplicationUrl74, UrlText75,
ParseHtml76, ParseApplicationHtml77, RenderHtml78, ParseMarkdown79,
RenderMarkdown80, MarkdownToHtml81, MarkdownToApplicationHtml82, UiText83,
UiFragment84, UiFromHtml85, UiToHtml86, RenderUi87. Internal operations are
HtmlText88, HtmlElement89, HtmlFragment90, MarkupTextAttribute91,
MarkupUrlAttribute92, MarkdownFromNode93, MarkdownRoot94 and UrlLiteral95.
Internal operations remain absent from the public catalog. Each verifies exact
nominal arguments and result, including the internal attribute identity.

The exact ordinary attribute table is:

| Elements | Attributes |
| --- | --- |
| All | id, class, title, lang, dir, role, aria-* and data-* with nonempty ASCII identifier suffix |
| img | alt, width, height, loading, decoding |
| input | type, value, name, disabled, checked, readonly, required, multiple, placeholder, min, max, step |
| td, th | colspan, rowspan, headers |
| th | scope, abbr |
| ol | start, reversed, type |
| li | value |
| time, del, ins | datetime |
| details | open |
| label | for |
| source | type, media, width, height |
| col, colgroup | span |
| data | value |
| a | hreflang, type |

URL attributes are href on a; src on img, input and source; cite on blockquote,
q, del and ins. Input type accepts only inert text/display controls (text,
checkbox, radio, number, range, date, time, email, url, search, tel, password,
hidden, button). Every other attribute is rejected. Comments are discarded.
Source NUL, invalid numeric scalar references and forbidden control characters
are rejected. Literal CRLF/CR normalizes to LF as HTML parsing does; inserted
String scalars remain data, with carriage return serialized as a numeric entity.
Named references use the complete cached web_atoms0.2.6 primary table, with a
required terminating semicolon. Numeric references apply the HTML C1 replacement
table before scalar validation. Unknown or unterminated references are malformed.

Tree validation prevents browser repair: paragraph and inline-only parents
accept phrasing content; lists contain li; dl contains dt/dd; table uses explicit
caption/colgroup/thead/tbody; row groups contain tr and rows contain td/th;
colgroup contains col; no nested anchors, paragraphs, headings, buttons or list
items at the same active context. Whitespace between structural table/list nodes
is permitted. Text and subtree insertion passes the same validation.

Dependencies are pinned to cached pulldown-cmark0.13.4, web_atoms0.2.6 and
url2.5.8. Serializer selection follows escaping/roundtrip tests; source holes are
tracked by source byte ranges, independently from decoded content. No dependency
download is required.

MarkdownFromNode93 consumes `List<DataNode>` event records; MarkdownRoot94
returns that event list. Source compilation concatenates typed event lists and
whole-block Markdown event lists before one balanced-tree validation. This keeps
interpolation structural while allowing block splices. Text events serialize as
numeric references outside code; this preserves punctuation, entities and literal
newlines through CommonMark parsing. The pinned serializer22.0.0 supplies block
and delimiter layout. MarkupAttribute is an internal reserved nominal type.

### Qualified normalization and allocation details

Code spans normalize inserted CRLF, CR and LF to spaces at construction. Nonempty code blocks end with LF, including indented EOF input. SoftBreak events normalize to literal LF text; adjacent text records merge. These rules make equality and serializer roundtrips operate on one normalized tree. The serializer escapes punctuation and significant boundary whitespace, preserves delimiter-adjacent spaces for CommonMark flanking, and selects distinct markers for directly nested emphasis. Consecutive lists retain their own delimiter boundaries and tight/loose paragraph structure.

The primary renderer matches 651 official examples byte for byte. Example 175 differs only in a formatting LF before a raw HTML block inside a list; its exact two outputs are retained by the test. Safe conversion classifies raw HTML separately. Golden comparisons preserve all inline/code whitespace and normalize structural block separators and equivalent URL escaping only.

The compiler lowers HTML/JSX with an explicit enter/leave work stack and flat typed bindings. Attributes are evaluated before children, and child components before their parent call. Constructors reuse immutable child DataNode handles; Html/Ui conversion shares the validated root. Logical traversal limits apply after carrier decoding, whose separate bounds cover the fixed schema overhead. Scratch reservations precede cloning and serialization. Initial LF in pre follows HTML parsing; rendering doubles an initial content LF so browsers retain it.

Empty textual insertions contribute no leaf. Empty emphasis, strong and code-span nodes then disappear, and an empty paragraph disappears. This normalization keeps source-hole documents representable in CommonMark and stable through rendering and parsing. Private Markdown carriers reject NUL; the primary external parser applies CommonMark's NUL replacement rule before carrier validation. Other Unicode scalars retain their value during serialization.
