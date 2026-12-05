# What a program may touch

You will learn how to:

- give a program a way to write to the terminal;
- say in a function's signature which effects it has;
- see what a program asks for before it runs;
- hand a smaller grant to code that needs less.

## Writing to the terminal

Until now every program has given its answer back from `main`, and `rava run` has shown it. To write to the terminal itself, a program needs a `Console` value, and only the person who runs the program can hand one over, through a launch policy passed with `--grants`.

```program
in: tour-08
show: hello.rava
show: terminal.toml
run: rava run hello.rava --grants terminal.toml
answer: hello.run.txt
```

## Reading it

- `main(using console of Console)` receives the right to write to the terminal as an argument, and code can only write if it is handed that value. `main` passes it on to `greet`.
- `requires [Console]` says that a function uses the terminal, and Rava checks that every function which writes, or calls something that writes, says so.
- `Terminal.print line` gives back an `Outcome`, because a write can fail, for example when the output goes to a pipe that the reader has already closed. `main` turns each answer into an exit status with `Terminal.success()` or `Terminal.failure()`.
- In `terminal.toml`, `[bindings]` connects the argument labelled `using` to the grant named `terminal`, which is a console that may only `write`.
- `import Rava.Console as Terminal` names the module `Terminal`, so `Terminal.print line` reads as what it does.

## Before it runs

`rava inspect --permissions` reads the program without running it and lists what each argument of `main` asks for:

```program
in: tour-08
run: rava inspect --permissions hello.rava
answer: hello.permissions.txt
```

`rava plan` shows what one launch with a given policy would actually grant, again without running anything. The program asks for a console that may read and write, and the policy gives it only `write`.

```program
in: tour-08
run: rava plan hello.rava --grants terminal.toml
answer: hello.plan.txt
```

## A smaller grant for code that needs less

The next program can read and list the files in a `reports` folder. It makes a second grant from the first that may only read, and gives each grant to the same `listing` function.

```program
in: tour-08
show: folder.rava
show: policy.toml
run: rava run folder.rava --grants policy.toml
answer: folder.run.txt
```

With the whole grant, `listing` finds the two reports. With the smaller one, the same call is refused, because listing a folder is an action the smaller grant no longer has.

- `Files.restrict file read(to: [...], from: reports)` makes a new `FileRead` that keeps only the actions in the list. The original grant is unchanged, so `main` can still use it.
- `Files.list directory` gives back `Files.FilesIssue.Denied` when the grant does not allow listing, and `listing` handles that case like any other.
- `Files.root path()` is the top of the granted folder, and every path the program uses starts from there.
- `for each line in lines` prints the lines one by one, and stops with a failure status as soon as one print fails.

## When the policy leaves a grant out

Run with the terminal policy alone, the folder program does not start, and Rava names the argument that has no grant:

```program
in: tour-08
run: rava run folder.rava --grants terminal.toml
answer: folder.ungranted.txt
```

````aside
Coming from another language
In many languages a program may write to the terminal, read any file its user can read and open network connections, and the only way to know what it does is to read all of its code, including every library it uses.
````

````aside
Why Rava does it this way
The person who runs a program decides what it may touch, and they should be able to decide before it runs. Passing each grant as an argument and writing `requires` on every function that uses it keeps that decision visible in the signatures, in `rava inspect` and in `rava plan`. And a grant can only be made smaller, so handing part of the program a narrower one is a promise the program cannot break.
````

## Try it

1. Add a line to `main` that tries to make the read-only grant able to list again, by restricting it to `Read` and `List`. Before you run it, decide what happens.

````aside
Answer
The new restriction is refused with `Denied`, because a grant can only lose actions, and the read-only grant has no `List` to give back.

```program
in: tour-08/answer-1
show: folder.rava lines 27-41
run: rava run folder.rava --grants policy.toml
answer: run.txt
```
````

2. Change the policy so that the reports grant may only `read`, and leave the program as it is. What do both lines say now?

````aside
Answer
Both lines say "refused", because the person running the program never allowed listing, so neither the grant the program receives nor the read-only grant it makes can list.

```program
in: tour-08/answer-2
show: policy.toml
run: rava run folder.rava --grants policy.toml
answer: run.txt
```
````

## Recap

- A program can only write, read or connect with a grant it receives as an argument of `main`.
- A launch policy passed with `--grants` says which grants a run receives, and with which actions.
- `requires [...]` lists a function's effects, and Rava checks the list on every call.
- `rava inspect --permissions` and `rava plan` show what a program asks for and what it would get, without running it.
- A grant can be made smaller and handed on, and it can never be made larger again.

The exact rules are in the specification, under [effects and capability security](/docs/reference/specification#19-effects-and-capability-security). The next page writes the same data as JSON, HTML, Markdown and CSV, and shows what each format keeps.
