# Structured media and file output

`../native/json.rava` constructs an exact JSON document and returns its canonical serialization. Run it with `target/debug/rava run examples/native/json.rava` from the repository root. `reference` executes the same checked program through the Rust reference engine.

`json-file.rava` renders a document, encodes UTF-8 and saves `user.json`, returning an `Outcome<WriteReceipt,FileWriteIssue>`. Create `examples/media/data`, then run:

```sh
target/debug/rava run --manifest examples/media/json-file.toml --grant output=writer
```

The save operation creates a new file. A repeated run returns `FileWriteIssue.AlreadyExists`. The manifest grants access only to the example's data directory.

M06-02 adds `html.rava`, `markdown.rava`, `component.rava`, `safe-url.rava` and `ui-conversion.rava`. Run each directly with `rava run examples/media/NAME.rava`.

`report.rava` combines a granted application URL, HTML, Markdown and a JSX component, then persists the rendered document through FileWrite. Create `examples/media/data` and run:

```sh
rava run --manifest examples/media/report.toml --entry Report.main --grant routes=routes --grant output=writer
```

The result is a durable receipt for `data/report.html`. The URL namespace `/reports/` is independent of that filesystem directory. The [markup working guide](../../docs/guides/MARKUP.md) describes all operations and links to the imported-component example. Providers and task scheduling remain the next M06 increments.
