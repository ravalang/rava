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
def main(input reader of FileRead, output writer of FileWrite)
    ret String
    requires [FileRead, FileWrite] =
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
- `--site LABEL=ORIGIN` grants one HTTP origin, such as `--site web=https://api.example.com`,
  with every method and all three actions, over public addresses and the public certificate
  roots. A LAN address, fewer methods, a private certificate authority or a credential needs a
  launch policy.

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
| `file-read` | `root`; `actions` from `read`, `inspect`, `list`; `recursive` for a folder | `maximum_read_bytes` (no total), `maximum_buffered_read_bytes` (8 MiB per whole read), `maximum_stream_bytes` (none: each opened stream reads to the end), `maximum_entries` (65,536) |
| `file-write` | `root`; `actions` from `create`, `replace`, `rename`, `remove`; `recursive` for a folder; `persistence` (`written`, `accepted` or `durable`) | `maximum_write_bytes` (no total), `maximum_entries` (65,536) |
| `console` | `actions` from `read` (standard input) and `write` (standard output and standard error) | `maximum_write_bytes` (no total; counts written bytes, never standard input) |
| `state` | none | `maximum_cells` (65,536 live) |
| `task` | none | `maximum_tasks` (6 concurrent) |
| `clock` | none | none |
| `environment` | `names` | `maximum_snapshot_bytes` (64 KiB) |
| `application_urls` | `root`, a URL namespace such as `/app/` | `maximum_url_bytes` (4,096) |
| `entropy` | none | `maximum_entropy_bytes`, `maximum_calls` |
| `secret` | `slots`, `create` | `maximum_live_handles`, `maximum_live_bytes`, `maximum_in_flight`, `maximum_operations`, `maximum_password_operations` |
| `secret-export` | `from`, `purposes` | `maximum_export_bytes`, `maximum_calls` |
| `provider` | `operations`, `endpoints`, `credential_env` | `maximum_message_bytes`, `timeout_nanoseconds`, `maximum_calls` |
| `database` | `driver` (`sqlite-v1`), `root` (a folder), `databases` (a list of file names or `"any"`), `actions` from `read`, `write`, `create`, `migrate` | `maximum_live_leases` (8), `maximum_waiters` (32), `maximum_native_bytes` (64 MiB per session), `pool_reuse` (true); `maximum_storage_bytes`, `maximum_operations`, `maximum_work` (no totals); `maximum_rows`, `maximum_result_bytes` (per statement, none) |
| `http-client` | `origins`, `schemes`, `ports`, `methods`, `actions` from `request`, `send-body`, `receive-body`, `paths`, `address_classes` or `address_cidrs`, `tls_trust`, `credentials` | `maximum_upload_bytes`, `maximum_download_bytes` (no totals), `maximum_buffered_response_bytes` (8 MiB), `maximum_active_requests` (8), `maximum_pending_requests` (32) |

A limit is a nonnegative integer in the unit its name states.
- A live bound, such as `maximum_cells`, is at least 1.
- A cumulative total of local IO, such as `maximum_read_bytes`, may be 0, meaning zero bytes. With
  no total, a stream runs to the end of the file.
- Metered counters (entropy, secret, export and provider calls) are always stated, as a finite
  number or `"unlimited"`.
- A provider's `maximum_calls` counts calls when they are sent: a call refused before it is sent
  spends nothing, and a call that is sent stays spent even if it then fails. When the total is
  spent, further calls are refused as unauthorized.

Any grant may set `lifetime_seconds`, a whole number of seconds from launch, at most
4,294,967,295. When it ends, the grant is revoked: open readers, writers and streams stop as they
do for revocation, and later operations return `Denied`. The host measures it on its own clock,
so the program needs no Clock grant. Without it, a grant lasts for the whole run.

`delegation` is refused under `local-v1`: a grant reaches worker tasks with every restriction,
total and revocation kept, so there is no weaker form to choose.

## Reach the network

An `http-client` grant lets a program send HTTP requests through `Rava.HttpClient`, and only the
ones its fields allow:

```toml
[grants.web]
kind = "http-client"
origins = ["https://api.example.com"]   # or "any"
schemes = ["https"]
methods = ["GET", "POST"]
actions = ["request", "send-body", "receive-body"]
paths = ["/v1/"]
address_classes = ["public"]
credentials = [{ origin = "https://api.example.com", methods = ["POST"], header = "authorization", prefix = "Bearer ", credential_env = "API_TOKEN" }]
```

- Values listed in one field are alternatives, and the fields apply together, so this grant
  allows a GET or a POST to a path under `/v1/` of that one origin.
- `origins`, `schemes`, `methods` and `actions` must be given. `ports` defaults to the listed
  origins' own ports and must be given with `origins = "any"`. Plain `http` works only when
  `schemes` lists it.
- `address_classes` lists `public`, `private` (RFC 1918 and unique-local addresses),
  `loopback`, `link-local` and `shared`, and `address_cidrs` lists ranges. At least one of them
  is given, and when both are, an address must satisfy both.
- `tls_trust = { certificates = "ca.pem" }` trusts a private certificate authority instead of the
  public roots. The server's name is always checked, and nothing falls back to plain HTTP.
- A credential is read from its environment variable at launch. The host adds its header only to
  requests whose origin, method and path all match, the program never sees it and cannot set that
  header, and a credential for an `http` origin is refused. A launch whose environment grant or
  secret slot names the same variable is refused too, so the value cannot reach the program
  another way.
- The top-level `protected_destinations` lists addresses and host names that no grant of the
  launch may reach. The host always refuses the cloud addresses that hand out instance and
  container credentials (AWS, Azure, Google, Alibaba and Oracle), whatever their address class.

