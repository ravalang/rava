# Your first Rava project

You will learn how to:

- run a program that lives in one file;
- start a project with `rava init` and split it into two modules;
- write a test and run it with `rava test`;
- read what Rava says when an import has no file behind it.

## One file

The smallest Rava program is a `main` function that returns a value.

```program
in: tour-01
show: hello.rava
run: rava run hello.rava
answer: hello.run.txt
```

Read `def main() ret String =` as "define `main`, which takes nothing and returns a String". The indented line below it is the body, and `return` gives back the result. `rava run` builds the program, runs it and shows the String that `main` returns. The program has not been given a way to write to the terminal, and a later page shows how a program is given one.

## A project

A program with more than one file lives in a project, which is a folder with a manifest called `rava.toml` that names the project and says which file holds each module. `rava init` makes one for you.

```bash
rava init first-project
```

It writes `rava.toml` and an `application.rava` with a small program to start from. Replace that program with the two files below and add the Greetings line to the manifest, so that it matches the one shown here.

```program
in: tour-01/project
show: greetings.rava
show: application.rava
show: rava.toml
run: rava run --manifest rava.toml
answer: run.txt
```

Run it from inside the `first-project` folder.

## Reading it

- Each file starts by naming its module with `domain`.
- `public def welcome` can be called from other modules, while a function without `public` stays private to its own module and Rava refuses a call to it from anywhere else.
- In `welcome(for name of String)`, callers write the label `for:`, and inside the function the value is called `name`. So a call reads like a sentence: `welcome(for: "Lina")`.
- `"Hello, ${name}."` puts the value of `name` into the String.
- `import Greetings as Greetings` lets this file use the Greetings module by that name, and `call Greetings.welcome(for: "Lina")` calls its function. Rava asks for `call` in front of every function call, so calls are easy to spot.
- In `rava.toml`, `[project]` gives the project's name and the versions of Rava, Unicode and Markdown it was written for. `[grants]` is empty, since this program reads and writes nothing. `[modules]` maps each module to its file, and Rava reads only the files listed there.

## A test

The function at the end of `application.rava` is a test, and `rava test` runs it.

```program
in: tour-01/project
run: rava test --manifest rava.toml
answer: test.txt
```

Lines that start with `##` are documentation for the declaration below them. `## @rava 1` opens a documentation block that Rava reads, and the `@test` line in it asks `rava test` to run the function. This test returns a `Bool`, so it passes when the answer is `true`. A function's name can be several words long, which lets a test say in plain words what it checks.

## An import with no file behind it

If `[modules]` leaves out the Greetings line, Rava refuses the import and says where to fix it:

```program
in: tour-01/unmapped
show: application.rava lines 1-6
show: rava.toml
run: rava check --manifest rava.toml
answer: check.txt
```

The import says which module a file uses, and the manifest says which file holds that module, so no code can come from a file that nobody listed.

## Try it

The project below has a test that fails, because `welcome` ignores the name it is given. Change `welcome` so that the test passes.

```program
in: tour-01/exercise/starter
show: application.rava
show: rava.toml
run: rava test --manifest rava.toml
answer: test.txt
```

````aside
Hint
Keep the label `for`, and put the value of `name` into the String the same way `greetings.rava` does.
````

````aside
Answer
```program
in: tour-01/exercise/solution
show: application.rava
run: rava test --manifest rava.toml
answer: test.txt
```
````

## Recap

- A program in one file runs with `rava run`, and `main` returns its answer.
- A project is a folder with a `rava.toml` that maps every module to its file.
- `public` lets other modules call a function, and `import` brings a module into a file by name.
- `## @rava 1` and `@test` mark a test, and `rava test` runs it.

The exact rules are in the specification, under [functions and arguments](/docs/reference/specification#7-functions-arguments-and-lexical-subjects) and [modules and packages](/docs/reference/specification#23-modules-packages-and-trusted-boundaries). The next page looks at the values a program works with.
