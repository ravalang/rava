# libsqlite3-sys 0.38.2 with SQLite 3.54.1

Rava.Database links SQLite through `rusqlite`, which depends on `libsqlite3-sys`. The newest
published `libsqlite3-sys`, 0.38.2, bundles SQLite 3.53.2. This folder is that package with the
SQLite 3.54.1 amalgamation in its place, so the bundled engine carries the 3.53.3, 3.53.4 and
3.54 fixes for damaged database files. The workspace's `Cargo.toml` (and the fuzz workspace's)
patches crates.io's `libsqlite3-sys` to this folder, and the adapter SDK carries it for
compositions.

## Sources

- `libsqlite3-sys` 0.38.2 from crates.io, package checksum
  `f1d20bef17f513b9b3004532233187769cd072d790971f4e4da0e346eb6401e8`, MIT (`LICENSE`).
  `Cargo.toml`, `build.rs`, `src/`, `wrapper.h`, `wrapper_ext.h` and
  `sqlite3/wasm32-wasi-vfs.c` are copied unchanged.
- `sqlite-amalgamation-3540100.zip` from sqlite.org (`https://sqlite.org/2026/`),
  2,990,966 bytes, SHA3-256 `92281c86e2957f9b9305890f9ac04204caa7b677cc868dc326d942689df28e30`,
  as the download page publishes. SQLite is in the public domain. `sqlite3.c`, `sqlite3.h` and
  `sqlite3ext.h` are copied unchanged from it; `shell.c` is not used.

| File | SHA-256 |
| --- | --- |
| `sqlite3/sqlite3.c` | `0c657666d819f261cc4007526ad57e1669de9949df7a8ea847aa284a2bf0ee52` |
| `sqlite3/sqlite3.h` | `d6c84557261893439b341d2e6c35187ae3ea24fbfd843ad94616f72d89242b8c` |
| `sqlite3/sqlite3ext.h` | `48963abfefb41ac329ef9d706acb5eadba952a99a748285c9ded6b5e0942721b` |

`SQLITE_SOURCE_ID` is
`2026-10-16 14:45:20 555e07ef33f69a0957d24d8e555b702464a131d6f1607f4c3c1e4551e8e6ca76`.

## Changes

- `sqlite3/bindgen_bundled_version.rs` is the package's file for 3.53.2, edited by hand, since
  the bindings generator is not part of the build. With comments removed, the two `sqlite3.h`
  files differ only in what the edit adds: the version, source identity and SCM constants;
  `SQLITE_LIMIT_SCHEMA` (13), `SQLITE_LIMIT_TRIGGER_STEPS` (14), `SQLITE_XFER` (1) and
  `SQLITE_FINISH` (2); and the functions `sqlite3_incomplete` and `sqlite3_result_str`. No
  existing declaration changed.
- Left out, because the `bundled` feature on this target never reads them: the SQLCipher copy,
  the pre-generated bindings for older SQLite versions, `bindgen_bundled_version_ext.rs` (the
  loadable-extension bindings) and the package's `README.md`, `Upgrade.md` and `Cargo.lock`.

The compile options are not set here: `LIBSQLITE3_FLAGS` comes from the workspace's
`.cargo/config.toml` and from the configurations the native build writes.

## Renewal

When a `libsqlite3-sys` release bundles SQLite 3.54.1 or later, remove this folder and the two
patches and depend on the release. Otherwise, to move to another SQLite: replace the three files
from its amalgamation, apply the header difference to the bindings, and update this file, the
`engine` record in `stdlib/backends.json` and the comment in `crates/rava-host/Cargo.toml`.
