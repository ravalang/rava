# Start from the words

Think in Rava follows one policy from its first words to a finished program that checks every expense against it, refuses what it forbids, explains each decision and touches only the files it was given. This first chapter decides nothing yet and only writes down what the policy talks about, so that every later step has the right words to work with.

## The policy

Every chapter works with the same expense policy, written for these pages:

> An expense with a receipt is approved automatically when it is under 500, needs a manager up to 5,000 and needs the finance director above that. An expense without a receipt always needs a manager. A report is paid only when it is complete, which means that at least 90% of its expenses have receipts. A report is routine when at most two of its expenses need the director, and any other report is flagged for audit but still paid.

Read it once more and look for two kinds of words: the things it talks about, and the answers it can give.

## The things and the answers

The policy talks about expenses, each with an employee, an amount and a receipt that is either there or not, and about reports, which are lists of expenses. For each expense it gives one of three answers: it is approved automatically, it needs a manager, or it needs the finance director. Here they are as Rava types, with a report of two expenses to look at.

```program
in: think-01
show: expenses.rava
run: rava run expenses.rava
answer: expenses.run.txt
```

Save the program as `expenses.rava` and run it with the command above.

## Reading it

- `type Expense has` starts a record, a value made of named fields. Each field gives its name and then its type, and `and` joins them, so the declaration reads much like the sentence it came from.
- `Number` holds exact decimal amounts, and the answer shows `120.50` as `120.5` because both are the same number.
- `type Approval is either` lists the three answers, and a value of type `Approval` can only ever be one of them.
- A `Report` has one field, `expenses`, which is a `List of Expense`.
- In `main`, each expense is built by naming every field, so their order does not matter and a reader can see what each value means.
- `rava run` checks the program, runs `main` and shows the value it returns, while the program itself prints nothing and pays nobody, because it has no way to do either yet.

## When the words are not kept

If an expense leaves out a field, Rava refuses the program before it runs and says which field is missing:

```program
in: think-01
show: forgotten-field.rava lines 14-20
run: rava check forgotten-field.rava
answer: forgotten-field.check.txt
```

A misspelled field name is refused in the same way, and Rava suggests the name it expected:

```program
in: think-01
show: misspelled-field.rava lines 14-20
run: rava check misspelled-field.rava
answer: misspelled-field.check.txt
```

`rava check` reads a program and reports what is wrong without running it, and it prints nothing when everything is right.

````aside
Coming from another language
In many languages the same expense would be a dictionary or an object, and one without a receipt would be accepted until some later line tried to read it. An approval would often be a string such as `"manager"`, where `"manger"` is just another string. In Rava, `Approval.Manger` is refused before the program runs, and Rava suggests `Approval.Manager` in its place.
````

````aside
Why Rava does it this way
The policy gives exactly three answers for an expense, so the type gives exactly three as well. When the next chapter turns an approval into words, Rava checks that all three are covered, and if the company adds a fourth answer one day, Rava asks what should happen for it in every place that decides.
````

## Try it

1. Change Lina's amount from `120.50` to `120.505`. Before you run the program again, say what you expect it to show.

````aside
Answer
The amount comes back as `120.505`, with nothing rounded and no tiny error added, because a `Number` keeps every decimal you write.

```program
in: think-01/answer-1
show: expenses.rava lines 14-20
run: rava run expenses.rava
answer: run.txt
```
````

2. Add a third expense to the report: Ada spent 80 and has no receipt.

````aside
Answer
Add one more `Expense` to the list, with a comma after Noor's.

```program
in: think-01/answer-2
show: expenses.rava lines 14-21
run: rava run expenses.rava
answer: run.txt
```
````

3. Which facts in an expense does this program take on trust?

````aside
Answer
It takes all three on trust, since nothing here checks that Lina works for the company, that an amount is above zero or that a receipt was really handed in. Later chapters check what can be checked when reports are read from files.
````

The next chapter decides the approval for each expense, in the order the policy gives.
