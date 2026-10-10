# Design 110 — Native builds

## Status

Implemented in Rava 0.0.2. It implements [Design 65](65-reproducible-and-conditional-builds.md)'s
build execution (contract sections 5 and 6) and the build inputs of
[Design 61](61-native-integration.md). Native builds need no authorization record: an admitted
build uses only admissions the host policy selects, whose digests must equal the code being built,
and a qualification build runs its recorded campaign ([Design 111](111-native-adapter-admission.md)).
An earlier form of this design matched every build to a host-issued authorization with
delegations, invoker and output-root identities and host ceilings; that machinery is removed.

## The problem

Designs 61 and 65 fix how a package declares native code and how a host builds it. A package lists
its native files in a `[native]` table. Its recipes are inert data. After the package graph is
resolved, the host expands each recipe into an exact `ExecutablePlan`, and the `native-host-v1`
profile runs the steps as the invoking account, with a clean environment and supervised children.
A qualification mode builds candidate artifacts before any admission exists; nothing ordinary may
consume them. The host also needs concrete tool inventories and a way for qualification and
admission identities to enter a build.

## Decisions

1. **The macOS host inventories six tools.** For `aarch64-apple-darwin`:
   - `rust_toolchain` is the pinned Rust 1.96.0 toolchain: `cargo`, `rustc` and every library and
     standard-library file they load. Recipe tools `cargo` and `rustc` resolve inside it.
   - `native_tools` has four rows: `cc` (clang with `ld`, `tapi`, `dyld_info` and `libLTO`), `cxx`
     (`clang++`), `ar` and `ranlib`, all from the same toolchain directory.
   - `target_image` is the MacOSX SDK identity.

   A configuration that composes native code names exactly these four tools and a non-null
   `rust_toolchain`. Pure Rava configurations keep exactly `cc` and null identities. Inventories
   hash every file, so a changed executable or library changes the identity; a version banner
   proves nothing.

2. **Native inputs come only from the resolved package graph.** The manifest accepts Design 61's
   `[native]` table (`declarations`, `inputs`) with its limits: 256 declarations, 4,096 inputs,
   contained relative paths, no globs, every declaration also listed in `inputs`. Those files join
   the package's content identity. Declarations and recipes are parsed as authored records and
   checked against Design 61 section 2 and Design 65 sections 5 and 7. Reading them executes
   nothing: `check`, `lock` and import never start a native process.

3. **Plans are derived.** After graph resolution each recipe expands into an `ExecutablePlan`
   exactly as Design 65 section 5 defines it: inputs become verified object digests and staging
   paths, tools become inventory key and digest. `generated_bindings_digest` is the SHA-256 of the
   sorted path/length/digest inventory of the generated files.

4. **The host trust root holds the policy and the tools.** `--native-policy FILE` names Design 61's
   policy file; its parent directory is the trust root, pinned once, opened without following
   links, owned by the invoking user and not writable by group or others. It holds `policy.json`
   (the admissions the host selects), `native-tools.json` with `inventories/`, `admissions/` and
   `qualifications/`.

5. **A build checks its mode before spawning.** An admitted build takes a lock's inputs and a
   qualification build its campaign's inputs; any other pairing is refused before staging. The build
   runs at the recipe's limits exactly, each within Design 65's maximum.

6. **`native-host-v1` runs on the existing supervisor.** Steps run through the host's owned
   process-group supervisor, which sends TERM, waits the grace period, sends KILL and reaps:
   - a private HOME, CARGO_HOME and TMPDIR inside staging, `LANG=C`, `LC_ALL=C`, `TZ=UTC`, PATH with
     only the inventoried tool shims, and SDKROOT set to the target image's SDK. These names,
     `CARGO`, `RUSTC`, `CC`, `CXX`, `AR`, `RANLIB` and every name beginning with `CARGO_`, `RUSTC_`,
     `DYLD_` or `LD_` are reserved: the host sets them and a recipe that sets one is refused.
     Nothing else from the invoking environment passes;
   - each child gets `RLIMIT_CPU` equal to the remaining CPU budget and `RLIMIT_FSIZE` equal to
     `staging_bytes`;
   - every 100 ms the supervisor samples the process group: member count, total CPU time and total
     resident memory, plus staging and log sizes. Each reaped child's rusage is checked again. A
     breach kills the group and fails the build. macOS does not enforce address-space limits, so
     memory is observed rather than enforced, which Design 65 allows for this profile;
   - a member left in the process group after a step is an escaped process: the group is killed and
     the build fails;
   - Cargo runs exactly as Design 65 fixes it: `--frozen --offline --jobs 1`, generated source
     replacement to the vendored closure, and the `cargo metadata` closure check before compiling.

