# Test the limits of the policy

The policy is now a program, and the program will change, because limits move, rules are added and someone tidies the code one afternoon. This last chapter writes tests for the places where the policy is easiest to get wrong, so that a change which breaks one of them is caught before anyone is paid by mistake.

## Tests for every limit

Each test is a function that answers `true` when the policy behaves as it should. The display opens on the tests, and the policy they check is above them.

```program
in: think-09
show: policy.rava lines 45-100
run: rava test policy.rava
answer: policy.test.txt
```

## Reading it

- The two comment lines `## @rava 1` and `## @test` mark the function under them as a test, and `rava test` runs every function marked this way.
- A test takes no arguments and gives back a `Bool`, and it passes when the answer is `true`.
- `spent` builds an expense for Lina from an amount and a receipt, so each test says only what matters to it.
- `==` compares two values, and here it compares the approval with the answer the policy expects.
- Each limit has a test on each side of it. 499.99 is just under the manager limit and 500 is exactly on it, while 5000 is exactly on the director limit and 5000.01 is just over it.
- `no receipt comes first` uses an amount that would need the director, so it only passes when the receipt question is asked before the amounts.
- The complete rule is tested at nine of ten receipts, at eight of ten and with no expenses at all, which are the cases chapter 3 worked out by hand.
- `report satisfies complete` answers `true` or `false`, and `not (...)` turns that answer around for the tests where the rule should fail.

## When a limit moves by one word

Changing `is less than 500` to `is at most 500` looks like a small tidy up, and the tests catch it, because an expense of exactly 500 would then be approved automatically:

```program
in: think-09
show: changed-limit.rava lines 16-25
run: rava test changed-limit.rava
answer: changed-limit.test.txt
```

````aside
Coming from another language
In many languages tests live in a separate framework, with its own files and its own way of asserting. In Rava a test is an ordinary function next to the code it checks, and the comment above it is all that makes it a test.
````

````aside
Why Rava does it this way
The types and rules in this guide catch a whole class of mistakes, but they cannot know that the limit is 500 and not 501. Only someone who has read the policy knows that, and a test is where they write it down, next to the code, in a form that `rava test` can check every time the code changes.
````

## Try it

1. Add a test that a report with exactly two director expenses is routine.

````aside
Answer
The test builds a report with two expenses of 9000 and asks whether it satisfies the routine rule. Together with the test for three, it pins the limit from both sides.

```program
in: think-09/answer-1
show: policy.rava lines 95-107
run: rava test policy.rava
answer: test.txt
```
````

2. Move the `not expense.receipt` case down so that it comes just before `otherwise`, and run the tests again. They all still pass. Which expense does the policy now decide wrongly, and what test would catch it?

````aside
Answer
An expense under 500 without a receipt is now approved automatically, because the amount question is asked first. `no receipt comes first` still passes, since an expense of 9000 goes past both amount cases and reaches the receipt question. A test for a small expense without a receipt catches the move.

```program
in: think-09/answer-2
show: policy.rava lines 16-25
run: rava test policy.rava
answer: test.txt
```

The case it adds is at the end of the file, and it is worth keeping even after the receipt question moves back to the top.
````

## Where to go next

You have followed one policy from its words to a tested program that reads files, decides every expense and prints what it decided. The tour goes the other way, and shows each part of the language on its own, from values and functions to services and models.
