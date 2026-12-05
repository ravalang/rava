# 02 · Roles, names, and calls

Rava function calls name the role of each argument. This is one of the places where the language's narrative surface is also a precision mechanism.

Use the complete program from `02_roles_and_calls.rava`:

```rava
def volume total(quantity of Int, at unit_price of Int) ret Int =
  let subtotal be quantity times unit_price
  let savings be quantity times 5
  return subtotal - savings

def final invoice(subtotal of Int, with shipping of Int) ret Int =
  return subtotal + shipping

def main() ret Int =
  let discounted be call volume total(quantity: 10, at: 50)
  return call final invoice(subtotal: discounted, with: 15)
```

Check and run it:

```sh
rava check 02_roles_and_calls.rava
rava run 02_roles_and_calls.rava
```

The result is:

```text
465
```

## A parameter has a call-site role and a local name

Consider the first signature:

```rava
def volume total(quantity of Int, at unit_price of Int) ret Int =
```

The parameter `quantity of Int` uses `quantity` as both the argument label and the local name. Inside the function body, `quantity` is the bound `Int`.

The second parameter makes the distinction visible:

```rava
at unit_price of Int
```

`at` is the label used by the caller. `unit_price` is the local name used inside the function. The call is therefore:

```rava
call volume total(quantity: 10, at: 50)
```

Inside `volume total`, the value supplied at `at:` is known as `unit_price`.

This is not free-form English. The declaration establishes a checked interface between the call-site role and the function's local binding.

## Calls name their argument roles

A caller does not pass an unexplained pair of values such as `(10, 50)`. It says:

```rava
call volume total(quantity: 10, at: 50)
```

That makes the source state why each value is being supplied. The labels are part of the call contract and are checked by the compiler.

Rava still has a precise evaluation rule: argument expressions are evaluated in the order written at the call site. Naming a role does not make evaluation order vague.

## Bind once, use the resulting value

Inside `main`, this line evaluates the call once and binds its result:

```rava
let discounted be call volume total(quantity: 10, at: 50)
```

Bindings are immutable. `discounted` is the value returned from that call; the source does not imply later mutation.

The final line uses that bound value in another labelled call:

```rava
return call final invoice(subtotal: discounted, with: 15)
```

Read literally, the program computes a discounted subtotal and then produces a final invoice with shipping. The code's narrative is useful because the labels are compiler-checked rather than comments that can drift away from behavior.

The next lesson uses the same literal reading style for [decisions and bounds](/docs/learn/decisions).
