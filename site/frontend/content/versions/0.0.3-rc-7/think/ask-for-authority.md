# Ask for authority, never assume it

Until now every program has worked on values written into its own code. Reading a report means reading a file, and a Rava program can only read the files that the person running it grants, in a folder they name when they start it. This chapter reads the three monthly reports and shows how to see what a program may touch before it runs.

## Reading the reports

The program reads `march.csv`, `april.csv` and `may.csv` from a folder called `reports`, using the row reading from the last chapter. A small file next to it, the launch policy, grants that folder for reading and nothing else. The three reports are shown after the policy, and each one starts with a header row, followed by one expense per line. To run the program yourself, save them in a `reports` folder next to `reports.rava` and `policy.toml`.

```program
in: think-06
show: reports.rava lines 57-88
show: policy.toml
show: reports/march.csv
show: reports/april.csv
show: reports/may.csv
run: rava run reports.rava --grants policy.toml
answer: reports.run.txt
```

March and April are read in full. In May, line 3 has the letter O in its amount, so the report stops there and says which line to fix.

## Reading it

- `main(reports of FileRead)` receives the right to read files as an argument, and only code that is handed this value can read a file, so `main` passes it on to `summary`, which passes it to `read report`.
- `requires [FileRead]` says that a function reads files, and Rava checks that every function that reads, or calls something that reads, says so.
- `read report` names each stage of reading: the name becomes a `file` path, the path becomes `bytes`, the bytes become `text`, and the text becomes `rows`. Each `?` passes a failure on, and `because BadName` and the others turn it into the matching case of `ReportIssue`.
- In `policy.toml`, `[bindings]` connects the argument `reports` to the grant of the same name, which may `read` the files directly inside the `reports` folder.
- `--grants policy.toml` gives the policy to the program when it starts.

## What the program may touch, before it runs

`rava inspect --permissions` reads the program without running it and lists what it asks for:

```program
in: think-06
run: rava inspect --permissions reports.rava
answer: reports.permissions.txt
```

`rava plan` shows what one launch would grant, and with what limits, again without running anything:

```program
in: think-06
run: rava plan reports.rava --grants policy.toml
answer: reports.plan.txt
```

## When nothing is granted

Started without a policy, the program does not run at all:

```program
in: think-06
run: rava run reports.rava
answer: reports.ungranted.txt
```

## When a function reads without saying so

If `read report` leaves out `requires [FileRead]`, Rava refuses the call that reads the file and says what to add:

```program
in: think-06
show: no-requires.rava lines 57-60
run: rava check no-requires.rava
answer: no-requires.check.txt
```

````aside
Coming from another language
In many languages a script may read any file that the person running it can read, and the only way to know what it touches is to read all of its code. A library deep inside it can open a file, or send one somewhere, and nothing in its signature says so.
````

````aside
Why Rava does it this way
The person who runs a program is the one who decides what it may touch, and they should be able to decide before it runs. Passing the grant as an argument, and writing `requires` on every function that uses it, makes that decision visible in the signatures, in `rava inspect` and in `rava plan`.
````

## Try it

1. Add `../policy.toml` as a fourth report and run the program again. Can it read the policy file next to the folder?

````aside
Answer
It cannot, because `path` refuses a name that leads out of the folder, so the program cannot even name a file outside it, and `summary` reports that the file cannot be read.

```program
in: think-06/answer-1
show: reports.rava lines 83-89
run: rava run reports.rava --grants policy.toml
answer: run.txt
```
````

2. `summary` never calls `read file` itself. Why does it still need `requires [FileRead]`?

````aside
Answer
It calls `read report`, which reads files, and a function has to permit every effect of the functions it calls. That keeps the chain of `requires` unbroken from `main` down to the line that reads, so reading any signature on the way tells you that files are involved.
````

The next chapter puts the whole program together and prints each report's decisions to the terminal.
