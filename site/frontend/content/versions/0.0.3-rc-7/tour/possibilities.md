# Name every possibility

You will learn how to:

- write a type whose value is one of a few named cases;
- handle every case with `when`, and let Rava tell you when one is missing;
- say that a value might not be there, with `Option`;
- walk through a list one item at a time.

## One of a few cases

A product in the café is ready with some left in stock, waiting for stock, or no longer sold, and those three cases make one type.

```program
in: tour-04
show: availability.rava
run: rava run availability.rava
answer: availability.run.txt
```

## Reading it

- `type Availability is either ... or ...` lists every case an `Availability` can be, and a value is always exactly one of them.
- `Ready with Nat` carries a count with it, a `Nat`, which is a whole number that cannot be negative. The other two cases carry nothing.
- `Availability.Ready with 12` makes a value of the first case, holding 12.
- `when state` looks at which case `state` is, and each `is ... then` line handles one case.
- `with count` gives the number inside `Ready` a name, so the branch can use it.
- `yield` gives the answer of a branch, and every branch has to give a String, because `describe` returns one.

## When a case is left out

If `describe` forgets the case for a product that is no longer sold, Rava refuses it, asks what should happen, and shows the branch to add:

```program
in: tour-04
show: missing-case.rava lines 9-14
run: rava check missing-case.rava
answer: missing-case.check.txt
```

## A value that might not be there

Looking a product up by name is a different question, since the name might not be on the menu at all. `find` answers with an `Option of Product`, which is either `present with` a product or `absent`.

```program
in: tour-04
show: find.rava lines 22-39
run: rava run find.rava
answer: find.run.txt
```

- `type Product has name of String and availability of Availability` is a record with two fields, and `product.name` reads one of them.
- `when products` has two cases for a list, where `is empty` is a list with nothing in it, and `has first as product and rest as others` takes the first item and the list after it.
- When the first product has the right name, `find` answers `present with product`, and otherwise it calls itself on the rest of the list. An empty list means the name was never found, so the answer is `absent`.
- `answer` opens the `Option` with `when`, and has to say what happens in both cases.
- Tea is on the menu but waiting for stock, and Cocoa is not on the menu at all, so the two answers stay different.

## When a value might be absent

A product that might not be there cannot be passed where a product is needed, so `describe` refuses an `Option of Product` until you open it:

```program
in: tour-04
show: unopened.rava lines 34-36
run: rava check unopened.rava
answer: unopened.check.txt
```

````aside
Coming from another language
In many languages a state like this is a string such as `"waiting"`, and a typo or a new state slips through every `if`. A lookup that finds nothing often returns `null` or `None`, and the program fails later, wherever the missing value is first used.
````

````aside
Why Rava does it this way
When every case has a name, Rava can check that each `when` handles all of them, so adding a case shows you every place that has to decide what it means. And a value that might be missing says so in its type, which means the decision about what to do without it is made where it is looked up.
````

## Try it

1. Add a fourth case, `Seasonal`, for products that come back next season, and run `rava check` before you change `describe`. Then make the program run.

````aside
Answer
`rava check` refuses `describe` and asks what should happen when the state is `Seasonal`, and one more branch answers it.

```program
in: tour-04/answer-1
show: availability.rava lines 3-18
run: rava run availability.rava
answer: run.txt
```
````

2. Suppose `find` gave back a product that is `Waiting` when it finds nothing, instead of `absent`. What would the café tell a customer who asks for Cocoa?

````aside
Answer
It would say that Cocoa is waiting for stock, which is false, and the customer might come back for something the café does not sell. Keeping "not on the menu" as its own answer keeps that mistake out of the program.
````

## Recap

- `type ... is either` lists every case, and a case can carry a value with `with`.
- `when` handles each case, and Rava refuses a `when` that leaves one out.
- `Option` says a value might be absent, and has to be opened before the value inside is used.
- A list is either empty, or a first item followed by the rest.

The exact rules are in the specification, under [types and construction](/docs/reference/specification#6-types-construction-and-polymorphism) and [conditionals and matching](/docs/reference/specification#9-conditionals-matching-and-operation-local-handling). The next page looks at work that can fail, and keeps the reason with the result.
