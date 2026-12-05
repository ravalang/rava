# 04 · Records and pipelines

The fourth tutorial combines a nominal record with small typed functions and a pipeline. The result is still ordinary checked Rava: the pipeline is a structured way of connecting values, not a separate mini-language.

Use `04_records_and_pipelines.rava`:

```rava
type Order has
  quantity of Int
  and price of Int
  and discount of Int

def compute subtotal(for order of Order) ret Int =
  return order's quantity times order's price

def apply discount(subtotal of Int, from order of Order) ret Int =
  return subtotal - order's discount

def process order(order of Order) ret Int =
  return take order
    then call compute subtotal(for: it)
    then call apply discount(subtotal: it, from: order)
    yield it

def main() ret Int =
  let order be Order { quantity: 4, price: 50, discount: 20 }
  return call process order(order: order)
```

Check and run it:

```sh
rava check 04_records_and_pipelines.rava
rava run 04_records_and_pipelines.rava
```

The program returns:

```text
180
```

## The record gives the data a nominal type

```rava
type Order has
  quantity of Int
  and price of Int
  and discount of Int
```

`Order` is a nominal record type. Constructing one requires the fields declared by the type:

```rava
Order { quantity: 4, price: 50, discount: 20 }
```

The fields are not an untyped dictionary. The constructor and its field values are checked against the `Order` declaration.

## Projection says which value is being read

`compute subtotal` receives an `Order` and projects two fields:

```rava
return order's quantity times order's price
```

The possessive form makes the data relationship explicit: the expression reads `quantity` and `price` from this particular `order`.

`apply discount` demonstrates the same idea with `order's discount`.

## A pipeline makes the value carrier visible

The `process order` function starts with:

```rava
take order
```

Inside the pipeline, `it` is the current carried value. The first step therefore supplies the `Order` to `compute subtotal`:

```rava
then call compute subtotal(for: it)
```

That call returns an `Int`, so `it` becomes that subtotal for the next step:

```rava
then call apply discount(subtotal: it, from: order)
```

The original `order` remains available from the function's lexical scope, while `it` represents the current pipeline carrier.

Finally:

```rava
yield it
```

supplies the pipeline's value. Because the entire `take` expression is the right-hand side of `return`, that yielded value becomes the function's result.

The important boundary is scope: `it` has meaning because the pipeline construct establishes it. It is not a universal pronoun that can be guessed from surrounding English.

From here, continue into the [functional core](/docs/language/functional-core) for options, outcomes, generic data, closures, matching, lists, repeat, and iteration, or move directly to the [Rava 0.1 specification](/docs/reference/specification) when you need the normative contract.
