# 03 · Decisions and bounds

Rava conditions require `Bool`. There is no truthiness rule that quietly reinterprets numbers, strings, options, or other values as conditions.

The third tutorial program uses explicit comparisons to classify an age and compute a ticket fee:

```rava
def ticket fee(for age of Int, has vip_pass of Bool) ret Int =
  let is_infant be age < 3
  let is_child be age < 12
  let is_senior be age >= 65
  let base_fee be when is_infant then 0 otherwise (when is_child then 8 otherwise (when is_senior then 10 otherwise 25))
  let final_fee be when vip_pass then (when base_fee >= 10 then base_fee - 5 otherwise base_fee) otherwise base_fee
  return final_fee

def main() ret Int =
  let guest_a be call ticket fee(for: 70, has: true)
  let guest_b be call ticket fee(for: 25, has: false)
  return guest_a + guest_b
```

Run the actual file:

```sh
rava check 03_decisions_and_bounds.rava
rava run 03_decisions_and_bounds.rava
```

It returns:

```text
30
```

## Conditions are values with type `Bool`

These bindings make the boundaries visible:

```rava
let is_infant be age < 3
let is_child be age < 12
let is_senior be age >= 65
```

Each comparison produces a `Bool`. The names are ordinary immutable bindings; their usefulness is that they let the later decision read in terms of the meaning already established by the comparisons.

## `when` chooses a value

This expression computes `base_fee`:

```rava
let base_fee be when is_infant then 0 otherwise (when is_child then 8 otherwise (when is_senior then 10 otherwise 25))
```

The selected branch supplies the value of the `when` expression. Only the selected branch executes.

The source is deliberately explicit about the full decision. An infant produces `0`; otherwise a child produces `8`; otherwise a senior produces `10`; everyone else produces `25`.

The next binding performs a second decision:

```rava
let final_fee be when vip_pass then (when base_fee >= 10 then base_fee - 5 otherwise base_fee) otherwise base_fee
```

A VIP pass does not automatically imply subtraction. The nested condition first checks whether the current fee is at least `10`. Every branch still returns an `Int`, so the binding has one stable type.

## Bounds belong in the program, not in an assumption

Notice that `age < 12` is evaluated after `age < 3` has already been separated. The sequence of decisions is part of the program's meaning.

That matters when real rules become more involved. Rava does not infer business intent from a collection of comparisons; the source still determines the order and the selected branch.

In the next lesson, the program stops passing only primitive values and moves a structured `Order` through [records and pipelines](/docs/learn/records-and-pipelines).
