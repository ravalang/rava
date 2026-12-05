# Values that keep their meaning

You will learn how to:

- add decimal numbers and get the exact answer;
- tell whole numbers and decimal numbers apart, and convert from one to the other;
- put values into a String, on one line or several;
- read what Rava says when two kinds of number meet, and when a division might fail.

## Exact decimals

Before you run this program, decide what you expect it to answer.

```program
in: tour-02
show: exact.rava
run: rava run exact.rava
answer: exact.run.txt
```

In Rava, `0.1` means exactly one tenth, so one tenth plus two tenths is exactly three tenths, and `==` answers `true`. The type of these numbers is `Number`, which holds every decimal you can write without rounding it.

## Whole numbers and decimals

A small café order uses both kinds of number: a count of cups and a price.

```program
in: tour-02
show: order.rava
run: rava run order.rava
answer: order.run.txt
```

## Reading it

- `let name be "Lina"` gives the value a name, which means the same value for as long as it exists, so a second `let` with the same name is refused.
- `3` on its own is an `Int`, a whole number that can be negative, while `3.20` is a `Number`, and Rava keeps the two apart, so the count of cups is never mistaken for an amount of money.
- `call as number(value: cups)` turns the `Int` into a `Number`, so that it can be multiplied by the price.
- The multiplication and `paid - total` are exact, so the total is 9.6 and the change is 0.4, where many languages would show 9.600000000000001 and 0.3999999999999986.
- `"""` starts a String that spans several lines. The closing `"""` stands on a line of its own, and its indentation is removed from every line above it.
- A hole such as `${total}` puts the value of a name into a String. A Number appears in its shortest exact form, which is why 10.00 shows as 10, and Think in Rava shows how to [write amounts with two places](/docs/think/keep-numbers-exact-and-say-what-happened).

## When a count meets a price

Without the conversion, Rava refuses to multiply a `Number` by an `Int`:

```program
in: tour-02
show: no-conversion.rava lines 6-8
run: rava check no-conversion.rava
answer: no-conversion.check.txt
```

## When a division might fail

Dividing by zero has no answer, so `/` gives back either the result or the reason it has none, and a hole cannot hold that until you decide which:

```program
in: tour-02
show: split.rava
run: rava check split.rava
answer: split.check.txt
```

The page on [outcomes](/docs/tour/outcomes) shows how to take the result out and what to do when there is none.

````aside
Coming from another language
In many languages `0.1 + 0.2 == 0.3` is false, because decimals are stored as binary fractions that are slightly off, and `3 * 3.20` quietly turns a whole number into a decimal. A division by zero either crashes the program or gives a special value such as infinity that travels on into later results.
````

````aside
Why Rava does it this way
Programs that handle money, measures and counts need the answer a person would get on paper, which exact numbers give, and keeping whole numbers and decimals apart means every conversion is written where you can see it.
````

## Try it

1. Write the number of cups straight into the multiplication, as `price * 3`. Does it still need `as number`?

````aside
Answer
It does not, because a whole number written as a literal takes the type of the number next to it, so `3` is read as a `Number` here. Only a name or an expression that is an `Int` needs the conversion.

```program
in: tour-02/answer-1
show: order.rava lines 6-8
run: rava run order.rava
answer: run.txt
```
````

2. The café wants to show its greeting template to the staff, with `${name}` still in it. How do you write a String that keeps the hole as text?

````aside
Answer
You can write `literal"..."`, which turns holes off for the whole String, or `$$`, which writes a single dollar sign, so `$${name}` is not a hole either.

```program
in: tour-02/answer-2
show: template.rava
run: rava run template.rava
answer: run.txt
```
````

## Recap

- `Number` holds decimals exactly, and `Int` holds whole numbers.
- `call as number(value: ...)` turns an `Int` into a `Number`, and a literal such as `3` adapts on its own.
- `${name}` puts a value into a String, and `"""` starts a String of several lines.
- `/` can fail, so its answer has to be opened before it is used.

The exact rules are in the specification, under [values and numerical meaning](/docs/reference/specification#4-values-and-numerical-meaning) and [strings and text](/docs/reference/specification#5-strings-text-and-basic-data). The next page gives calculations names of their own, as functions.
