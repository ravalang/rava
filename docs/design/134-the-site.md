# Design 134 — The site: content, build and server

**Status:** Agreed 11 October 2026; implemented in stages.

The site is built from this repository: the guides, the specification, the lessons and the
library's own documentation. This note fixes how its pages are made, checked, installed from,
highlighted and observed.

## The problem

The site holds documentation, the specification, lessons and installation. It has no playground
and no package pages. What remained open was how its pages are made: where each page's text comes
from, how a page's code examples are tied to executed files, how the library reference is
produced, and how the site is installed from, highlighted and observed.

The library reference already has its source. `rava doc --manifest PATH --json` documents every
bundled module a package selects. A package selecting all 24 exports their 325 functions and the
109 core primitives, with documentation text and 275 checked examples, in about three minutes.
(Running `rava doc` on a library source file directly is not the supported form; it stops at the
library's internal intrinsics.)

## Decisions

1. **Pages and their sources.** Every page is generated from files in the product repository at
   build time:

   | Section | Address | Source |
   | --- | --- | --- |
   | Home | `/` | `site/content/home.md` |
   | Install | `/install/` | `site/content/install.md`, plus the release's archive name, SHA-256 and size from `site/releases.json` |
   | Privacy | `/privacy/` | `site/content/privacy.md` (decision 8) |
   | Docs | `/docs/<release>/…` | the guides in `docs/guides/*.md` |
   | Library reference | `/docs/<release>/library/<module>/` | the toolchain's library export (decision 4) |
   | Spec | `/spec/<language>/…` | `docs/spec/v0.1/{SPECIFICATION,LIBRARY,STANDARD-LIBRARY}.md` |
   | Learn | `/learn/…` | `site/content/learn/*.md`: the curriculum outline and each finished lesson |

   Hand-edited pages are Markdown, rendered with `markdown-it` 15.0.2 (CommonMark). Layout and
   navigation are TSX. There is no MDX: plain Markdown keeps the guides and the
   specification readable in the repository too. Finished lessons are added to
   `site/content/learn/`. Today that is lesson 0 and the outline.
2. **Examples are executed files.** A page never contains code inline. It writes
   `<!-- example: examples/learn/00/hello.rava -->`, and the build replaces it with that file's
   text, its output and the release it ran on. A missing file, a file outside the repository or an
   inline fenced Rava block fails the build. A new script, `tools/site_examples.py`, checks every
   referenced file with `rava check` and runs it with `rava run` when its entry takes no
   parameters. It records the output, the status and the release in
   `site/generated/examples.json`, and the site build reads that file. A changed language that breaks an example therefore fails the script.
3. **Versions and addresses.**
   - Each build writes one release's pages: `/docs/0.0.2-rc-5/…` and `/spec/0.0.2/…`.
   - Published releases are kept. The server serves every version folder it has, and a new build
     adds a folder without rewriting the earlier ones.
   - `site/versions.json` lists the published versions. While no full release exists, `latest`
     names the newest candidate, and every page of a candidate carries the label
     "Release candidate".
   - A correction to a published page is a visible note with its date.
4. **The library reference comes from the existing documentation export.** The site build
   writes a small package whose `[standard] modules` lists every module in `stdlib/modules.json`.
   It runs that release's `rava doc --manifest … --json` and renders one page per module:
   - each function's signature, effects and documentation sections;
   - its examples, which the export marks as checked, tested or illustrative.

   No toolchain change is needed. A module added to the catalog appears on the next build.
5. **Build.**
   - `site/` is a Next.js 16.3.8 app with `output: "export"`.
   - Pins: React and React DOM 19.3.0, TypeScript 5.9.3, Tailwind CSS, `@tailwindcss/node` and
     `@tailwindcss/oxide` 4.3.3, and `markdown-it` 15.0.2. Also `clsx`, `tailwind-merge`,
     `class-variance-authority`, `@radix-ui/react-slot` 1.3.3 and `lucide-react`.
   - shadcn/ui components are copied into `site/components/ui/`, as shadcn intends; they are not a
     package.
   - `package-lock.json` is committed and the install is `npm ci --offline`. All the packages
     named here are already in this Mac's npm cache, so nothing is downloaded. If a transitive
     package turns out to be missing, the install stops, and the download is listed with its size
     for approval.
   - The site uses system fonts (no web-font downloads) and shadcn's neutral theme, with light and
     dark following the reader's setting. Pages make no third-party requests and load no
     third-party trackers; usage is recorded by the site's own server (decision 8).
6. **Server (`site/server/`).**
   - It is its own Cargo package with its own `Cargo.lock`, excluded from the compiler workspace.
   - Dependencies: `axum` 0.8.9, `tokio` and `tower-http` 0.6.11, all already in the Cargo cache.
   - It serves the exported folders with their content types and cache headers, and answers:
     - `GET /api/search?q=` from the build's `search-index.json` (page titles, headings and
       bounded text excerpts, matched by terms);
     - `GET /api/versions`;
     - `/spec/latest/…` and `/docs/latest/…`, with a 302 redirect to the current version.
   - Search also works without JavaScript, as a form handled by the server.
   - It records usage as decision 8 says. Its own authority is a launch policy: read the site
     folder, write its usage folder, and listen on one address.
