# Carry failures to where they are decided

Real reports arrive as rows of text, and a row can be wrong in ways a type cannot prevent: an amount typed with a letter O instead of a zero, a receipt column that says "maybe", a field that is missing. This chapter turns a row into an expense when it can, and into a reason when it cannot, and passes that reason on to the part of the program that decides what to do about it.

## A row becomes an expense, or a reason

```program
in: think-05
show: rows.rava
run: rava run rows.rava
answer: rows.run.txt
```

Lina's row becomes an expense. Noor's amount has a letter O in it, Ada's receipt column says "maybe", and Omar's row has only two fields, so each of those comes back as a bad row with its line number.

## Reading it

- `type ReportIssue is either BadRow with Nat` lists what can go wrong while reading, in the policy's words, and for now its one case is a bad row that carries the row's line number.
- `ret Outcome of Expense because ReportIssue` says that `expense` gives back either an `Expense` or a `ReportIssue`, and the caller has to handle both.
- `perfect with` and `imperfect with` build those two kinds of answer.
- `extract item at position from row` looks up a field and answers `present` or `absent`, so a short row is a case to handle and never a crash.
- The `?` after a call passes a failure straight on to the caller of `expense`, and when the call succeeds it hands over the value inside, which is how the first three lines of `expense` read three fields without a `when` for each.
- Each `let` gives a name to one stage, `employee`, `written`, `mark`, `amount` and `receipt`, and a name means the same thing for as long as it exists.

## When a failure is ignored

Without the `?`, `employee` is the whole answer of `field`, which might be a failure, and Rava refuses to put it where a String is needed:

```program
in: think-05
show: no-question-mark.rava lines 20-24
run: rava check no-question-mark.rava
answer: no-question-mark.check.txt
```

## When a name is used twice

Giving a second value the name `written` is refused, because a name may only ever mean one thing:

```program
in: think-05
show: same-name.rava lines 20-24
run: rava check same-name.rava
answer: same-name.check.txt
```

````aside
Coming from another language
In many languages a bad amount raises an exception deep inside the parser, and it is caught somewhere far away, or not caught at all. A line such as `line = line.strip()` gives an old name a new value, and a reader has to track which `line` is meant at each point.
````

````aside
Why Rava does it this way
The function that reads a row knows that the row is bad, but it does not know what the program should do about it. Returning the reason as a value lets the part that does know, the one that prints the report, decide, and the type makes sure that no caller can quietly drop it.
````

## Try it

1. Add the row `["Noor", "-50", "yes"]` as line 6 and run the program. It comes back as an expense of -50, so change `expense` so that a negative amount is a bad row too.

````aside
Answer
A guard after the pattern keeps only amounts of at least 0, and `otherwise` turns everything else into a bad row, both a parse failure and a negative amount.

```program
in: think-05/answer-1
show: rows.rava lines 25-29
run: rava run rows.rava
answer: run.txt
```
````

2. Why does `ReportIssue` carry a line number instead of the whole row?

````aside
Answer
The line number is what a person needs to find the row and fix it, and it says nothing about the expense itself. A message that repeated the whole row could put someone's details in a log where they do not belong.
````

The next chapter reads the reports from files, and the program has to ask for permission to do it.
