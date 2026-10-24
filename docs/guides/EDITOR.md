# Editing Rava in Zed

Rava's extension combines Tree-sitter structure with the compiler-backed
`rava-lsp` server. The structural layer works immediately. The server adds live
diagnostics, hover, definitions, formatting, completion, signature help, document
symbols, semantic tokens, semantic occurrence highlights and optional inlay hints.

## Local installation

Run `./editors/zed-rava/scripts/install-dev`, then select `editors/zed-rava` in
**Zed: Install Dev Extension**. An already installed development extension can be
rebuilt from Zed's Extensions view. The script builds the CLI, server and extension
offline and records their hashes with the grammar revision and Zed version in
`target/m07/zed-dev/manifest.json`.

The first build needs the pinned `zed_extension_api` dependency set and Rust
1.96.0's `wasm32-wasip2` target. Install the target explicitly for the pinned
toolchain before rebuilding in Zed:

```sh
rustup target add --toolchain 1.96.0 wasm32-wasip2
```

Zed 1.19.2 builds extensions for this target. Its automatic prerequisite setup can
install the target into the default Rust toolchain, while Rava builds with 1.96.0.
The extension has
its own lockfile. Normal repository builds use the root lockfile.

The generated project settings point at this worktree's `rava-lsp`, use LSP
formatting and enable combined semantic highlighting. Generated project tasks
point at the built CLI, so local run/check controls work without changing PATH. Existing personal settings
are preserved: the script replaces only settings carrying its own generated-file
marker. All machine paths and the local extension manifest remain ignored.