7. **Syntax highlighting, at build time.**
   - Rava code is highlighted with the repository's own tree-sitter grammar and the Zed
     extension's `highlights.scm`, run through the pinned `tree-sitter` binary. Pages and editor
     therefore colour the same code the same way.
   - Manifest (TOML) and shell blocks use a small tokenizer in the site build: keys, strings,
     numbers and comments for TOML; commands, flags, strings and comments for shell.
   - The output is HTML spans with classes that map to the theme's colours, so highlighting needs
     no JavaScript in the reader's browser, and nothing is downloaded.
   - The alternative was pinned tree-sitter grammars for TOML and bash, which are downloads.
8. **First-party usage visibility.** The site's own server records its traffic and usage, and
   no other party receives it. The operator's decision is to store everything, with no time
   limit, including country or region, returning visitors and sessions.
   - **Recorded per request:**
     - UTC time, the full client address, path, version, status and bytes;
     - the full referrer and user agent, plus the parsed browser family and a bot flag;
     - country and region from the address;
     - the visitor and session identifiers, once the reader has accepted them.
   - **Also counted:** downloads of each archive, checksum and the install script, by version and
     platform; and every search query.
   - **Cookies, after consent:**
     - On a first visit a banner offers Accept and Reject with equal weight, and works without
       JavaScript as a form the server handles.
     - The choice is kept in a strictly necessary `rava_consent` cookie.
     - Accepting adds `rava_visitor`, a random identifier for returning visitors that lasts 400
       days (the browsers' maximum), and `rava_session`, which ends with the session.
     - Rejecting sets neither, and the request records then carry no identifiers.
     - The footer reopens the choice at any time.
   - **Country and region** come from the DB-IP "IP to City Lite" database (CC BY 4.0), read with
     the `maxminddb` crate, which is already cached. The database is a download of 60,193,321
     bytes (October 2026 edition), updated monthly. The first download is approved separately,
     and the site credits DB-IP as its licence requires.
   - **Storage and reports:** append-only daily files in the server's usage folder, kept without
     a time limit. `site-server report` prints traffic, visitors, sessions, pages, versions,
     countries and regions, downloads, search queries and errors.
   - **What this requires, and the site therefore does:**
     - a `/privacy/` page that names `ravalang` as the operator, lists everything recorded and why,
       states that records are kept without a time limit, and says how to ask for a copy or
       deletion;
     - `site-server forget --address A` or `--visitor V`, which removes a person's records when
       they ask.

9. **An installer script** at `https://ravalang.org/install.sh` (source `site/install/install.sh`,
    POSIX `sh`, no `sudo`):
    - It checks the platform and stops with the supported list if this one has no qualified
      release. Today that means macOS arm64; Linux arm64 joins with its first qualified release.
    - It downloads the release (the latest, or `--version X`) and its `.sha256` over HTTPS, and
      refuses on a mismatch.
    - It extracts into `~/.local/share/rava/versions/<version>/` and checks the installed
      `SHA256SUMS`. It then switches `~/.local/share/rava/current` and links `rava` and
      `rava-lsp` in `~/.local/bin`.
    - It prints the `PATH` line instead of editing shell files. Rerunning it is safe.
    - A checksum fetched from the same server protects against corruption and tampering in
      transit, but not against a compromised server. The script verifies release signatures once
      releases are signed.
10. **Checks.** `tools/site_check.py` runs the examples script, `npm ci --offline` and the Next
   build, and then checks:
   - every example include resolved to an executed file;
   - every exported page's HTML contains its full text without JavaScript;
   - every version has its permanent addresses, and `latest` resolves as decision 3 says;
   - the server's search and redirects answer.

   The check runs in CI, as a separate job that installs Node, and before each publication of the
   site. The compiler gate (`cargo xtask verify`) stays free of Node.

## Deliberately not in this cut

- Play and packages.
- Signature verification in the installer, until releases are signed.
- Translations, comments and accounts.
- Deployment: the build's folders and the server binary are the artifact. Installing them waits
  for the server's details.
- Lessons that are not yet written.

## Consequences

| File or place | Change |
| --- | --- |
| `site/` (new) | Next.js app, `site/content/`, `site/components/ui/`, `package.json`, `package-lock.json`, `versions.json`, `releases.json` |
| `site/server/` (new) | Rust server package with its own lock |
| `Cargo.toml` | `exclude = ["site/server"]` from the workspace |
| `site/scripts/reference.mjs` (new) | Generates the reference package and renders `rava doc --manifest --json` |
| `site/lib/highlight.ts` (new) | Build-time highlighting (decision 7) |
| `site/install/install.sh` (new) and its test | The installer (decision 9) |
| `site/content/privacy.md` (new), the consent banner and the server's usage, report and forget code | Decision 8 |
| `tools/site_examples.py`, `tools/site_check.py` and their tests (new) | Decisions 2 and 10 |
| `.github/workflows/ci.yml` | A `site` job that installs Node and runs `tools/site_check.py` |
| `examples/learn/…` (new) | The executed files that Learn pages include |

## Tests

1. A page with a missing example, an inline Rava block or an include outside the repository fails
   the build; an included example shows its file, output and release (decision 2).
2. With JavaScript disabled, every page's text is in its HTML (decision 5).
3. `/docs/latest/` and `/spec/latest/` redirect to the newest version, and candidates carry
   their label. Adding a version keeps the earlier folders byte for byte (decision 3).
4. The reference build documents every module in `stdlib/modules.json`, including `Rava.List`'s
   15 functions with labels, types, effects and documentation (decision 4).
5. `npm ci --offline` succeeds on a clean checkout with the npm cache, and the server builds with
   `cargo build --offline` (decisions 5 and 6).
6. Server: search finds a heading's page, an unknown address is 404, and it refuses to start
   without its launch grants (decision 6).
7. Highlighted Rava matches the editor's queries on the same file, and pages need no JavaScript
   for colour (decision 7).
8. Usage records hold the fields decision 8 lists, including country and region. No identifier
   cookie is set before Accept, and none after Reject. The report counts visitors, sessions,
   pages, downloads and searches, and `forget` removes a person's records (decision 8).
9. In a temporary home against a local server, the installer installs and links a release. It
   refuses a corrupted archive and an unsupported platform, and a rerun is safe (decision 9).

## Found while implementing

- **The guides and the specification already hold 53 fenced Rava blocks** (43 in the guides,
  10 in the specification), and they must stay readable as plain Markdown in the repository. The
  rule "a page never contains code inline" (decision 2) therefore applies to what authors write
  for the site (Learn and `site/content/`), which includes files from `examples/`. For a guide or
  specification, the build extracts every fenced Rava block into its own file and checks it the
  same way: it compiles with `rava check`, runs with `rava run` when its entry takes no
  parameters, and the page shows the result and the release. A block that does not stand alone
  (a fragment that needs a package manifest) must say so in its fence, as ` ```rava illustrative `,
  and the page labels it "Illustrative: not compiled". Of the 53 blocks, 50 compile on their own.
  Two of the other three are files of a package the page shows (next point). Only the narrative
  fragment in `MODULES.md` gets the label, a change to one fence line. A block that fails to
  compile and is not illustrative fails the build, which keeps the guarantee that a language
  change that breaks an example fails the gate.
- **A guide can show a package:** a ` ```toml ` manifest whose `[modules]` table lists files,
  followed by one block per file, named by a first line `# models.rava` or by the paragraph
  `` `models.rava`: `` just before it. `MODULES.md` and `SOURCE-CONCEPTS.md` already use that
  convention. The checker writes those blocks to the manifest's paths, checks the package with
  `rava check --manifest`, and runs it when one of its blocks has a `main()` without parameters.
  Each block's caption names its file and the package's other files. A listed file with no block,
  a file shown twice, or a path outside the manifest's folder is an error. An earlier step of this
  work labelled the two application files illustrative. That was wrong: the older
  documented-programs verifier (`tools/verification/m06/documented.py`) builds them as packages,
  and the label broke its block count. That verifier now reads illustrative blocks as well, so it
  sees the same three blocks as before.
- **Guide blocks run in an empty temporary folder with a ten-second limit,** with no grants.
  A block that needs a grant is shown as compiled but not run.
- **Styles are compiled with Tailwind's compiler and scanner packages,** `@tailwindcss/node` and
  `@tailwindcss/oxide`, in `site/scripts/css.mjs`. The PostCSS plugin's package is not in the local
  npm cache, so using it would be a download. Three transitive packages resolve to a patch version
  whose archive is not cached (`nanoid`, `caniuse-lite`, `baseline-browser-mapping`); `overrides`
  in `package.json` pin them to the newest cached patch version. The lock file is generated by
  `npm install --offline`, and `npm ci --offline` reproduces it. Nothing is downloaded.
- **The documentation export's byte ranges refer to the library text bundled in that release,**
  not to the working tree, so `site/scripts/reference.mjs` reads the release's bundled library and
  checks every digest before it slices.
- **`rava test --doc` finds no runnable tests in the library, but it compiles all 275 examples,**
  so the reference build requires each to compile, and a library example is captioned "Compiled",
  not "Run". Examples in the guides and lessons that have a result show their output.
- **Lesson 0 was written for 0.0.2-rc-3 and said that a program cannot print.** It was corrected
  when it moved to the site, because the console library has been available since 0.0.2-rc-4.
  Each lesson names the release by a `{{release}}` placeholder that the build fills in.
- **The privacy page's contact route is the `ravalang` profile on GitHub,** the one public identity
  that exists today; a mailbox would be a better route once one exists.
