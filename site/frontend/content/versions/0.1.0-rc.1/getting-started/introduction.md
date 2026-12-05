# Introduction

Rava is a general-purpose, statically typed language in which programs express a connected account of their purpose, data, decisions, and effects. Its narrative surface is designed to make that account readable without weakening the language's computational meaning.

Rava programs compile ahead of time to native executables. The compiler and runtime are implemented in Rust; the current native backend emits LLVM IR and uses the platform Clang toolchain to produce and link executable code.

## What Rava makes explicit

Rava treats values, effects, and control as distinct parts of a program. Function calls name every argument role. Conditions require `Bool`; there is no truthiness. Functions state their return type, and every reachable completion path returns explicitly. Operations that can fail use typed outcomes rather than ambient exceptions. Operations that touch state or the outside world declare effects, while capability handles authorize the corresponding resources.

```rava
def volume total(quantity of Int, at unit_price of Int) ret Int =
  return quantity times unit_price

def main() ret Int =
  return call volume total(quantity: 6, at: 7)
```

The program returns `42`. The labels `quantity:` and `at:` are part of the call contract, not comments or optional hints.

## Exact values by default

`Int` is an arbitrary-precision signed integer. `Number` is an exact rational. Decimal `Number` literals therefore have exact mathematical meaning rather than an implicit binary floating-point approximation. Approximate arithmetic is available through explicit library operations when a program actually needs it.

## One language model

Rava's functional core, narrative collections, modules, resources, structured documents, services, and concurrent tasks use the same type, outcome, effect, capability, and evaluation rules. These facilities are not separate mini-languages.

The normative definition of Rava 0.1 is the [language specification](/docs/reference/specification), together with the [grammar](/docs/reference/grammar) and [standard-library contracts](/docs/reference/library). This guide explains the language through working source forms; the reference pages define the contract precisely.
