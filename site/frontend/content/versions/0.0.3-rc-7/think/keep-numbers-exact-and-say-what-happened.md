# Keep numbers exact, and say what happened

This chapter puts the earlier chapters together into one program that reads the three monthly reports, decides every expense, checks each report against the two rules and prints what it decided to the terminal. Writing to the terminal needs a grant, just like reading files, and a write can fail, so the program also has to decide what happens when one does.

## The whole program

The program has one section for each chapter, and the display opens on the last two functions, `review` and `main`. The policy now grants the terminal as well as the reports folder, which holds the same three reports as in the last chapter.

```program
in: think-07
show: expenses.rava lines 191-215
show: policy.toml
show: reports/march.csv
show: reports/april.csv
show: reports/may.csv
run: rava run expenses.rava --grants policy.toml
answer: expenses.run.txt
```

March has receipts for nine of its ten expenses and only Omar's 9000 needs the director, so it is paid and routine. April has receipts for three of its five expenses and three that need the director, so it is neither paid nor routine. May stops at line 3, where Noor's amount has the letter O in it.

## Reading it

- Amounts are of type `Number`, which holds decimals exactly, so March's total is exactly 13984.60 and no stray digits creep in while the amounts are added up.
- `money` writes an amount with two decimal places using `render decimal`, which never rounds. When an amount needs more places than two, `render decimal` fails, and `money` writes the exact fraction instead.
- `report should satisfy routine report` checks the routine rule and gives back a review instead of a failure, and the report is routine when `review.concerns` is empty.
- `print line` writes one line through the `Console` value it is given, and since a write can fail, its answer is an `Outcome` that has to be used.
- `perform (...)?` runs a print and passes a failed write on, which is why `review` says in its type, `ret Outcome of Unit because Terminal.PrintFailure`, that it can fail in the same way.
- A report that cannot be read is decided inside `review`, which prints the reason and lets the run go on to the next report. A failed print goes up to `main`, which stops and returns `Terminal.failure()`, because a program that cannot write has no other way to say what happened.
- In `policy.toml`, `using` is the label of the console argument of `main`, and it is bound to a grant that may only write to the terminal.

## When an amount is printed as it is

Putting `expense.amount` straight into the line is refused, because a line is made of Strings and an amount has to be written in a chosen way first:

```program
in: think-07
show: raw-amount.rava lines 141-152
run: rava check raw-amount.rava
answer: raw-amount.check.txt
```

````aside
Coming from another language
In many languages amounts are floating point numbers, so 0.1 plus 0.2 is 0.30000000000000004, and printing with two places rounds the error away without telling anyone. A failed write to the terminal is often ignored, and the program carries on as if its output had been seen.
````

````aside
Why Rava does it this way
An expense report is a record of money that someone will be paid, so the program keeps every amount exactly as it was written and shows the exact value when two places are not enough. And a program that decides things has to be able to tell someone what it decided, so a failed write is a result like any other, with a place in the program where it is handled.
````

## Try it

1. Change Ada's amount in March from 80.00 to 80.005 and run the program again. What do her line and the total show now?

````aside
Answer
Both are written as fractions, 16001/200 for Ada and 2796921/200 for the total, because neither can be written with two decimal places without rounding, and `money` never rounds.

```program
in: think-07/answer-1
show: reports/march.csv lines 4-4
show: expenses.rava lines 134-139
run: rava run expenses.rava --grants policy.toml
answer: run.txt
```
````

2. Why does `review` print the reason when a report cannot be read, but pass a failed print on to `main`?

````aside
Answer
A report that cannot be read is something the person running the program needs to know about, and printing the reason is the decision. A failed print means the program cannot tell anyone anything, so `review` cannot decide it, and `main` ends the run with a failure status that the shell can see.
````

The next chapter writes a report as a web page, where a name has to stay a name even when it looks like markup.
