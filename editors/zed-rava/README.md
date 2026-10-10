# Rava for Zed

This extension is the M07 Zed-first development surface for Rava.

The committed files contain only portable language configuration. `scripts/install-dev`
creates a local standalone Git mirror of `tree-sitter-rava` under `target/m07/zed-dev`
and renders the ignored `extension.toml` with local file URLs.

## Local dogfood

    ./editors/zed-rava/scripts/install-dev

Then use **Zed: Install Dev Extension** and select the printed extension directory.

The structural layer provides `.rava` recognition, highlighting, indentation, outline,
bracket matching, native JSON/HTML/Markdown/JSX injections, Vim text objects,
snippets, and runnable `main` tags without an LSP.

The semantic layer runs `rava-lsp` for diagnostics, hover, definition, completion,
signature help, document symbols, semantic tokens, optional inlay hints, formatting
and the initial safe code actions. See [the editor guide](../../docs/guides/EDITOR.md).

Portable language tasks invoke `rava` from the environment. The local installation
script also prepares ignored `.zed/tasks.json` entries pointing at the built CLI.
It preserves existing personal project configuration. Run/check tasks use the
nearest manifest when present, preserving ordinary package entry and grant checks.

## Verification

The root `cargo xtask verify` command includes `tools/verify_zed.py`: the maintained
96-source corpus, every query family, a conventional Tree-sitter corpus,
runnables/injections, isolated release-manifest preparation, launcher tests and a
locked `wasm32-wasip2` release build. The [root build instructions](../../README.md)
list its pinned prerequisites. Verification uses temporary directories and leaves
personal Zed configuration unchanged.
