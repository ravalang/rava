# Grants

A program states what it needs through its entry's grant parameters. The person running it decides
what to allow before it starts, and the host enforces that decision for the whole run. Nothing asks
for more authority while the program runs: an operation outside the grants it holds returns its
domain's `Denied` outcome, and the program reports it.

This program copies `in.txt` to `out.txt`. Its entry takes a `FileRead` grant labelled `input` and
a `FileWrite` grant labelled `output`. Its documentation says why it needs each one, with one
`@grant LABEL TEXT` line per grant argument:

```rava
domain Copy

## @rava 1
## Copies in.txt to out.txt.
## @grant input The file to copy.
## @grant output Where the copy is written.
def main(input reader of FileRead, output writer of FileWrite) ret String requires [FileRead, FileWrite] =
  let source be when call path(value: "in.txt")
    is perfect with value then
      yield value
    is imperfect with reason then
      return "bad path"
  let target be when call path(value: "out.txt")
    is perfect with value then
      yield value
    is imperfect with reason then
      return "bad path"
  let bytes be when call read file(from: source, using: reader)
    is perfect with value then
      yield value
    is imperfect with reason then
      return "read refused"
  return when call save file(content: bytes, to: target, using: writer)
    is perfect with receipt then
      yield "copied"
    is imperfect with reason then
      yield "write refused"
```

## Give one file or folder

Each short flag grants one entry label exactly one file or folder:

```sh
rava run copy.rava --read input=in.txt --write output=out.txt
```

- `--read LABEL=PATH` on a file grants that file, to `read` and `inspect`. On a folder it grants
  the folder's whole tree, to `read`, `inspect` and `list`.
- `--write LABEL=PATH` grants `create` and `replace`, on exactly that file (which may not exist
  yet) or on the folder's tree. Renaming and removal need a launch policy.

Paths resolve against the working directory. A grant of one file is named by its own name, as
above, or by the root path, `call root path()` in `Rava.Files`. Any other path is refused, so the
program cannot reach `other.txt` beside it. The same flags work with `rava reference` and with a
built program: `./copy --read input=in.txt --write output=out.txt`.

## Write a launch policy

A launch policy is a grants-only file that the runner keeps, separate from the author's
`rava.toml`:

```toml
schema = 2
profile = "local-v1"

[bindings]
input = "source"
output = "target"

[grants.source]
kind = "file-read"
root = "in.txt"
actions = ["read"]

[grants.target]
kind = "file-write"
root = "."
actions = ["create"]
recursive = false
```

```sh
rava run copy.rava --grants copy-policy.toml
rava run --manifest rava.toml --grants copy-policy.toml
./copy --grants copy-policy.toml
```

- `schema = 2` and `profile` are required. `local-v1` trusts the Rava runtime and its native
  closure; no other profile is installed yet.
- `[bindings]` maps every entry label to a named grant. Two labels may share one grant, and then
  share its counters. `false` leaves an optional input absent; every input is required until the
  next language profile adds optional ones.
- Relative roots resolve against the policy's folder, never the working directory.
- A file root is one exact file. A folder root needs `recursive = true` for its whole tree, or
  `false` for its own entries only.
- Actions are listed; an action that is not listed is not allowed. Unknown fields are refused,
  not ignored.
- A document and flags combine when they name different labels. Giving a label twice is an
  error.

## Grant kinds

| Kind | Resource and actions | `limits` and their defaults |
| --- | --- | --- |
| `file-read` | `root`; `actions` from `read`, `inspect`, `list`; `recursive` for a folder | `maximum_read_bytes` (no total), `maximum_buffered_read_bytes` (8 MiB per whole read), `maximum_entries` (65,536) |
| `file-write` | `root`; `actions` from `create`, `replace`, `rename`, `remove`; `recursive` for a folder; `persistence` (`written`, `accepted` or `durable`) | `maximum_write_bytes` (no total), `maximum_entries` (65,536) |
| `console` | `actions = ["write"]` | `maximum_write_bytes` (no total) |
| `state` | none | `maximum_cells` (65,536 live) |
| `task` | none | `maximum_tasks` (6 concurrent) |
| `clock` | none | none |
| `environment` | `names` | `maximum_snapshot_bytes` (64 KiB) |
| `application_urls` | `root`, a URL namespace such as `/app/` | `maximum_url_bytes` (4,096) |
| `entropy` | none | `maximum_entropy_bytes`, `maximum_calls` |
| `secret` | `slots`, `create` | `maximum_live_handles`, `maximum_live_bytes`, `maximum_in_flight`, `maximum_operations`, `maximum_password_operations` |
| `secret-export` | `from`, `purposes` | `maximum_export_bytes`, `maximum_calls` |
| `provider` | `operations`, `endpoints`, `credential_env` | `maximum_message_bytes`, `timeout_nanoseconds` |

A limit is a nonnegative integer in the unit its name states.
- A live bound, such as `maximum_cells`, is at least 1.
- A cumulative total of local IO, such as `maximum_read_bytes`, may be 0, meaning zero bytes. With
  no total, a stream runs to the end of the file.
- Metered counters (entropy, secret, export) are always stated, as a finite number or
  `"unlimited"`.
- A provider grant's limits are bounds per message and per call. It has no call total yet.

## See before you run

`rava inspect --permissions` prints what an entry needs, with each `@grant` purpose, from source
or from a built program. A built program carries this description, and `inspect` reads it without
running the program. A `@grant` label that names no grant argument, or appears twice, fails
`rava check`:

```sh
rava inspect --permissions copy.rava
rava inspect --permissions --executable ./copy --json
```

`rava plan` applies the same rules as a launch and prints each grant before anything runs: its
resource as an absolute path, its actions, each limit with its origin (`profile` or `policy`), and
what makes it broad, such as a whole folder tree. It exits with status 1, naming the label, when a
requirement is not met. It checks that roots exist, but opens no data:

```sh
rava plan copy.rava --read input=in.txt --write output=out.txt
rava plan --executable ./copy --grants copy-policy.toml --json
```

`rava launch` plans a built program and then starts it. The program receives the policy exactly as
planned, on a descriptor, with absolute roots, so a later edit to the policy file cannot change this
run:

```sh
rava launch ./copy --grants copy-policy.toml -- first second
```

## The legacy form

A project manifest may still declare `[grants]` tables, selected at launch with
`--manifest PATH --grant LABEL=NAME`. They keep their meaning, including their required
`maximum_bytes`. One launch uses one form: mixing `--grant` with `--grants`, `--read` or
`--write` is refused.
