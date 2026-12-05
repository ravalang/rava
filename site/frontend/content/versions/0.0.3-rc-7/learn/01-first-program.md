# 01 · A complete first program

The fastest way to learn Rava is to start with a complete program that the current compiler accepts, run it, and read exactly what the source says.

Create `01_answer.rava`:

```rava
def main() ret Int =
  return 6 times 7
```

Check it before running it:

```sh
rava check 01_answer.rava
```

Then run it:

```sh
rava run 01_answer.rava
```

The program returns:

```text
42
```

This exact source is part of the learning-session tutorial and has been checked and run against the current Rava toolchain.

## Read the declaration from left to right

`def` introduces a function. `main` is the function name. The empty parentheses mean this function accepts no parameters.

`ret Int` is not documentation placed beside the function. It is part of the function's checked contract: a successful return from `main` carries an `Int`.

The `=` opens the function body. Rava uses indentation to delimit the body, so the next line belongs to `main` because it is indented.

## Return is explicit

```rava
return 6 times 7
```

Rava does not treat the final expression of a function as an implicit return. `return` is a control operation. It says that this function is finished and supplies the value required by its declared return type.

That distinction matters as programs become larger. Constructing a value and leaving a function are different operations in Rava.

## `times` is arithmetic, not prose decoration

`times` is the word form of `*`. In this program both operands are `Int`, so the multiplication is exact integer arithmetic.

The same expression can therefore be written as:

```rava
return 6 * 7
```

The two spellings have the same precedence and meaning. Rava offers the word form because it can read naturally inside a larger sentence without changing the underlying arithmetic contract.

## What this tiny program already establishes

There is no hidden runtime type coercion here. `Int` is Rava's arbitrary-precision signed integer type. The expression has a statically known type, the function declares the type it returns, and the function exit is explicit.

The program is small, but it already shows an important Rava principle: readability is not obtained by removing semantics. The readable surface and the checked program are the same thing.

Continue with [Roles, names, and calls](/docs/learn/roles-and-calls), where a function starts to read like a sentence without turning its parameters into positional guesswork.
