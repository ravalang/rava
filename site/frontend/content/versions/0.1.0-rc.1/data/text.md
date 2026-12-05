# Structured Text in Rava

Structured Text represents human-oriented content together with language, annotations, provenance, and composition metadata.

Text represents human-oriented content with a tree, a language tag, annotations and provenance. String represents a Unicode scalar sequence. Use Text to preserve document structure and context; use `plain text` when a caller needs its textual content as a String.

## Plain content

```rava
def main() ret String =
  let message be call make plain text(from: "Olá, Lina!")
  return call plain text(from: message)
```

This produces `Olá, Lina!`. `text"Olá, Lina!"` constructs the same value. Both forms use language `und`, one paragraph containing the supplied text, and empty annotation and provenance lists. Newlines, Unicode characters and text resembling markup retain their literal content.

## Paragraphs, spans and metadata

```rava
def main() ret Outcome of String because TextIssue =
  let emphasis be TextInline.Span with TextSpan {
    children: [TextInline.Literal with "ready"],
    annotations: [TextAnnotation { name: "emphasis", value: "true" }]
  }
  let document be call make text(
    content: [
      TextBlock.Paragraph with [TextInline.Literal with "Your report is ", emphasis],
      TextBlock.Paragraph with [TextInline.Literal with "Three sections checked."]
    ],
    language: "EN",
    annotations: [TextAnnotation { name: "purpose", value: "review" }],
    provenance: [TextProvenance {
      source: "meeting-notes",
      operation: "compose",
      reference: present with "report-42"
    }]
  )?
  return perfect with call plain text(from: document)
```

The resulting String contains two paragraphs separated by two LF characters. The language is stored as `en`. The annotations and provenance remain available on the Text value, while its plain-text projection contains only the textual leaves.

A paragraph joins its inline children in order. `TextInline.LineBreak` adds one LF. A span preserves its children and annotations. An empty paragraph contributes an empty paragraph; an empty document contributes no paragraphs. These two trees have the same empty plain-text projection and remain distinct structured values.

The fields `content`, `language`, `annotations` and `provenance` are readable. The checked `make text` operation creates the Text root and returns an Outcome. Supporting nodes and metadata use ordinary record and variant construction.

## Combine documents explicitly

```rava
def main() ret Outcome of String because TextIssue =
  let left be call make text(
    content: [TextBlock.Paragraph with [TextInline.Literal with "Olá"]],
    language: "pt-AO", annotations: [], provenance: []
  )?
  let right be call make text(
    content: [TextBlock.Paragraph with [TextInline.Literal with "Hello"]],
    language: "en", annotations: [], provenance: []
  )?
  let combined be call compose text(
    first: left, second: right,
    policy: TextLanguagePolicy.PreserveEach
  )?
  return perfect with call plain text(from: combined)
```

Composition retains both inputs as ordered sections. The example projects to `Olá`, two LF characters, then `Hello`. Each section retains its language and metadata. The new root uses `und` because its child languages differ; its own annotation and provenance lists are empty.

`TextLanguagePolicy.RequireSame` requires matching normalized language tags and returns `TextIssue.LanguageConflict` with the two tags when they differ. `PreserveEach` accepts both tags and preserves their section boundaries. Neither operation merges paragraph content. A section contributes the paragraphs inside it, with the same two-LF separation used throughout the document.

## Validation and equality

Language tags follow the fixed well-formed language-tag syntax and are stored in ASCII lowercase. Use `und` explicitly for unspecified language. An empty or malformed language returns `TextIssue.InvalidLanguage`.

Annotation names contain between one and 128 Unicode scalars and exclude control characters. Values retain ordinary Unicode content. Provenance source and operation contain between one and 256 scalars; a present reference contains between one and 4,096. These identifying fields exclude control characters. Invalid metadata produces `InvalidAnnotation` or `InvalidProvenance`.

Text equality compares structure and metadata, including list order and duplicates. Two documents with the same plain text may differ in paragraph structure, annotation or provenance. Compare their `plain text` projections when content-only equality is appropriate.

## Resource limits

The Text profile limits nesting to 128, logical content and metadata traversal to 16,384 nodes, aggregate content/metadata UTF-8 to one MiB, and projected output to one MiB. Shared sections retain managed storage sharing while their logical occurrences count toward traversal and output limits. Operations check allocation budgets and preserve input values when construction fails.

## Display and runnable examples

Default Text display uses the plain-text projection inside the existing quoted, escaped value format. This retains the preceding implementation's visible behavior for plain literals. Returning `plain text` as a top-level String prints the actual content and line breaks.

Runnable examples: [plain text](../../examples/native/text-plain.rava), [annotated paragraphs](../../examples/native/text-structured.rava), and [composition](../../examples/native/text-compose.rava). The [Text package example](../../examples/packages/structured-text/rava.toml) exports a Text-producing module function and reads its language from another module.
