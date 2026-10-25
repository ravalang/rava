# HTML, Markdown and JSX in Rava

Rava constructs documents and interfaces as typed immutable values. HTML produces Html, Markdown produces Markdown, and JSX produces Ui. Source literals are checked by the compiler. External strings enter through the corresponding parser and return an Outcome. All three formats run through native executables and the reference executor.

## Build HTML with typed content

```rava
def main() ret String =
  let name be "Lina"
  let status be text"Ready & checked."
  let document be html"""<section><h1>Olá, ${name}!</h1><p>${status}</p></section>"""
  return call render html(value: document)
```

The output is `<section><h1>Olá, Lina!</h1><p>Ready &amp; checked.</p></section>`. String and Text holes create text nodes. A Html value supplies a child subtree. An attribute hole fills the complete quoted value; an ordinary attribute accepts String, while a URL attribute accepts SafeUrl.

Source templates use `$$` for a literal dollar. A String inserted into a hole retains its content, including markup-looking text, entity references and `${...}`. It passes through the renderer's escaping once.

## Check URLs explicitly

```rava
def main() ret Outcome of String because FormatIssue =
  let destination be call safe url(from: "https://example.com/reports")?
  let label be "Open report"
  let document be html"""<a href="${destination}">${label}</a>"""
  return perfect with call render html(value: document)
```

`safe url` validates an absolute HTTPS URL. Relative application paths use `safe application url` with an ApplicationUrls grant. That grant names a URL prefix such as `/reports/` and is supplied explicitly by the application host. It is independent of filesystem paths. The same authority can be supplied to `parse application html` and `markdown to application html` for external documents with relative links.

The HTML profile accepts the structural elements and attributes listed in design 27. It validates nesting, quoted attributes, character references and URL contexts. Unknown or active markup receives a format error. Parsed external input reports MalformedSyntax, UnsupportedContent or UnsafeUrl through FormatIssue.

## Write and render Markdown

```rava
def main() ret Outcome of String because FormatIssue =
  let name be "Lina"
  let document be markdown"""# Report

Prepared for ${name}.

- Collected
- Reviewed
"""
  let rendered be call markdown to html(value: document)?
  return perfect with call render html(value: rendered)
```

The pinned Markdown profile is CommonMark 0.31.2. It supports headings, paragraphs, emphasis, strong text, code, quotes, lists, links, images and line breaks. Raw HTML is excluded from the safe profile; HTML-looking code remains code content. Link destinations are checked when converting to Html.

An inline String or Text hole supplies literal content. A whole-block Markdown hole inserts its block tree. Code-context holes accept textual values. URL destinations, link titles and code-fence information remain format syntax rather than insertion positions.

`parse markdown` parses external content. `render markdown` serializes its typed structure back to CommonMark, escaping inserted content so it retains its meaning when parsed again. HTML conversion uses `markdown to html`, or its application-authorized counterpart for relative paths.

## Compose JSX components

```rava
type CardProperties has
  title of String

public def card(properties of CardProperties, children of List of Ui) ret Ui =
  let title be properties.title
  let content be call ui fragment(children: children)
  return jsx"""
    <section>
      <h2>${title}</h2>
      ${content}
    </section>
  """

def main() ret String =
  let heading be "Your report"
  let view be jsx"""
    <Card title="${heading}">
      <p>Ready for review.</p>
    </Card>
  """
  return call render ui(value: view)
```

`Card` resolves to the public function `card`. An imported `<Cards.Card>` resolves to `Cards.card`. The function's property record defines the names and types that the JSX element accepts. Quoted literal properties are Strings; a complete `${binding}` property supplies that binding's type. The children parameter receives an ordered List of Ui.

Properties and children are constructed in source order, and the component is then called once. Nested child components finish before their parent. Every component function is pure. Missing properties, wrong types, private functions and effectful components receive source diagnostics.

Lowercase elements use the same structural profile as HTML. `<>...</>` creates a fragment; `ui fragment` creates one from a List. `ui text` creates textual content, and `ui from html` explicitly inserts a Html document into the Ui model. `ui to html` and `render ui` expose the realized static document.

## Keep document types explicit

```rava
def main() ret Bool =
  let document be html"""<p>Ready &amp; checked.</p>"""
  let view be call ui from html(value: document)
  let recovered be call ui to html(value: view)
  return document is recovered
```

Html, Markdown and Ui have separate identities. Conversion operations make the intended representation explicit. Applications can persist rendered Strings through `encode utf8` and FileWrite, receiving the same checked WriteReceipt as other saved content.

## Host integration and limits

A host may display the rendered HTML or consume the typed Ui result through its application interface. Event and task bindings belong to explicit host contracts; static tree construction emits no JavaScript handlers and makes no network requests.

The format profile bounds source and rendered output to one MiB, logical nesting to 128, expanded nodes/events to 16,384, attributes per element to 256 and URL text to 4,096 bytes. Runtime memory and execution budgets also apply. Shared content retains its managed lifetime, while every expanded occurrence counts toward output and traversal limits. Failed construction preserves input values and releases partial allocations.

[The library contracts](../spec/v0.1/LIBRARY.md#8-native-document-profiles) define the complete safe profile, URL authority, component naming and insertion contracts.

## Run the examples

Run `rava run examples/media/html.rava`, `rava run examples/media/markdown.rava` and `rava run examples/media/component.rava`. The other standalone examples are `safe-url.rava` and `ui-conversion.rava` in the same directory. Use `rava reference` in place of `rava run` to compare execution engines.

For imported components, run `rava run --manifest examples/packages/markup/rava.toml --entry App.main --locked`.

The complete report combines all three document types with URL authority and durable file persistence. Create `examples/media/data`, then run `rava run --manifest examples/media/report.toml --entry Report.main --grant routes=routes --grant output=writer`. It writes `report.html` under that directory. The manifest's `/reports/` root is a URL namespace; `data` is the separate FileWrite directory. Save is create-only, so a second execution returns AlreadyExists and preserves the existing report.

Code-span holes normalize CRLF, CR and LF to spaces during construction, matching CommonMark code spans. Code blocks retain line breaks and end nonempty content with LF, including an EOF-terminated source line. Adjacent textual events and soft breaks normalize into textual content. Rendering preserves that normalized document through parsing.

Empty inline insertion contributes no text; empty emphasis, strong, code spans and paragraphs are removed during CommonMark normalization.

## Joining checked documents

Use `+` or `plus` between values of the same type. Markdown joins complete blocks;
Html and Ui join fragments in reading order. They add no wrapper elements and
keep the existing escaping and URL checks. Different types need an explicit
conversion, and JSON has no `+` operation.

```rava
def main() ret String =
  let greeting be html"""<p>Hello</p>"""
  let ending be html"""<p>Goodbye</p>"""
  return call render html(value: greeting + ending)
```

Text joins characters while retaining the original pieces' metadata:
`text"Hello, " + text"Ana"` projects to `Hello, Ana`. For a collected list, import
`Rava.Text` and call `join text(from: pieces)` once. It retains empty pieces'
metadata too. The existing Text size and depth budgets apply; repeated binary
joins are intended for short expressions. `compose text` remains available when
separate sections or an explicit language policy are wanted.
