# Decide every case

The policy gives each expense one of three answers, and this chapter writes the function that picks it. The order of the policy's sentences matters, and Rava makes sure that every answer is handled wherever an approval is turned into something else.

## The approval, in the policy's order

The policy says that an expense without a receipt always needs a manager, so that question comes first. Only an expense with a receipt reaches the amounts: under 500 it is approved automatically, up to 5,000 it needs a manager, and above that it needs the finance director.

```program
in: think-02
show: approvals.rava
run: rava run approvals.rava
answer: approvals.run.txt
```

The six expenses sit on the edges of the policy: 499.99 and 500 on either side of the first limit, 5,000 and 5,000.01 on either side of the second, and the last two without a receipt.

## Reading it

- `def approval(for expense of Expense) ret Approval` defines a function named `approval`. Callers give it an expense with the label `for:`, inside the function the expense is called `expense`, and the function returns an `Approval`.
- A `when` with nothing after it tries each condition from the top and takes the first one that is true, and `otherwise` catches whatever is left.
- `yield` gives the value of the branch that was taken, and `return` hands that value back to the caller.
- `is less than` and `is at most` compare numbers in words, so the limits read the way the policy states them: 500 is not less than 500, and 5,000 is at most 5,000.
- `wording(of decision of Approval)` uses `when decision` to match the answer, with one branch for each kind of `Approval`.
- `decide` joins the two, and `call wording(of: call approval(for: expense))` reads almost like a sentence.

## When a case is missing

If `wording` forgets the finance director, Rava refuses the program and says which answer still needs a branch:

```program
in: think-02
show: missing-case.rava lines 22-27
run: rava check missing-case.rava
answer: missing-case.check.txt
```

## When a label is wrong

The labels belong to the function, so a call that uses a label the function does not have is refused, and Rava shows the call the function accepts:

```program
in: think-02
show: wrong-label.rava lines 31-32
run: rava check wrong-label.rava
answer: wrong-label.check.txt
```

````aside
Coming from another language
In many languages the same decision is an `if` and `elif` chain over strings, and a chain that forgets one answer quietly returns nothing for it. Arguments are matched by their position, so `approval(expense)` says nothing about the part the expense plays, and a function with two arguments of the same type can be called with them swapped.
````

````aside
Why Rava does it this way
A policy is a list of cases, and a missing case is a question nobody has answered yet. Rava asks that question before the program runs, in every place that turns an approval into something else, so adding a fourth answer to the policy points to every decision that has to change.
````

## Try it

1. Move the receipt question below the two amount limits and run the program again. Which answer changes, and what does the policy say about it?

````aside
Answer
The last expense, 120 without a receipt, is now approved automatically, because the first amount limit matches before the receipt question is asked. The policy says that an expense without a receipt always needs a manager, so the program has to ask in the policy's order.

```program
in: think-02/answer-1
show: approvals.rava lines 11-20
run: rava run approvals.rava
answer: run.txt
```
````

2. Why does the program try both 5,000 and 5,000.01?

````aside
Answer
5,000 is the last amount that needs a manager and 5,000.01 is the first that needs the director, so together they show that `is at most` includes the limit. A program that only tried 120 and 9,000 would not notice if the limit had been written with `is less than` by mistake.
````

The next chapter looks at whole reports and writes the policy's two report rules, complete and routine, as rules.
