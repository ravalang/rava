# Choose the format where data leaves the program

Inside the program a report is made of types, and the moment it leaves, it has to take a format that something else reads, such as lines for a terminal, a page for a browser or a file for another program. This chapter writes a report as an HTML page, where an employee's name could contain characters that also mean something in HTML.

## A report as a page

`page` builds the review as HTML, and `main` turns it into the text of the page. One of the names contains a tag, the way a name typed into a form sometimes does.

```program
in: think-08
show: page.rava lines 34-50
run: rava run page.rava
answer: page.run.txt
```

The ampersand in Noor's name and the tags in Omar's arrive in the page as plain text, so a browser shows them as they were typed and never treats them as markup.

## Reading it

- `html"""..."""` is an HTML literal, and its value has the type `Html`. Rava checks its tags when it checks the program, so a literal with a tag closed by the wrong name is refused before anything runs.
- `${name}` inserts a String as text, which means that characters such as `<` and `&` are escaped on the way in, while the tags written in the literal stay tags.
- A hole accepts `String`, `Text` or `Html`, so another piece of `Html`, such as `${lines}`, goes in as markup. That is how `items` joins one `<li>` after another.
- `items` walks the list the same way `expenses` does in the whole program of the last chapter, with one case for the empty list and one for an expense followed by the rest.
- `render html` turns the `Html` value into the String a browser would receive. It does not open a server, and the page only goes somewhere when another part of the program sends it.
- `verdict` checks the report against the complete rule, so a page can only say "Paid" for a report that passed it.

## When an amount goes in as it is

An amount is a `Number`, and a page needs it written in a chosen way, so Rava refuses to insert one directly:

```program
in: think-08
show: raw-number.rava lines 33-36
run: rava check raw-number.rava
answer: raw-number.check.txt
```

## When a tag is closed by the wrong name

Rava reads the markup inside the literal, so a closing tag that does not match is refused, and the message shows the line with the right tag:

```program
in: think-08
show: wrong-tag.rava lines 33-36
run: rava check wrong-tag.rava
answer: wrong-tag.check.txt
```

````aside
Coming from another language
In many languages a page is built by joining strings, as in `"<li>" + name + "</li>"`. Every place that adds a name has to remember to escape it, and the one place that forgets lets a name like `<script>` run in the reader's browser.
````

````aside
Why Rava does it this way
The program knows which parts of a page are structure and which are data, and the literal keeps that knowledge in the type. Escaping then happens wherever data goes in, so nobody has to remember to do it, and the same report can still be written as terminal lines, a page or a file without changing the rules that decide it.
````

## Try it

1. Omar types his name as `Omar <script>alert(1)</script>`. Before you run the program, decide what the page will show.

````aside
Answer
The page shows the name exactly as he typed it, with `&lt;` and `&gt;` in place of the angle brackets, so a browser displays the text and never runs the script.

```program
in: think-08/answer-1
show: page.rava lines 52-60
run: rava run page.rava
answer: run.txt
```
````

2. `main` gives back the text of the page. What would it still take to show that page to someone in a browser?

````aside
Answer
A server that listens for requests, picks the page for the address that was asked for, and sends it back with a status. Each of those steps needs a grant of its own, and the tour's page on services builds one.
````

The last chapter tests the policy's limits, so that a change to a rule cannot pass unnoticed.
