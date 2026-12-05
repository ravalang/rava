# Editing Rava in Zed

Rava's Zed extension combines Tree-sitter structure with the compiler-backed `rava-lsp` language server. Tree-sitter provides syntax structure, while the language server provides compiler-owned information such as diagnostics, hover, definitions, completion, signature help, document symbols, semantic tokens, occurrence highlighting, formatting, and optional inlay hints.

## Install the development extension

From a Rava source checkout, run:

```sh
./editors/zed-rava/scripts/install-dev
```

Then open Zed and choose **Zed: Install Dev Extension**, selecting:

```text
editors/zed-rava
```

The extension build uses Rust 1.96.0 and requires the `wasm32-wasip2` target:

```sh
rustup target add --toolchain 1.96.0 wasm32-wasip2
```

If `rava` and `rava-lsp` are already on `PATH`, the extension can use them directly. You can also set `lsp.rava-lsp.binary.path` in Zed when the language server lives somewhere else.

The extension follows Zed's [language-server configuration](https://zed.dev/docs/extensions/languages#language-servers) and [semantic-token mapping](https://zed.dev/docs/extensions/languages#syntax-highlighting-with-semantic-tokens).

## What the language server understands

Open editor buffers take precedence over disk content. Closing a buffer returns the module to its file on disk. A module may exist entirely as an unsaved open buffer while you are editing it. Missing modules produce diagnostics.

Editor analysis never runs a Rava program and does not rewrite package locks.

Completion uses checked declarations and lexical scope. Depending on context, it can offer:

- remaining argument labels;
- visible local values;
- record fields;
- public imported members;
- effects and capability values;
- narrative vocabulary.

When a parameter has an expected type, compatible values rank ahead of unrelated suggestions. Phrase completions replace the phrase already being typed.

Hover, definitions, semantic tokens, and signature help all come from the same checked source model used by the compiler.

## Semantic occurrence highlighting

Selecting a resolved name highlights its declaration and occurrences in the current document.

Different bindings with the same spelling remain separate. Shadowed names, equal parameter names in different functions, and equal field names on different types are not merged. Call labels follow the parameter they resolve to, including labels whose local parameter name differs.

When the current edit cannot be checked successfully, semantic occurrence highlights are cleared until analysis succeeds again.

The extension does not install a theme. Highlight colors follow the active Zed theme.

After rebuilding `rava-lsp`, run **editor: restart language server** from Zed's command palette.

## Inlay hints

Inferred types, generic arguments, query row types, and effect hints can be enabled with:

```json
{
  "lsp": {
    "rava-lsp": {
      "initialization_options": { "inlayHints": true }
    }
  }
}
```

Hints are disabled by default. Written type annotations and ordinary argument labels are not repeated as inlay hints.

## Code actions and tasks

The language server can offer focused code actions when the compiler can determine the change uniquely. Current actions include formatting a document, inserting a uniquely determined argument label, and qualifying a constructor when exactly one candidate is valid.

Run and check tasks discover the nearest `rava.toml` manifest. Standalone files use the ordinary file commands.

## Protocol and limits

`rava-lsp` speaks JSON-RPC over standard input and output. LSP positions use UTF-16 coordinates, while the compiler retains original UTF-8 byte offsets internally.

The server accepts up to 256 open documents and protocol messages up to 16 MiB. Its analysis cache is bounded and uses deterministic least-recently-used eviction. Identical source bytes can reuse parsing, formatting, and checked analysis.

An edit checks the package represented by the current workspace state. Private changes preserve unaffected importer information when public interfaces and import edges do not change. Failed revisions publish current diagnostics while the last successful semantic index remains available only as a cache baseline.
