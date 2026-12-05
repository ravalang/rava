# Your first Rava program

Create a file named `hello.rava`:

```rava
def main() ret Int =
  return 6 times 7
```

Run it:

```sh
rava run hello.rava
```

The program prints:

```text
42
```

## Read the program literally

`def main()` declares the entry function. `ret Int` states its result type. `return` is an explicit function exit, and `times` is the word form of `*`; both have the same precedence and exact `Int` semantics.

Rava does not use an implicit final expression as a function return. Every reachable completion path returns the declared result or diverges.

## Add a labelled function

Rava calls do not hide argument meaning behind position:

```rava
def volume total(quantity of Int, at unit_price of Int) ret Int =
  return quantity times unit_price

def main() ret Int =
  return call volume total(quantity: 6, at: 7)
```

Every declared label appears exactly once at the call site. Reordering labels is legal, but **argument expressions still evaluate in the order written at the call site**.

Check without running:

```sh
rava check hello.rava
```

Format and verify that the file is already canonical:

```sh
rava format hello.rava
rava format hello.rava --check
```

Inspect the compiler's resolved semantic facts:

```sh
rava explain hello.rava
rava explain hello.rava --json
```

Continue with [Rava's functional core](/docs/language/functional-core) for types, generics, options, outcomes, closures, lists, exact arithmetic, matching, and lexical control.
