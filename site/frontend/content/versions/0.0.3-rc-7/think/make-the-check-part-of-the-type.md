# Make the check part of the type

The policy pays a report only when it is complete. In many programs that promise lives in a comment, and every caller has to remember to check first. In this chapter the payment asks for a report that has passed the complete rule, and Rava refuses any call that hands it a report nobody checked.

## Paying a checked report

`payment` asks for a checked report, and `settle` is the only place that checks one. A report that passes is paid, and one that fails says why.

```program
in: think-04
show: payment.rava lines 36-50
run: rava run payment.rava
answer: payment.run.txt
```

March is complete and is paid in full. April has receipts for three of its four expenses, which is 75%, and the answer says which expense is missing one.

## Reading it

- `Validated of Report by complete` is a report together with the proof that it passed the rule named `complete`, and the only way to get one is to check a report against that rule.
- `report must satisfy complete` does the check and gives back either the checked report or a description of what went wrong, and `when` handles both.
- `is perfect with checked then` is the branch for a report that passed, where `checked` is the checked report and `checked.value` is the report inside it.
- `is imperfect with violation then` is the branch for a report that failed, where `violation.explanation` says which rule failed, how many expenses held and which did not. `plain text` turns that explanation into a String.
- `then calculate sum of expense.amount` adds up the amounts, exactly.
- A hole in a String, such as `${total}`, holds one name, so the total and the reason are named with `let` before they go in.

## When a report is paid without a check

A function that passes an ordinary report to `payment` is refused, and Rava names both the type it needs and the type it was given:

```program
in: think-04
show: unchecked.rava lines 43-44
run: rava check unchecked.rava
answer: unchecked.check.txt
```

````aside
Coming from another language
In many languages `pay(report)` takes any report, and the check is a convention that each caller has to keep. A new caller that forgets it compiles and runs, and the mistake shows up as money paid for an incomplete report.
````

````aside
Why Rava does it this way
The rule and the payment are separate pieces of code, but the policy ties them together. Putting the rule in the payment's type keeps them tied, so the signature of `payment` says what the policy says, and no caller can skip the check by accident.
````

## Try it

1. Give Noor's expense in April a receipt and run the program again. What is April's answer now?

````aside
Answer
April is paid 21600, since all four of its expenses now have receipts and the report passes the complete rule.

```program
in: think-04/answer-1
show: payment.rava lines 60-68
run: rava run payment.rava
answer: run.txt
```
````

2. If a checked report gets one more expense later, can it still be paid without another check?

````aside
Answer
It cannot, because a report with one more expense is a new value, and the proof belongs to the report that was checked. The new report has to pass the rule again before `payment` accepts it.
````

The next chapter turns rows of text into expenses, where a row can be wrong in ways the types alone cannot catch.
