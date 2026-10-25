# Design 101 — Paths and filesystem operations

**Status:** Implemented as `Rava.Files` by [Design 124](124-filesystem-implementation.md), which
records the decisions taken while implementing it. It answers "directory, metadata, traversal,
remove, temporary and watch operations; platform-name conversions; acquisition authority and
path, identity and durability policies" (capabilities SYS-01 and SYS-02). Governing records: SPECIFICATION R011, R049, R052–R054; LIBRARY §6 and
§10 (file operations, RelativePath, the file grants, descriptor-relative access, staged
publication and receipts, and the grant schema); Design 54
(configuration and authority); Design 55 (failure evidence); Design 63
(`Reader`, `Writer`, `Wait`, cancellation, and "filesystem publication … retains
its domain owner", which is this note); Design 75 (bridge, labels, names,
budgets, strict module listing).

## The problem

Rava can read a whole file, stream it, save a new file and replace one with an
expected hash, always relative to the root of an explicit grant (LIBRARY §6). A
program still cannot:

- **see what is in a folder**, or walk a tree of folders;
- **ask about a file**: is it there, is it a folder, how large, when changed;
- **make folders, move, rename or remove** anything;
- **build paths** from parts, or take them apart;
- **give a library only one subfolder** of its own authority;
- **write a large file piece by piece** and publish it only when complete;
- **use scratch space** that is cleaned up for certain;
- **notice changes** in a folder over time.

## Decisions

