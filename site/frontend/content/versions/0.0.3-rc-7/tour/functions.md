# Functions and the roles of their arguments

You will learn how to:

- write a function whose arguments are named by their role in each call;
- give an argument a default value;
- write one function that works for values of any type;
- make a function that remembers a value and hand it to someone else.

## Arguments named by their role

The café now has two jobs to repeat, working out a bill and greeting a customer, so each becomes a function.

```program
in: tour-03
show: roles.rava
run: rava run roles.rava
answer: roles.run.txt
```

## Reading it

- In `bill(for cups of Int, at price of Number)`, `for` and `at` are the labels a caller writes, and `cups` and `price` are the names the values have inside the function. A call such as `bill(for: 3, at: 3.20)` reads close to "the bill for 3 at 3.20".
- Every argument in a call carries its label, so the order of two Numbers can never be swapped by accident.
- `ending of String default "!"` gives `ending` a value for calls that leave it out. Lina's greeting uses the default, and Noor's call gives its own full stop.
- A function's name can be several words, and it may not reuse the name of one that Rava already provides, such as `total`, so this one is called `bill`.
- `main` returns a `List of String`, written with square brackets, and Rava shows the whole list as the answer.

## One function for any type

Some functions do the same thing whatever they are given. `pair` puts two values in a list, and it works for Strings, Numbers or anything else.

```program
in: tour-03
show: pair.rava
run: rava run pair.rava
answer: pair.run.txt
```

`with any Item` says that `pair` works for any type, which the function calls `Item`. In this call `Item` is `String`, so both arguments must be Strings and the answer is a `List of String`.

## A function that remembers a value

A function can make another function. `discount` takes a rate and gives back a function that takes a price off by that rate.

```program
in: tour-03
show: discount.rava
run: rava run discount.rava
answer: discount.run.txt
```

- `ret Function(price of Number) ret (Number)` says that `discount` gives back a function, which takes a `price` and returns a `Number`.
- `requires []` says that the returned function touches nothing outside the program, such as files or the terminal, and a later page shows functions that do.
- `function(price of Number) ret Number = ...` writes the function in place, and it uses `rate`, which belongs to `discount`, and keeps that value after `discount` has finished.
- `members` is the function that `discount` gave back, and `call members(price: 9.60)` calls it like any other.

## When a call uses the wrong label

The name inside the function is not a label, so a call that writes `name:` is refused, and Rava shows the labels the call accepts:

```program
in: tour-03
show: wrong-label.rava lines 9-12
run: rava check wrong-label.rava
answer: wrong-label.check.txt
```

## When the two values of a pair differ

`Item` stands for one type in each call, so a String and a Number cannot form a pair:

```program
in: tour-03
show: mixed-pair.rava
run: rava check mixed-pair.rava
answer: mixed-pair.check.txt
```

````aside
Coming from another language
In many languages arguments are matched by position, so `bill(3.20, 3)` and `bill(3, 3.20)` both run and one of them is wrong. Keyword arguments exist in some languages, but they are optional, and the name a caller writes is the same as the name inside the function.
````

````aside
Why Rava does it this way
A call is read far more often than the function it calls, so labels that name each argument's role make every call explain itself, and keeping them apart from the names inside the function lets you rename those freely without touching any caller.
````

## Try it

1. Make a second discount of 0.25 for the staff, and use both on a price of 9.60. Does making the staff discount change what the members' discount gives?

````aside
Answer
It does not, because each call to `discount` makes a new function that keeps its own rate, so the members' discount still gives 8.64 after the staff's has given 7.2.

```program
in: tour-03/answer-1
show: discount.rava lines 9-12
run: rava run discount.rava
answer: run.txt
```
````

2. Inside `bill`, rename `cups` to `count`. Which calls of `bill` have to change?

````aside
Answer
None of them, because callers write the label `for`, and the name `count` is only used inside the function.

```program
in: tour-03/answer-2
show: roles.rava lines 3-4
run: rava run roles.rava
answer: run.txt
```
````

## Recap

- Every argument has a label for callers and a name for the inside of the function.
- `default` gives an argument a value when a call leaves it out.
- `with any Item` makes one function work for every type, with one type per call.
- A function can return a function that keeps the values it was made with.

The exact rules are in the specification, under [types and polymorphism](/docs/reference/specification#6-types-construction-and-polymorphism) and [functions and arguments](/docs/reference/specification#7-functions-arguments-and-lexical-subjects). The next page names every state a value can be in, and makes the program decide each one.