7. **A build refuses to start without disk room.** Before staging, the builder requires free space
   on the staging volume of at least the plan's `staging_bytes`.

8. **Qualification products stay out of ordinary use.** `rava native qualify` writes Design 65's
   `rava.qualification-inputs` record, builds in qualification mode, validates the outputs
   (declared paths, regular files, lengths, archive or object format, target) and writes a
   `BuildRecord` with `inputs.kind: "qualification"`. Products go only under the output root,
   never into the ordinary cache, and every ordinary consumer (`check`, `lock`, `build`, `run`,
   `reference`, cache, `vendor`) refuses qualification records. Admitted builds follow Design 111.

## The shape

```text
rava native plan    --manifest P --toolchain FILE [--configuration N] --native-policy FILE [--output DIR]
    Expands every native recipe; prints each plan digest with its tools, steps, arguments, limits.
rava native qualify --manifest P --toolchain FILE [--configuration N] --native-policy FILE
                    --output-root DIR
    Records each adapter's campaign, writes the qualification inputs, runs the builds, validates
    outputs, writes the BuildRecord.
rava native admit   --manifest P --toolchain FILE [--configuration N] --native-policy FILE
                    --evidence DIR --maintainer M --reviewer R [--state admitted|suspended|retired]
```

## Implementation notes

- **Where the composition tools live.** The release catalog has one row per target and profile,
  and pure graphs keep null Rust and SDK identities, so the host's composition tools are host
  records in the trust root: `native-tools.json` names the Rust toolchain, `ar`, `cc`, `cxx`,
  `ranlib` and the SDK (`sysroot`), each with an inventory under `inventories/`. A native context
  exists only with `--native-policy`; without it a graph with `[native]` is refused.
- **Qualification inputs come from the lock the graph would publish**, built in memory, because an
  ordinary lock of native code needs admitted records.
- **Vendored Cargo sources.** A Cargo step's `vendor_index` names a `rava.native.vendor-index`
  record whose directory holds each package as `<name>-<version>/` with Cargo's
  `.cargo-checksum.json`. The index must equal Cargo.lock's registry packages exactly.
- **Archives.** `ranlib` edits its input in place, which the one-writer rule forbids, so recipes
  index archives with `ar s`.
- **Tool verification.** Every inventoried file is hashed and compared; a `verified/` record keyed
  by each file's device, inode, size and change times lets an unchanged tool skip rehashing.
- **Package identity.** Native inputs join the local content identity as the sorted union with
  mapped modules, the `[native]` table joins the normalized manifest, and the lock's source index
  lists them.

## Deliberately not in this design

- Linux: it needs its own tool inventory and target image.
- Isolated build workers: Design 65 makes containment a separate profile.
- Secret-bearing builds: unsupported by Design 65.
- Byte-identical reproducibility records.

## Tests

- Changing one byte of an inventoried tool or library refuses the build before any process starts;
  a composition toolchain with a fifth tool or a missing one is refused; pure Rava configurations
  parse as before (1).
- `[native]` limit, path, glob and missing-declaration cases; `check` and `lock` of a package whose
  recipe tool would write a marker file leave no marker (2).
- A plan digest is the same from two checkout paths; changing any input, tool, argument or limit
  changes it (3).
- A group-writable or symlinked trust-root component is refused (4).
- A qualification build given a lock's inputs is refused before staging (5).
- A step sees only the declared environment plus the reserved names; a recipe setting a reserved
  name is refused; a CPU-bound step stops at its CPU limit; oversized output, log or staging fails
  and publishes nothing; a step that leaves a sleeping grandchild fails with the grandchild killed
  and reaped; a Cargo step that tries to fetch, runs an undeclared build script or mismatches the
  declared closure fails (6).
- A plan whose staging allowance exceeds the free space refuses before staging (7).
- Qualification builds of a C static archive and Cargo static libraries pass and write
  `inputs.kind: "qualification"`; `check`, `lock`, `build`, `run`, `reference` and `vendor` refuse
  those records and the ordinary cache stays empty (8).
