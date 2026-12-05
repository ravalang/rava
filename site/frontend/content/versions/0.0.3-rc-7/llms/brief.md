## Rava in brief

Rava looks a little like Python, but it is stricter and reads more like English, so code written from habit in another language usually does not compile. These are the rules that matter most when you write Rava 0.0.3. Every example below was compiled and run with rava 0.0.3-rc-7, and the answers shown are the ones it gave.

### Values, names and Strings

- You name a value with `let total be 3`, since Rava has no `=` for this, and a name cannot be given a second value in the same function.
- `3` is an Int and `3.20` is a Number, which is an exact decimal, so `0.1 + 0.2 is 0.3` is true. Rava never mixes the two on its own, so you turn an Int into a Number with `call as number(value: cups)`.
- A hole in a String holds one name, as in `"Hello, ${name}."`. To show a field or the result of a call, give it a name with `let` first. A hole takes a String, Text, Int, Nat, Number or Bool, and no List or record.
- A module file starts with `domain Name`. A comment starts with `#`, and a line that starts with `##` documents the declaration below it.

```program
in: llms/values
show: values.rava
run: rava run values.rava
answer: values.run.txt
```

### Functions and calls

- In `def bill(for cups of Int, at price of Number) ret Number =`, each argument has the label that callers write (`for`), the name used inside the function (`cups`) and its type. `ret` gives the type of the result, and the body gives it back with `return`.
- Every call starts with `call` and labels every argument, as in `call bill(for: 3, at: 3.20)`. An argument declared with `default` can be left out.
- A function name can be several lowercase words, such as `largest first`, as long as none of them is a keyword such as `with`. Argument names are one word.
- `with any Item` after a function's name lets it work for any type, which the call fills in.

### Types and decisions

- A record lists its fields: `type Expense has employee of String and amount of Number`, usually one field per line. You build one with `Expense { employee: "Lina", amount: 120.50 }` and read a field with `expense.amount`.
- A choice lists its cases: `type Approval is either Automatic or Manager or Refused with String`. A value of it is written `Approval.Automatic`, or `Approval.Refused with "over the limit"` when the case carries a value.
- Rava uses `when` where other languages use `if`. With conditions below it, `when` takes the first one that holds, and `otherwise` covers everything else. With a value and `is` arms, as in `when decision`, it matches the cases of a choice, and Rava refuses it when a case is left out. Each arm gives its value with `yield`.
- Comparisons are written in words: `is`, `is not`, `is less than`, `is at most`, `is at least` and `is greater than`, joined with `and`, `or` and `not`.

```program
in: llms/choices
show: approvals.rava
run: rava run approvals.rava
answer: approvals.run.txt
```

### Lists

- A List is written `[3, 1, 5, 2]`, and every element has the same type.
- A query starts with `from values as value` and continues with steps such as `keep those where value is at least 2`, `then sort by value descending`, `then transform each to value * 10 as tens` and `then calculate sum of expense.amount`.
- `call size(of: names)` counts the elements, and gives a Nat.

```program
in: llms/lists
show: lists.rava
run: rava run lists.rava
answer: lists.run.txt
```

### Success and failure

- Division gives an Outcome, because the divisor could be zero. A value of `Outcome of Number because Issue` is either `perfect with` a Number or `imperfect with` an Issue.
- `?` after an Outcome gives its value, or returns its failure from the function at once. `because Issue.Arithmetic` after the `?` wraps the failure in a case of your own choice first.
- You read an Outcome with `when`, using arms such as `is perfect with amount` and `is imperfect with Issue.NoPeople`. `_` stands for a value you do not need.

```program
in: llms/outcomes
show: share.rava
run: rava run share.rava
answer: share.run.txt
```

### Rules

- `rule complete for Report = at least 90% of it.expenses as expense satisfy expense.receipt` names a rule, and `it` is the value being checked.
- `report satisfies complete` gives a Bool. `report must satisfy complete` gives an Outcome, and its perfect value is a `Validated of Report by complete`, so a function that asks for that type can only ever receive a checked report. The imperfect value explains which part failed.
- A rule can also be a sentence. `noun report names Report` and `members large expenses of Report use large expenses` give it its words, and `A routine report must have at most 1 large expenses` then makes `routine report` a rule.

```program
in: llms/rules
show: payments.rava
run: rava run payments.rava
answer: payments.run.txt
```

### What a program may touch

- A function that writes to the terminal, reads or writes files, uses the network, the clock or randomness says so with `requires [Console]` and receives that authority as an argument, such as `using console of Console`. Code without them can touch nothing.
- `main` receives its authority from a launch policy, given with `rava run hello.rava --grants terminal.toml`. Without one, Rava refuses to start a program that asks for any.
- `perform call ...?` runs a call whose only result is success or failure.
- `import Rava.Console as Terminal` brings in a module of the standard library under a name of your choice.

```program
in: llms/terminal
show: hello.rava
show: terminal.toml
run: rava run hello.rava --grants terminal.toml
answer: hello.run.txt
```

### Projects and tests

- A project is a folder with a `rava.toml` that maps every module to its file under `[modules]`, and Rava reads only the files listed there.
- `public def` lets other modules call a function, and `import Tips as Tips` lets a file use the Tips module by that name.
- A test is a function that returns a Bool, with `## @rava 1` and `## @test` on the two lines above it. Its name may be several words, but no digits. `rava test --manifest rava.toml` runs every test.

```program
in: llms/project
show: tips.rava
show: application.rava
show: rava.toml
run: rava test --manifest rava.toml
answer: test.txt
```

### What Rava says about the usual mistakes

Writing `=` instead of `be`:

```program
in: llms/mistakes
show: equals.rava
run: rava check equals.rava
answer: equals.check.txt
```

Leaving out `call` or a label:

```program
in: llms/mistakes
show: call.rava
run: rava check call.rava
answer: call.check.txt
```

Putting a field inside a hole:

```program
in: llms/mistakes
show: hole.rava
run: rava check hole.rava
answer: hole.check.txt
```

Using the result of a division as a Number:

```program
in: llms/mistakes
show: division.rava
run: rava check division.rava
answer: division.check.txt
```

### Commands

- `rava run file.rava` builds and runs one file, and `rava check file.rava` only checks it.
- In a project, add `--manifest rava.toml` instead of naming a file.
- `rava test --manifest rava.toml` runs the tests, and `rava build -o name --manifest rava.toml` writes a native executable.
- `rava format file.rava` lays out a file the standard way.
