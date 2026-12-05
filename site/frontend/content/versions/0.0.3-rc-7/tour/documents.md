# Data and documents keep their structure

You will learn how to:

- build an HTML page in which inserted text always stays text;
- write the same data as JSON, Markdown and CSV;
- say how a number is written before it goes into JSON;
- read CSV back into rows.

## A page with a name in it

A name typed into a form can contain characters that also mean something in HTML, and an HTML literal keeps the name and the markup apart.

```program
in: tour-09
show: page.rava
run: rava run page.rava
answer: page.run.txt
```

The tags written in the literal stay tags, and the angle brackets in Lina's name arrive as `&lt;` and `&gt;`, so a browser shows them as text.

- `html"""..."""` is an HTML literal whose value has the type `Html`, and Rava checks its tags when it checks the program.
- `${name}` inserts a String as text, and a hole in an HTML literal accepts a `String`, a `Text` or another piece of `Html`.
- `render html` turns the `Html` value into the String a browser would receive.

## One record, four formats

The next program writes the same name and amount as JSON, HTML, Markdown and CSV, one line each. The name has a comma, which matters to CSV, and angle brackets, which matter to HTML and Markdown.

```program
in: tour-09
show: formats.rava
show: terminal.toml
run: rava run formats.rava --grants terminal.toml
answer: formats.run.txt
```

## Reading it

- `json"""..."""` is a JSON literal, and `render canonical json` writes it with its keys in a fixed order, so the same record always gives the same text.
- A JSON hole accepts a String, an Int, a Bool, another piece of JSON or a `FiniteDecimal`, but not a `Number`.
- `finite decimal(value: amount)` checks that the amount can be written in decimals without rounding, and gives back a `FiniteDecimal` when it can. One third cannot, so `as json` has a case for that too.
- `markdown"""..."""` is a Markdown literal, and the name it inserts is written with character references such as `&#60;`, so nothing in it can become a link, a heading or bold text.
- `Csv.render csv` writes rows of Strings, and puts the name in quotes because of its comma. `Csv.parse csv` reads the text back into rows, and the name comes back whole, comma and all.
- CSV knows only Strings, so the amount goes in as `"120.50"` and comes back as a String. Turning it back into a number is a separate step, as the Think in Rava chapter on carrying failures shows.

## When a number goes into JSON as it is

Inserting the `Number` directly is refused, and Rava shows the check to write instead:

```program
in: tour-09
show: raw-number.rava lines 6-8
run: rava check raw-number.rava
answer: raw-number.check.txt
```

````aside
Coming from another language
In many languages a page or a JSON document is built by joining strings, and every place that adds a value has to remember to escape it. Numbers are floating point, so a total such as 0.1 plus 0.2 goes into JSON as `0.30000000000000004`, or is rounded somewhere without anyone deciding how.
````

````aside
Why Rava does it this way
Each format has its own rules about which characters mean structure, and a literal for each format lets Rava apply those rules wherever data goes in, so nobody has to remember to. Asking for a `FiniteDecimal` in JSON makes the one real decision visible, which is what to do with an amount that has no exact decimal form.
````

## Try it

1. Change the name to `Okafor, Lina "LJ"`, with the quotes typed as `\"` inside the String. Before you run it, decide which of the four lines change, and how.

````aside
Answer
JSON puts a backslash before each quote, HTML leaves the quotes as they are because they mean nothing in the text of a paragraph, and Markdown writes them as `&#34;`. CSV doubles each quote inside the quoted field when it writes it, and reading it back gives the name exactly as it was.

```program
in: tour-09/answer-1
show: formats.rava lines 35-38
run: rava run formats.rava --grants terminal.toml
answer: run.txt
```
````

2. An amount of one third is a perfectly good `Number` in Rava. What does `as json` write for it, and why does it not simply round?

````aside
Answer
It writes "the amount has no exact decimal form", because `finite decimal` refuses a value whose decimals never end. Rounding would change the amount, and the program should decide how and where to round, for example to cents, before the amount goes into JSON.
````

## Recap

- HTML, JSON and Markdown literals keep structure and data apart, and inserted Strings always stay text.
- A hole accepts only the types that its format can write safely.
- `finite decimal` checks that a `Number` can be written in decimals before it goes into JSON.
- CSV holds rows of Strings, and `Csv.parse csv` reads back exactly what `Csv.render csv` wrote.

The exact rules are in the specification, under [strings, text and basic data](/docs/reference/specification#5-strings-text-and-basic-data) and [native structured media](/docs/reference/specification#21-native-structured-media). The next page runs work at the same time and makes sure that what has finished is kept.