**1. One bundled module, `Rava.Files`.** Paths and filesystem operations live
together, as the domain word says. It depends on and exposes `Rava.IO`
(Design 63's `Reader` and `Writer`) for the two streaming operations.

**2. Paths stay relative, portable and textual.** Every operation takes Core's
`RelativePath`: relative to the root of the grant it is used with, written with
`/`, never absolute, never `..` (LIBRARY §6). New pure operations work on it:

- `child path(of: folder, name: "summary.txt")` adds one name, rejecting empty
  names, `.`, `..`, `/` and NUL with `PathIssue.InvalidPath`;
- `parent path(of:)`, `file name(of:)` and `path segments(of:)` take a path
  apart;
- `render path(value:)` writes the portable form, such as `reports/2026/summary.txt`;
- `root path()` names the root of whatever grant it is used with, which Core's
  `path(value:)` cannot express because it rejects the empty path. `render path`
  writes it as `.`.

Rava never normalizes or case-folds a name: two names are the same exactly when
their bytes are. On a case-insensitive volume, creating `Report.txt` beside
`report.txt` is refused by the volume and reported as `AlreadyExists`; a listing
shows each name as the volume stores it.

**3. A name that is not UTF-8 is reported, never hidden or altered.** A listing
entry's name is `EntryName.Text` with a `String`, or `EntryName.Raw` with the
exact bytes. A `RelativePath` is text, so a raw-named entry cannot be addressed
by path in this cut; it can be listed, walked, snapshotted, and removed together
with a folder that contains it (`remove directory tree`).

**4. Links are reported and never followed.** Every operation opens each path
component relative to its parent, refusing to follow a symbolic link, as Design
20's file operations already do. A link inside a folder is listed with kind
`Link`; a path that passes through a link is `LinkInPath`; removing a link
removes the link, not its target.

**5. Authority is explicit, narrows only, and removal needs its own permission.**

- Listing, walking, metadata, snapshots and readers need a `FileRead` grant;
  creating, moving, removing, writers and scratch space need a `FileWrite`
  grant. Each operation requires the matching effect.
- `narrow file read(to: folder, from: reads)` and `narrow file write(to:,
  from:)` give a grant whose root is a subfolder, for passing to a library
  (R054: attenuation only narrows).
- **Removal is off unless the manifest allows it.** A file-write grant gains an
  optional `remove = true`. Without it, every remove operation is `Denied`, so a
  program that only writes can never delete. Removing the grant's root is always
  `Denied`.
- A grant gains an optional `maximum_entries` (default 65,536), which bounds
  every listing, walk, snapshot and tree removal. Exceeding it is the typed
  failure `TooManyEntries`, because it is a declared limit of the grant, not an
  execution budget (Design 75 decision 5).

**6. Folders: list, walk, create.**

- `list directory(at:, using:)` returns the entries of one folder, sorted by
  name bytes, so the same folder always lists in the same order, whatever the
  operating system returns. `.` and `..` are never listed.
- `walk directory(at:, depth:, using:)` lists a tree depth-first in the same
  order, down to `depth` levels, entering folders but never links.
- `create directory(at:, using:)` makes one folder whose parent exists; an
  existing entry is `AlreadyExists`.
- `create directories(at:, using:)` makes every missing folder on the path and
  accepts folders that already exist. Its receipt counts the folders it created.

**7. Metadata: what is portable, and nothing else.** `file info(at:, using:)`
returns the kind, the size in bytes and the last modification time as an
`Option of Instant` (absent when the volume does not record it). Owners,
permission bits and inode numbers are not portable between the two targets and
are not in this cut.

**8. Removal and moves say exactly what happened.**

- `remove file(at:, using:)` removes a file or a link; a folder is `IsADirectory`.
- `remove empty directory(at:, using:)` removes a folder with no entries; any
  entry makes it `NotEmpty`.
- `remove directory tree(at:, using:)` removes a folder and everything inside,
  children first, in walk order. If it is interrupted, by cancellation or by a
  failure, it returns `Interrupted` with a `Progress`: the number of entries
  removed and whether the last attempted removal is uncertain.
- `move path(from:, to:, using:)` renames within one grant in a single step. An
  existing destination is `AlreadyExists`: nothing is ever replaced silently.

Every successful change returns a `ChangeReceipt`: the path, the number of
entries changed and the persistence reached, `Written` or `Durable` as the grant
requests (LIBRARY §6). `Durable` also synchronizes the parent folder; a volume
that cannot do so gives `UnsupportedGuarantee`.

**9. Writing piece by piece publishes only a complete file.** `open file
writer(to:, using:)` returns a Design 63 `Writer` whose bytes go to a hidden
staged file beside the destination. `flush writer` publishes it in one step,
create-only, and returns the file's `WriteReceipt` (LIBRARY §6). Closing the
writer without a flush discards the staged file. So a reader of the folder sees
either no file or the whole file, never a part. `open file reader(from:,
using:)` returns a Design 63 `Reader` for reading a large file piece by piece.

**10. Scratch space is an owned value, so it is always cleaned up.**
`make temporary directory(inside:, using:)` creates a uniquely named folder and
returns a `TemporaryDirectory`, an affine value (LIBRARY §5): the
program must pass it to `finish temporary directory(directory:, using:)`, which
removes it and everything in it. Dropping it is a static resource error, so a
scratch folder cannot be forgotten. `temporary path(of:)` gives its path for
ordinary file operations.

**11. Watching is explicit comparison, not a hidden background service.**
`directory snapshot(at:, depth:, using:)` records the kind, size and modification
time of every entry in a tree. `snapshot changes(from: earlier, to: later)`
compares two snapshots and lists what was `Added`, `Removed` or `Modified`. A
program that watches a folder takes a snapshot on each tick of a `Rava.Time`
schedule (Design 100) and compares. The result is the same on both targets and
on both engines, and nothing runs that the program did not ask for.

**12. Long operations can be cancelled and stay bounded.** Walks, snapshots and
tree removals check for task cancellation between entries (Design 63). Their
work is linear in the entries they visit, within `maximum_entries`, plus the
sorting of each folder, so they need no work guard (Design 75 decision 5). Every
entry they return is charged to the managed heap.

## Shape

`Rava.Files`, bridge kernels in a provisional block after Design 100's:

| Operation | Result | Effects |
| --- | --- | --- |
| `root path()` | `RelativePath` | — |
| `child path(of: RelativePath, name: String)` | `Outcome of RelativePath because PathIssue` | — |
| `parent path(of: RelativePath)` | `Option of RelativePath` | — |
| `file name(of: RelativePath)` | `Option of String` | — |
| `path segments(of: RelativePath)` | `List of String` | — |
| `render path(value: RelativePath)` | `String` | — |
| `narrow file read(to: RelativePath, from: FileRead)` | `Outcome of FileRead because FilesIssue` | FileRead |
| `narrow file write(to: RelativePath, from: FileWrite)` | `Outcome of FileWrite because FilesIssue` | FileWrite |
| `list directory(at: RelativePath, using: FileRead)` | `Outcome of (List of DirectoryEntry) because FilesIssue` | FileRead |
| `walk directory(at: RelativePath, depth: Nat, using: FileRead)` | `Outcome of (List of WalkEntry) because FilesIssue` | FileRead |
| `file info(at: RelativePath, using: FileRead)` | `Outcome of FileInfo because FilesIssue` | FileRead |
| `directory snapshot(at: RelativePath, depth: Nat, using: FileRead)` | `Outcome of DirectorySnapshot because FilesIssue` | FileRead |
| `snapshot changes(from: DirectorySnapshot, to: DirectorySnapshot)` | `List of Change` | — |
| `open file reader(from: RelativePath, using: FileRead)` | `Outcome of (IO.Reader of (FileReadIssue, CloseIssue)) because FileReadIssue` | FileRead |
| `create directory(at: RelativePath, using: FileWrite)` | `Outcome of ChangeReceipt because FilesIssue` | FileWrite |
| `create directories(at: RelativePath, using: FileWrite)` | `Outcome of ChangeReceipt because FilesIssue` | FileWrite |
| `remove file(at: RelativePath, using: FileWrite)` | `Outcome of ChangeReceipt because FilesIssue` | FileWrite |
| `remove empty directory(at: RelativePath, using: FileWrite)` | `Outcome of ChangeReceipt because FilesIssue` | FileWrite |
| `remove directory tree(at: RelativePath, using: FileWrite)` | `Outcome of ChangeReceipt because FilesIssue` | FileWrite |
| `move path(from: RelativePath, to: RelativePath, using: FileWrite)` | `Outcome of ChangeReceipt because FilesIssue` | FileWrite |
| `open file writer(to: RelativePath, using: FileWrite)` | `Outcome of (IO.Writer of (FileWriteIssue, WriteReceipt, CloseIssue)) because FileWriteIssue` | FileWrite |
| `make temporary directory(inside: RelativePath, using: FileWrite)` | `Outcome of TemporaryDirectory because FilesIssue` | FileWrite |
| `temporary path(of: TemporaryDirectory)` | `RelativePath` | — |
| `finish temporary directory(directory: TemporaryDirectory, using: FileWrite)` | `Outcome of ChangeReceipt because FilesIssue` | FileWrite |

```rava
public type EntryName is either
  Text with String
  or Raw with Bytes

public type EntryKind is either
  File
  or Directory
  or Link
  or Other

public type DirectoryEntry has
  name of EntryName
  and kind of EntryKind

public type WalkEntry has
  parent of RelativePath
  and name of EntryName
  and kind of EntryKind
  and depth of Nat

public type FileInfo has
  kind of EntryKind
  and size of Nat
  and modified of Option of Instant

public type Progress has
  completed of Nat
  and uncertain of Bool

public type FilesIssue is either
  Missing
  or Denied
  or AlreadyExists
  or NotADirectory
  or IsADirectory
  or NotEmpty
  or LinkInPath
  or TooManyEntries
  or UnsupportedGuarantee
  or Interrupted with Progress
  or Other with SafeDiagnostic

public type ChangeReceipt has
  path of RelativePath
  and entries of Nat
  and persistence of Persistence

public type SnapshotEntry has
  parent of RelativePath
  and name of EntryName
  and kind of EntryKind
  and size of Nat
  and modified of Option of Instant

public type DirectorySnapshot has
  entries of List of SnapshotEntry

public type ChangeKind is either
  Added
  or Removed
  or Modified

public type Change has
  kind of ChangeKind
  and parent of RelativePath
  and name of EntryName
```

`TemporaryDirectory` is a `managed` opaque, affine type (Design 75 decision 6;
open: a row of that table cannot yet declare an affine type, see the open
conflict there):
it holds the folder's path and the identity of the grant that made it. `Other`
carries Core's `SafeDiagnostic`, as `FileReadIssue` does. The grant schema of
LIBRARY §10 gains two optional fields:

```toml
[grants.output]
kind = "file-write"
root = "./output"
maximum_bytes = 5000000
persistence = "written"
maximum_entries = 65536
remove = true
```

## Examples

The examples were first type-checked against a stand-in package with the signatures above.

Listing the text names of the files in a folder, and using scratch space that is
finished on every path:

```rava
domain Examples
import Rava.Files as Files

def render entry name(of name of Files.EntryName) ret String =
  let text be when name
    is Files.EntryName.Text with value then
      yield value
    is Files.EntryName.Raw with bytes then
      yield "(raw name)"
  return text

def entry names(at folder of RelativePath, using reads of FileRead) ret Outcome of (List of String) because Files.FilesIssue requires [FileRead] =
  let entries be call Files.list directory(at: folder, using: reads)?
  let names be from entries as entry
    keep those where entry.kind is Files.EntryKind.File
    then transform each to call render entry name(of: entry.name) as name
  return perfect with names

def scratch path text(using writes of FileWrite) ret Outcome of String because Files.FilesIssue requires [FileWrite] =
  let scratch be call Files.make temporary directory(inside: call Files.root path(), using: writes)?
  let where be call Files.render path(value: call Files.temporary path(of: scratch))
  let finished be call Files.finish temporary directory(directory: scratch, using: writes)?
  return perfect with where
```

With a folder holding `a.txt`, `b.txt` and a subfolder `old`, `entry names`
returns `["a.txt", "b.txt"]`. In `scratch path text`, a real program does its
file work between making and finishing the scratch folder; the compiler checks
that every result is handled and that the folder is finished on every path
before the function returns.

## Deliberately not in this cut

- **Operating-system change notifications** (FSEvents, inotify). They behave
  differently on the two targets and deliver events on hidden threads.
  Snapshots cover watching explicitly; notifications can be added later as their
  own operations (Design 75 decision 10).
- **Addressing raw names by path.** It needs byte-segment paths; decision 3
  keeps raw names visible and removable with their folder.
- **Copy.** A small file is `read file` then `save file`; a large one is a reader
  and a writer. A single copy operation can be added later.
- **Replacing on move, owners, permission bits, extended attributes, hard links
  and creating symbolic links.** Each is platform-specific or a separate
  authority decision.
- **Absolute paths and the current directory.** Every path stays relative to a
  grant (R054).

## Changes to earlier records

The `Rava.Files` section of STANDARD-LIBRARY.md documents the grant fields of item 2; LIBRARY §6
and §10 are not yet updated:

1. **LIBRARY §6**: `root path()` as the one `RelativePath` for a grant's root,
   and a paragraph pointing to `Rava.Files`.
2. **LIBRARY §10 and Design 54**: the optional grant fields `maximum_entries`
   (default 65,536) and, for file-write, `remove` (default false). Existing
   manifests keep their meaning.
3. **Design 63**: this note is the filesystem domain owner that section "Shape
   and boundaries" names; the file `Reader` and `Writer` are its adapters.

## Consequences

| Location | Change |
| --- | --- |
| `stdlib/Rava/Files.rava`, `stdlib/modules.json` | The module, depending on and exposing `Rava.IO`. |
| `stdlib/bridge-signatures.json` | 24 kernel entries in a provisional block after Design 100's. |
| `crates/rava-host` | Descriptor-relative, no-follow listing, walking, metadata, create, remove, move, staged writers, temporary folders and snapshots on macOS and Linux, and the same in the in-memory host; cancellation checks between entries; the two grant fields. |
| `crates/rava-runtime`, `crates/rava-reference` | The kernels, the affine `TemporaryDirectory`, and the Design 63 adapters. |
| `crates/rava-compiler`, manifest validation | The optional grant fields; `remove` checked at launch. |
| Docs | The `Rava.Files` reference and a guide page on authority and removal. |

## Tests

1. **Paths (2).** `child path` rejects each invalid name; `parent path` of a
   top-level path is `root path()`, and of the root is `absent`; `render path` of
   the root is `.`; names are compared by bytes, on both a case-sensitive and a
   case-insensitive volume.
2. **Raw names (3).** A folder holding a name with byte 0xFF lists it as `Raw`
   with the exact bytes, walks and snapshots it, and is removed by `remove
   directory tree`.
3. **Links (4).** A link to a file outside the root is listed as `Link`; reading
   through it is `LinkInPath`; removing it leaves the target intact; a walk never
   enters a linked folder.
4. **Authority (5).** Every remove operation is `Denied` without `remove = true`
   and for the root; a narrowed grant cannot reach outside its folder; exceeding
   `maximum_entries` is `TooManyEntries` for each bounded operation.
5. **Folders and metadata (6, 7).** Sorted, stable listings; walks to each depth;
   `create directory` and `create directories` receipts; `file info` for each
   kind.
6. **Removal and moves (8).** `NotEmpty`, `IsADirectory`, `AlreadyExists`; a tree
   removal cancelled half-way returns `Interrupted` with the exact count; a move
   never replaces; `Durable` receipts only after the folder is synchronized.
7. **Writers and readers (9).** A reader of the folder never sees a partial file
   during a slow write; a writer closed without flush leaves no file; the
   published file's receipt matches its bytes.
8. **Scratch (10).** Dropping a `TemporaryDirectory` is a static error; `finish
   temporary directory` removes it and its contents; two scratch folders never
   share a name.
9. **Snapshots (11).** Adding, removing and changing files between two snapshots
   gives exactly those changes, in name order, on both engines.
10. **Both targets.** Every test runs on macOS arm64 and Linux arm64 and on the
    in-memory host, with the same results.
