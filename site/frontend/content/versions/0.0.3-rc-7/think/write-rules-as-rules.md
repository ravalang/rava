# Write rules as rules

Two of the policy's rules are about whole reports, which are complete when at least 90% of their expenses have receipts and routine when at most two of their expenses need the director. This chapter gives each rule a name of its own, so that the rest of the program can ask about it instead of repeating its arithmetic.

## Two rules

The program keeps the approval from the last chapter and adds the two rules after it. The display opens on the new lines, and the rest of the program is above and below them.

```program
in: think-03
show: rules.rava lines 25-41
run: rava run rules.rava
answer: rules.run.txt
```

March has three expenses with receipts, and only Omar's needs the director, so it is complete and routine. April has three expenses for the director and one without a receipt, so it is neither.

## Reading it

- `rule complete for Report =` names a rule about a `Report`, and inside it `it` is the report being checked.
- `at least 90% of it.expenses as expense satisfy expense.receipt` counts the expenses with a receipt and compares that count with the whole list exactly, with no rounding.
- `from report.expenses as expense keep those where ...` keeps the expenses for which the condition is true, here the ones that need the director.
- `noun report names Report` lets a sentence say "report" for a `Report`, and `members director expenses of Report use director expenses` says what "director expenses" means for one.
- `A routine report must have at most 2 director expenses` is then a rule written as a sentence, and its name is `routine report`.
- `march satisfies complete` asks whether March meets the rule and answers `true` or `false`.

## When a sentence uses words Rava does not know

A sentence rule may only use words the program has defined, so a misspelled phrase is refused, and Rava suggests the phrase it knows:

```program
in: think-03
show: unknown-phrase.rava lines 39-41
run: rava check unknown-phrase.rava
answer: unknown-phrase.check.txt
```

````aside
Coming from another language
In many languages the 90% test would be a line such as `if receipts / len(expenses) >= 0.9` inside the payment code. The rule then has no name, every place that needs it writes it again, and a division in floating point can land just below 0.9 when the real answer is exactly 90%.
````

````aside
Why Rava does it this way
A rule with a name can be asked about anywhere, read on its own and changed in one place. The sentence form keeps the policy's own words in the program, so a reader can hold the two side by side and see that they say the same thing.
````

## Try it

1. Add a report with no expenses at all. Before you run it, decide whether you expect it to be complete, and whether you expect it to be routine.

````aside
Answer
An empty report is not complete, because a percentage test on an empty list is false in Rava, so a report with nothing in it never counts as 90% receipted. It is routine, because none of its expenses needs the director.

```program
in: think-03/answer-1
show: rules.rava lines 59-67
run: rava run rules.rava
answer: run.txt
```
````

2. A report has ten expenses. How many of them need receipts for the report to be complete?

````aside
Answer
It needs nine, because nine out of ten is exactly 90% and meets "at least 90%", while eight out of ten does not.
````

The next chapter makes the complete rule part of paying a report, so that only a report that has been checked can be paid.
