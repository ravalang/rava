# Documentation frontend

This frontend retains the existing documentation content, React components,
styles and assets. Rava code highlighting runs at build time using the same
Tree-sitter parser and query as the Zed extension:

- `../../editors/tree-sitter-rava/`
- `../../editors/zed-rava/languages/rava/highlights.scm`

`src/lib/rava-highlight.mjs` converts captures into text tokens. The existing
light/dark themes and code panels render them. Shiki handles other languages,
including the Lark notation used to display grammar documentation. There is no
separate Rava TextMate grammar in this frontend.

Install dependencies with `pnpm install --frozen-lockfile`. Set `RAVA_TREE_SITTER`
to the CLI version pinned in `../../tools/verification_tools.json`, or explicitly
install it with `python3 ../../tools/install_tree_sitter.py`. The default location
is `../../target/verification-tools/tree-sitter`.

Run `pnpm test:highlight`, `pnpm typecheck` and `pnpm verify:docs` for frontend
changes. The adapter invalidates cached snippets when the shared grammar or query
changes. Parallel page workers reuse the same compiled parser under `.cache/`,
keyed by its exact inputs. A rebuilt site includes grammar changes; deployed files stay fixed
until the next deployment.

`pnpm build` creates the static export in `out/`. Images use their existing files
directly, and robots/sitemap metadata is resolved at build time. Serve the export
using the native Rava application described in `../service/README.md`.
The previous `../` frontend and Rust server remain available for rollback.
