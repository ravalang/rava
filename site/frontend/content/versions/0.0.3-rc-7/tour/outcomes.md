# Success and failure are values

You will learn how to:

- read a type such as `Outcome of Number because ArithmeticIssue`;
- handle a result that worked and one that did not, each in its own branch;
- pass a failure on to the caller with `?`, giving it a reason in your own words;
- read what Rava says when a possible failure is left unhandled.

## A division that can fail

Sharing 12 among 3 people gives 4 each, while sharing it among nobody has no answer at all. In Rava, `/` gives back an `Outcome`, which holds either the result or the reason there is none.

```program
in: tour-05
show: share.rava
run: rava run share.rava
answer: share.run.txt
```

## Reading it

- `Outcome of Number because ArithmeticIssue` is the type of a division. A successful one holds a `Number`, and a failed one holds an `ArithmeticIssue` that says why.
- `describe` takes the whole Outcome, so the caller hands over both possibilities and `describe` decides what each one means.
- `is perfect with amount then` is the branch for a result that worked, and `amount` is the number inside it.
- `is imperfect with ArithmeticIssue.DivisionByZero then` is the branch for a division by zero, which is the only way a division can fail.
- Both branches give back a String, so `main` can put both answers in one list. A failure is a value like any other, and nothing jumps out of the program when one appears.

## Passing a failure on

A function often cannot decide what a failure means, and its caller can. The `?` after a step gives back the value when the step worked, and when it failed, it ends the function and hands the failure to the caller.

```program
in: tour-05
show: bill.rava
run: rava run bill.rava
answer: bill.run.txt
```

- `type Issue is either Arithmetic with ArithmeticIssue` lists what can go wrong when you share a bill, in the program's own words, and its one case carries the reason from the division.
- `ret Outcome of Number because Issue` says that `share` gives back either a Number or an `Issue`.
- `(total / people)? because Issue.Arithmetic` divides, and when the division fails, it wraps the reason in `Issue.Arithmetic` and returns it from `share`. When the division works, `each` is the number itself.
- `describe` matches the reason inside the reason, `Issue.Arithmetic with ArithmeticIssue.DivisionByZero`, so each layer of the program keeps the words it uses.
- `?` only works in a function whose result is an Outcome, because the failure needs somewhere to go.

When a failure has a real replacement, `? otherwise` gives one. `(90 / 0)? otherwise 0` gives 0, and the reason is dropped, so it only fits where 0 truly means the same thing as "no answer".

## When a failure is left unhandled

A program that divides and then ignores the result is refused, because the failure would disappear without anyone deciding about it:

```program
in: tour-05
show: wrong.rava
run: rava check wrong.rava
answer: wrong.check.txt
```

Rava shows the two branches you need, so handle the result, pass it on or return it, and never throw it away just to quiet the check.

````aside
Coming from another language
In many languages a division by zero raises an exception that jumps past every caller until something catches it, or it gives infinity or NaN and the program carries on with a wrong number. Nothing in the function's signature tells you either can happen.
````

````aside
Why Rava does it this way
The code that divides knows that something went wrong, but only the code that called it knows what that means for the bill. Returning the failure as a value, with its type in the signature, lets the right place decide, and Rava checks that every place in between either decides or passes it on.
````

## Try it

1. Share the bill among -3 people. Arithmetic is happy to give -30 each, but a bill cannot be shared among a negative number of people. Add a case to `Issue` for it, and make `share` refuse such a number.

````aside
Answer
`share` now asks about the number of people before it divides, and the new case carries the number it was given. Rava then refuses `describe` until it has a branch for the new case, so the new reason cannot be forgotten on the way out.

```program
in: tour-05/answer-1
show: bill.rava lines 3-13
run: rava run bill.rava
answer: run.txt
```
````

2. The bill for nobody fails, yet `rava run` reports no error and the run ends successfully. Why?

````aside
Answer
`describe` turned the failure into a sentence, so the program decided what it means and gave back a list of Strings as it promised. The run only fails when the program says it does, and [Think in Rava](/docs/think/keep-numbers-exact-and-say-what-happened) shows a program whose `main` returns a failure status of its own.
````

## Recap

- `/` gives back `Outcome of Number because ArithmeticIssue`, and `when` handles the perfect and imperfect branches.
- A failure is a value that you can keep, pass to a function or put in a list.
- `?` passes a failure on to the caller, and `? because` wraps it in a reason of your own.
- Rava refuses a result whose failure is never handled.

The exact rules are in the specification, under [explicit exits](/docs/reference/specification#8-explicit-exits-and-block-typing) and [outcomes and propagation](/docs/reference/specification#10-outcomes-partial-results-and-propagation). The next page works with whole lists of values at once.