The host makes every check that needs no network before it looks up the name, then checks each
address the name resolves to and connects only to those. Each call is one attempt over HTTP/1.1,
with no redirects, retries, proxies, cookies or decompression, and the host sets `Host` and the
framing headers itself.

## Open a database

A `database` grant lets a program open SQLite databases in one folder through
`Rava.Database`:

```toml
[grants.tenants]
kind = "database"
driver = "sqlite-v1"
root = "tenants"
databases = "any"          # or a list: ["orders.db"]
actions = ["read", "write", "create"]
```

- The folder is pinned when the launch starts, and every file is opened inside it without
  following links. Only a database file and its `-journal` are ever opened, and a file replaced
  under the same name is refused.
- A program chooses one database with `select database`, which takes the name as data, so one
  grant can serve a database per tenant. `lease database` needs a grant that names exactly one.
- Each statement is checked by what it does: reading table data needs `read`, changing data
  needs `write`, and schema changes run only through `apply migrations`, which needs `migrate`.
  An `INSERT` with `RETURNING` needs both `write` and `read`, and a grant without `write`
  opens its files read-only.
- Statements cannot read the clock, draw random values or ask for the connection's history
  (`random()`, `datetime('now')`, `last_insert_rowid()` and the like). The program binds such
  values itself. A column default that calls one of them is refused too, both in a migration
  and in a database made elsewhere, since SQLite would otherwise run it on every insert.
- A commit reaches the disk itself before it returns, including the drive's own cache on macOS.
- Every grant narrowed from a launch grant shares its pool of sessions, so a thousand selected
  tenants still use at most `maximum_live_leases` connections.

## Optional grants

From language 0.0.3, an entry parameter may be `Option of` a grant kind, for a feature the
program can do without:

```rava
def main(cache of Option of FileRead) ret String requires [FileRead] =
  return when cache
    is present with reads then
      yield "with a cache"
    is absent then
      yield "without a cache"
```

- A launch that binds the label, such as `--read cache=./cache`, supplies `present` with the
  grant.
- A launch that leaves it unbound supplies `absent`. A program whose grant parameters are all
  optional needs no policy or flag at all.
- A binding whose grant cannot be installed, such as a folder that does not exist, also supplies
  `absent`. `rava plan` names the reason, and the launch itself prints nothing.
- `rava inspect --permissions` marks the parameter `optional`.
- A required parameter beside it still needs exactly one binding.

`absent` means no authority, never a default grant: the program follows its own fallback.

## Narrow a grant in code

A program can give a function less than it holds. Each narrowing returns a new grant that shares
the original's revocation, lifetime and totals. Asking for more than the grant holds returns
`Denied`; nothing is quietly reduced.

| Function | The new grant holds |
| --- | --- |
| `narrow file read`, `narrow file write` (`Rava.Files`) | a folder beneath a whole-tree grant |
| `narrow file read to file`, `narrow file write to file` | one file in the grant's folder; a file to write may not exist yet |
| `restrict file read`, `restrict file write` | exactly the listed `FileReadAction` or `FileWriteAction` cases, each already held |
| `limit file read`, `limit file write` | a byte total, no larger than any total the grant already has |
| `narrow environment` (`Rava.Environment`) | fewer of the grant's names, over the same captured values |
| `limit console` (`Rava.Console`) | a total for the bytes written to standard output and standard error |
| `narrow http to origins` (`Rava.HttpClient`) | exactly the origins of the listed URLs, each reachable by the grant, with their credentials |
| `narrow http to paths` | path prefixes within the grant's own |
| `restrict http` | exactly the listed methods and `HttpAction` cases, each already held |
| `limit http uploads`, `limit http downloads` | a byte total, no larger than any total the grant already has |
| `select database` (`Rava.Database`) | one database by name, allowed by the grant; `create` lets acquisition create it |
| `restrict database` | exactly the listed `DatabaseAction` cases, each already held |
| `limit database storage` | a storage total, no larger than any total the grant already has |

Every byte read or written through a narrowed grant also counts against each total above it, so
two narrowings with a total of 10 under a grant with a total of 15 read at most 15 together.

A host holds at most 256 live grants. A narrowed grant is reclaimed once no value of it remains
and no open stream, file or Cell uses it, so a loop can narrow as often as it needs. A chain of
narrowings stops at 32. Passing either bound stops the program with a budget fault naming
`live grants` or `grant lineage depth`. A grant narrowed inside a task stays in that task: a
result or channel message that holds one is refused.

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
resource as an absolute path, its actions, each limit with its origin (`profile` or `policy`), its
lifetime, and what makes it broad, such as a whole folder tree. It exits with status 1, naming the label, when a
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

`rava migrate` prints the launch policy equivalent to a legacy launch's selections, and writes no
file:

```sh
rava migrate --manifest rava.toml --grant input=source --grant output=target > policy.toml
```

Every value is written out, including those equal to the profile's defaults, so a later profile
cannot change the policy. Comments at the top name what changes in meaning: roots become absolute
paths, and a provider grant states `maximum_calls = "unlimited"`, because legacy provider grants
had no call total. A legacy read bound also bounds each opened stream, so it becomes both
`maximum_buffered_read_bytes` and `maximum_stream_bytes`. A console grant lists both actions.
A legacy console total counts bytes read and written together, and a policy's counts written
bytes only, so a finite console total no longer counts standard input; a comment names each such
grant. The command evaluates the policy it wrote and refuses it unless it grants exactly what the
selections granted, apart from that console change.
