# Design 129 — A standard module needs the language its dependencies need

**Status:** Implemented after Rava 0.0.2-rc-4.

Governing records: [Design 112](112-e04-resources-security-generators.md) decision 1 (language
0.0.2 is 0.0.1 plus the I/O, Work, Environment and Secret rules; 0.0.1 keeps every earlier
contract) and its module-profile table; [Design 54](54-configuration-and-authority.md) (a new
capability needs an explicitly incremented language version); [Designs 124](124-filesystem-implementation.md),
[125](125-console-and-exit-implementation.md) and [126](126-clocks-calendars-implementation.md)
(Files, Console and Time, which depend on `Rava.IO`).

## The problem

`rava_core::standard::MODULE_PROFILES` lists the modules that need language 0.0.2:
Environment, IO, Security and Work. The compiler checks only the modules a manifest selects
against that table. `Rava.Files`, `Rava.Console` and `Rava.Time` depend on `Rava.IO` but are not
in the table, so a 0.0.1 package may select them. It then obtains IO's readers, writers and
waits, but cannot import `Rava.IO` to write, read or close them ("`Rava.IO` needs language
0.0.2."). A writer is an affine resource that must be closed, so in 0.0.1 those modules hand out
values a program cannot use or settle. Nothing caught it because the table is written by hand
and nothing compares it with the catalog's dependencies.

Separately, STANDARD-LIBRARY.md still says "No 0.0.2 operation acquires a reader or writer yet";
`Rava.Files` and `Rava.Console` now acquire them.

## Decisions

1. **A standard module needs the latest language any module in its dependency closure needs.**
   `Rava.Files`, `Rava.Console` and `Rava.Time` therefore need 0.0.2. Reason: their public
   signatures are built from IO's types and their use requires IO's rules (affine resources,
   waits, the launch's I/O policy), which are 0.0.2's. The alternative, admitting `Rava.IO` in
   0.0.1, would change what 0.0.1 means after release: 0.0.1 executables are emitted without the
   I/O policy and its process guard, and Design 112 keeps 0.0.1's contracts unchanged.

2. **The table stays explicit and a test holds it to the catalog.** `MODULE_PROFILES` gains the
   three modules. A test reads `stdlib/modules.json` and fails when any module's language is
   earlier than one of its dependencies'. Reason: the table remains one readable list, and the
   next module that depends on a 0.0.2 module cannot be added without its entry. Deriving the
   requirement at compile time from the loaded catalog was the alternative; it moves a fixed
   fact into every compilation for no gain once the test exists.

3. **The refusal is unchanged:** "`Rava.Files` needs language 0.0.2." (`E_MODULE_PATH`, at the
   manifest entry). Reason: the same message as for the other 0.0.2 modules; the dependency is
   documented in the specification.

4. **The specification says it.** SPECIFICATION.md's list of 0.0.2 additions and
   STANDARD-LIBRARY.md's language section name Files, Console and Time with the reason, and the
   reader/writer sentence says that `Rava.Files` acquires file readers and writers and
   `Rava.Console` the standard streams.

## Deliberately not in this cut

- Changing any module's dependencies or operations.
- A general "minimum language" field in `stdlib/modules.json`: the Rust table remains the one
  source the compiler reads.

## Consequences

| File | Change |
| --- | --- |
| `crates/rava-core/src/standard.rs` | `MODULE_PROFILES` adds `Rava.Console`, `Rava.Files` and `Rava.Time`; the comment states decision 1 |
| `crates/rava-cli/tests/language_versions.rs` | Tests 1 and 2 |
| `docs/spec/v0.1/SPECIFICATION.md`, `docs/spec/v0.1/STANDARD-LIBRARY.md` | Decision 4 |
| Measurements of the 0.0.1 catalog (Designs 116, 118) | The 0.0.1 catalog loses three modules; the prepared-import allowance keeps its room |

## Tests

1. Every module in `stdlib/modules.json` needs at least the language of each of its dependencies
   (decisions 1, 2).
2. A 0.0.1 package, and one spelling it `0.1`, selecting `Rava.Files`, `Rava.Console` or
   `Rava.Time` is refused with "`<module>` needs language 0.0.2."; the same package with 0.0.2
   checks (decisions 1, 3).