Outside this checkout, put `rava` and `rava-lsp` on PATH or set
`lsp.rava-lsp.binary.path` in Zed. The extension follows Zed's
[language-server configuration](https://zed.dev/docs/extensions/languages#language-servers)
and its [semantic-token mapping](https://zed.dev/docs/extensions/languages#syntax-highlighting-with-semantic-tokens).

## Everyday behavior

Open buffers override disk text. A newer full-buffer edit replaces the previous
version. Closing a buffer returns its module to disk input. A mapped module may
exist entirely as an unsaved open buffer. Missing modules produce diagnostics.
Editor analysis never writes package locks or executes a Rava program.

Completion uses current declarations and compiler-owned lexical scopes. It offers
remaining call labels, visible values, record fields, public imported members,
effects, capabilities and narrative vocabulary. A parameter's expected type moves
matching values to the front. Phrase completions replace the phrase already typed.

Keywords are completed for the place the cursor stands: `let`, `return`, `yield`
and `when` at the start of a statement, `call`, `when`, `take`, `perfect with` and
`imperfect with` after `be`, `return` or `yield`, the patterns after `is`, and
`ret`, `requires`, `of` and `because` in a function header. After `call`, accepting
a function writes the whole call, `read file(from: Location, using: FileRead)`, with
the cursor on the first value; Tab moves to the next. Functions of bundled modules
the file does not import yet are offered too, as `Texts.make paragraph text`;
accepting one adds `import Rava.Text as Texts` in its sorted place. Each bundled
module has one alias, which the library's examples and the guides use as well.

Hover shows a function's signature, its summary, when it fails and its first
example. Cmd+hover underlines the whole name, `read file` or
`Strings.trim whitespace`, and Cmd+click opens its definition, in the bundled
library for a library function.

Enter indents the next line after a line that opens a block: a function header
ending in `=`, a line ending in `then`, `otherwise`, `either` or `has`, and a
`when` or `take` head. Any other line keeps the indentation of the line above.
Typing `is`, `has` or `otherwise` at the start of an arm moves it back to the arm
level. The line after a block's last arm stays at the arm's depth, because only
the writer knows which block the next statement belongs to; Shift-Tab moves it
out, and `rava format` lays the file out as written.

While a statement is incomplete, the canonical parser retains preceding syntax
for suggestions. The compiler can infer types for completed bindings in that
prefix. Hover, definitions and semantic tokens use the current successful analysis.
Signature help presents labelled parameters, result and effects in Rava terms.

Selecting a name highlights its declaration and resolved occurrences in the open
document. `Sale` includes written type annotations and construction; lowercase
`sale` bindings form their own groups. Shadowing, other functions' equal parameter
names and other types' equal fields remain separate. Call labels follow their
resolved parameter, including labels with a different internal name. Invalid
edits clear semantic highlights until checking succeeds again.

Zed retains its faint textual matches alongside these semantic occurrences.
Their appearance follows the active theme's `editor.document_highlight` styles.
A restrained override uses 9% grey for text matches and 22% blue for semantic
matches. The extension
installs no theme and the setup script leaves personal colors untouched.
After rebuilding the server binary, run **editor: restart language server** in
Zed's command palette; the extension itself needs no rebuild for this change.

Enable inferred types, generic arguments, query row types and effect hints with:

```json
{
  "lsp": {
    "rava-lsp": {
      "initialization_options": { "inlayHints": true }
    }
  }
}
```

Hints start disabled. Written local type annotations and ordinary argument labels
already provide their information and receive no duplicate hint.

Configured projects select the same explicit host record and manifest row used
by `rava --toolchain FILE --configuration NAME`. Put both settings under `rava`:

```json
{
  "lsp": {
    "rava-lsp": {
      "initialization_options": {
        "rava": {
          "toolchain": "/absolute/path/to/selection.json",
          "configuration": "compact"
        }
      }
    }
  }
}
```

The host record names the admitted catalog, local bindings, input cache and
approved target/profile. `toolchain` is an absolute local path; `configuration`
is optional for a manifest with no named build rows. Each selected project must
have its matching configured lock. Initialization stages the host and every
selected project's locked inputs before replacing the current selection.

Unsaved Application sources keep their current FileId/revision and use the
locked dependency, Standard and Configuration inventory. Their analysis exposes
`local-preview`; unchanged bytes expose `locked`. Preview metadata serves local
editor requests. Published build evidence and native preparation require saved
inputs and a matching lock. Unsaved dependency or manifest changes and changed
host inputs request an explicit refresh, preserving safe local syntax diagnostics.

Send the same values through `workspace/didChangeConfiguration` to refresh:

```json
{"settings":{"rava":{"toolchain":"/absolute/path/to/selection.json","configuration":"compact"}}}
```

Save changed configured inputs, update their lock with the selected toolchain,
then refresh. Successful refresh replaces the complete baseline and clears its
analysis cache. Failure preserves the previous selection and open document
versions. Omitted toolchain settings keep the current selection; an explicit
`{"settings":{"rava":{"toolchain":null,"configuration":null}}}` clears it.

Each folder the editor opens selects its own `rava.toml`. A document in a subfolder that no
selected project includes uses the nearest `rava.toml` above it, up to the opened folder; that
project stays known until its folder is closed. A document no project includes is checked as a
standalone file. A document that was edited with a project whose `[modules]` no longer lists it
cannot be edited until a project lists it again, and the message names that manifest.

The initial code actions format a document, insert a uniquely determined argument
label, and qualify a constructor when exactly one candidate passes the compiler. When a
bundled module is imported but missing from `[standard]`, a quick fix adds it to the
project's `rava.toml`, even though the project cannot be checked until then.
Run and check tasks discover the nearest `rava.toml` and use the normal CLI package
and grant model; standalone files use the ordinary file commands. Task paths pass
through environment variables into a POSIX shell, preserving spaces and shell
characters in filenames.

## Protocol and bounds

`rava-lsp` speaks JSON-RPC over stdin/stdout with UTF-16 positions and full-document
synchronization. Original UTF-8 byte offsets remain the compiler's coordinates.
The server serializes workspace analysis and receives cancellation concurrently;
a cancelled request's result is discarded before publication.

The profile allows 256 open documents and 16 MiB protocol messages. Compiler
source, token, diagnostic and semantic-fact budgets remain in force. Framing,
stale versions, malformed JSON, incomplete edits and regular-file failures have
automated coverage. The cache retains at most 1,024 source entries and 32 analyses with deterministic
least-recently-used eviction. Identical bytes reuse parsing, formatting and checked
analysis. An edit still checks the whole package, then compares public interfaces
and import edges. Private edits retain unaffected importer facts; moved declaration
locations are refreshed. Failed revisions publish current diagnostics and keep the
last successful index only as a cache baseline.

## Formatting files on disk

In-place CLI replacements require a regular file with one hardlink and no final
symbolic link. Replacements preserve ownership, permissions, ACLs and extended
attributes on macOS and Linux. Changed source identity/content and preparation
failures leave that source untouched. Package formatting prepares every changed
module before publishing replacements. `--stdout`, `--check` and editor buffer
formatting retain their read-only behavior. Use `--stdout` when formatting through
a link without replacing it.
