# Working with Rava modules

Rava packages use an explicit TOML manifest. Each mapped source file declares its domain, imports bind local aliases, and public declarations form the module interface.

A minimal package has three files:

```toml
# rava.toml
[project]
name = "module-example"
language = "0.1"
unicode = "16.0.0"
markdown = "commonmark-0.31.2-safe"

[grants]

[modules]
"Models" = "models.rava"
"Application" = "application.rava"
```

```rava
# models.rava
domain Models

let answer be 40 + 2

public type Item has
  value of Int

public def item() ret Item =
  return Item { value: answer }
```

```rava
# application.rava
domain Application
import Models as Models

def main() ret Int =
  let item be call Models.item()
  return item's value
```

Run the package with `rava run --manifest rava.toml`. The example returns `42`. `rava reference --manifest rava.toml` runs the checked program through the Rust reference evaluator. `rava build --manifest rava.toml -o application` creates its native executable.

## Names and vocabulary

A declaration belongs to its defining module. Two modules can each declare an `Item` or a private helper without sharing identity. Imported records, generic types and constructors use spellings such as `Models.Item`, `Models.Box of (Int)` and `Models.Choice.Yes`. Public aliases preserve the underlying nominal identity. Function values use `function Models.item`. The explicit prelude namespace uses names such as `Core.as number` and `Core.Int`.

Declarations are private unless the grammar permits and supplies `public`. The canonical grammar permits public functions, types, aliases and narrative declarations. Top-level constants use private `let`. Import aliases are reserved against type declarations and generic parameters in the importing module. Local value bindings retain lexical shadowing.

Narrative vocabulary is local to each source module. To write sentences about an imported type, declare a local noun and members selector:

```rava
noun team names Models.Team
members administrators of Models.Team use Models.administrators
A valid team must have at least 3 administrators
```

The selector must have a pure unary signature returning a List or Set. Importing a module supplies qualified types, functions and public rules; each source declares the vocabulary used by its sentences.

## Initialization

Top-level constants are pure, monomorphic values. The compiler registers their types, checks every initializer and follows constant dependencies through functions, closures and rules. Cycles produce `E_INIT_CYCLE` at the original declaration.

Application startup evaluates each initializer once in deterministic dependency order. Independent constants use name order. Functions receive the immutable values they need through compiler-generated capture parameters, and closures retain them through the existing managed-value model. Recursive calls use those same values. Initialization is subject to the normal compiler and execution budgets.

## Locks and interfaces

A present lock is checked by ordinary semantic package commands. `--locked` additionally requires its presence. Source checking, building and running leave the lock unchanged. After an intentional source or manifest change, refresh it explicitly with `rava lock`.

Publication reserves a pending file, writes and synchronizes it, checks the observed lock and source files, and atomically renames it into place. Concurrent Rava publishers receive `E_LOCK_CONFLICT`. A stale, malformed or tampered lock is rejected. Symlink lock targets are rejected. A directory synchronization error reports that publication has already occurred.

Public interfaces contain labelled signatures, effects, nominal layouts, aliases, vocabulary bindings and rule fingerprints. Reachable layouts participate even when their declaration is private. Comments, byte positions and declaration ordering do not affect interface identity. A private implementation edit changes source and dependency hashes; a rule's fingerprint also changes when one of its checked dependencies changes.

## Input boundaries and primitive discovery

A package admits at most 256 modules and 16 MiB of source and manifest bytes. Module paths must be relative `.rava` files inside the package root after symlink resolution. The loader rejects case collisions, duplicate resolved paths, filesystem identity aliases and import cycles. Every mapped module participates in checking and lock generation.

## Diagnostic phases and routine regressions

A late, repeated or post-import domain declaration is rejected by the parser with `E_PARSE`. A missing or mismatched mapped domain reaches package validation and produces `E_MODULE_DOMAIN`. An import alias used as though it were re-exported, such as `M.B.answer`, produces `E_SCOPE`; import graph failures use `E_IMPORT`. Invalid ordinary binding names also produce `E_SCOPE` during binding validation.

The canonical expression grammar parses `Lib.hidden` as a nullary constructor followed by field projection. It has no bare qualified constant-value expression. That spelling therefore produces `E_SCOPE` for the unresolved constructor. A qualified call or function reference to a private constant uses value resolution and produces `E_PRIVATE`. Constants remain private under the canonical `let` grammar.

The package smoke gate executes forward and dependent closure constants, captures through generic and higher-order functions, nested closures and rules, cycles, privacy checks, shared imported type identities and module-local vocabulary. Explicit `Core` calls bypass local bindings. Source-map tests require the original file and revision identities, including layout and explanation origins. Input tests cover replacement files, symlinks and FIFOs before reading.
