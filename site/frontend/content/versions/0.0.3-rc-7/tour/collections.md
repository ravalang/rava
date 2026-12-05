# Lists, in the order you would say it

You will learn how to:

- keep, sort and change the items of a list in one query that reads from top to bottom;
- ask a question about a whole list, such as whether all of its items or most of them pass a test;
- group items by a key and join two lists, keeping the items that have no match;
- carry a running total through a list with `repeat`.

## A query

A query starts from a list and applies one step at a time, in the order you would explain it to someone.

```program
in: tour-06
show: query.rava
run: rava run query.rava
answer: query.run.txt
```

## Reading it

- `from [3, 1, 5, 2] as value` starts from the list and names each item `value`.
- `keep those where value is at least 3` keeps 3 and 5.
- `then sort by value descending` puts 5 before 3.
- `then transform each to value * 2 as doubled` doubles each one and gives the new items the name `doubled`.
- Each step finishes before the next one starts, so you can follow the list by hand: `[3, 5]`, then `[5, 3]`, then `[10, 6]`.

## Questions about a whole list

Sometimes you need one answer about all the items, such as whether every sale is positive or whether most of them are large.

```program
in: tour-06
show: questions.rava lines 7-18
run: rava run questions.rava
answer: questions.run.txt
```

- `all sales as sale satisfy ...` is true when every sale passes the test, and `any` when at least one does.
- `at least 2 of sales as sale satisfy ...` counts the sales that pass and compares the count with 2.
- `most of` means more than half, and only one of the three sales is at least 5.
- `==` compares two values, and `is greater than` compares two numbers.

## Grouping and joining

A sales report asks how much each region sold, and which regions sold nothing at all.

```program
in: tour-06
show: sales.rava lines 14-40
run: rava run sales.rava
answer: sales.run.txt
```

- `group by sale.region as group` puts the sales of each region together. Each `group` has a `key`, the region, and `items`, the sales.
- `summarize` turns one group into one `RegionalTotal`, and `then calculate sum of sale.amount` adds up the group's amounts.
- `left join with totals as total on region.name is total.region into pair` pairs each region with its total, and keeps a region even when it has no total.
- The right side of each pair is an `Option of RegionalTotal`, which is `present` with the total or `absent`, so South comes through with nothing on its right.
- `line` handles both, and says "no sales" for a region that has none.

## When a missing total is read as if it were there

Reading `pair.right.total` without asking whether the total is present is refused, because for South there is no total to read:

```program
in: tour-06
show: absent-total.rava lines 19-22
run: rava check absent-total.rava
answer: absent-total.check.txt
```

````aside
Coming from another language
In many languages the same report is a loop that fills a dictionary, followed by a second loop over the regions that looks each one up and quietly gets `None`, `undefined` or 0 for South. A query in Rava reads in the same order as the explanation, and a region with no sales stays visible as `absent` until you decide what it means.
````

````aside
Why Rava does it this way
A report that shows 0 for South says that South sold nothing, while a report that shows nothing says that South has no record at all. Those are different facts, so the join keeps them apart, and the choice between them stays with the code that writes the report.
````

## Try it

1. Write a function that adds up a list of whole numbers with `repeat` instead of `calculate sum`, carrying the rest of the list and the total so far from one round to the next. Check it with a list that has a negative number, and with an empty list.

````aside
Hint
Start with `repeat with state be (values, 0)`. `state.left` is the rest of the list and `state.right` is the total. `finish with` gives the answer, and `next with` starts the next round.
````

````aside
Answer
An empty list finishes at once with 0, and each other round adds one item to the total and passes the rest of the list on. Rava also has a built-in `total(in:)` that does the same, which is why this one needs another name.

```program
in: tour-06/answer-1
show: added-up.rava
run: rava run added-up.rava
answer: run.txt
```
````

2. Your manager asks for South to show 0 instead of "no sales". Where would you make that change, and why not in the join?

````aside
Answer
In `line`, in its `is absent` branch, because that is where the report decides how to show a region with no total. The join only says that South has no sales on record, and other code that uses the same join might need to know that.
````

## Recap

- A query starts with `from ... as ...` and applies `keep those where`, `sort by` and `transform each to` in order.
- `all`, `any`, `at least N of` and `most of` ask one question about a whole list.
- `group by` gathers items under a key, and `left join` keeps the items that have no match as `absent`.
- `repeat` carries state from one round to the next, `next with` starts a round and `finish with` gives the answer.

The exact rules are in the specification, under [collection truth](/docs/reference/specification#14-collection-truth-and-quantification) and [collection transformation](/docs/reference/specification#15-narrative-collection-transformation). The next page turns a question about a list into a rule with a name.
