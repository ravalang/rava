# Resources, tasks and stopping

You will learn how to:

- open a file, read it in pieces and close it;
- see how Rava makes sure a resource is closed exactly once;
- run several jobs as tasks, with a limit on how many run at a time;
- read what finished, what failed and what never started when a batch stops.

## One file, from open to close

An open file is a resource, which means that one part of the program owns it, uses it and then has to close it. This program opens a report, reads it sixteen bytes at a time and closes it.

```program
in: tour-10
show: reader.rava lines 8-34
show: reader.toml
run: rava run reader.rava --grants reader.toml
answer: reader.run.txt
```

## Reading it

- `Files.open file reader` gives back a reader, and from then on the name `reader` owns the open file.
- `repeat with done be zero` starts a loop with a running total. `next with` goes round again with a new total, and `finish with` ends the loop and gives back the total as the value of `repeat`.
- `Files.read from file` answers `present with chunk` while there are bytes left and `absent` at the end of the file. Its `maximum: 16` is the largest piece it hands over at once.
- When a read fails partway, `failure.content` holds the bytes that did arrive, so the total still counts them.
- `Files.close file reader(reader: reader)` takes the reader over, and closing can fail too, so its answer is handled like any other.
- `let zero as Nat be 0` gives the starting total its type, so the loop counts in natural numbers.

## When a closed file is read again

After the close, `reader` no longer owns anything, and Rava refuses a read that comes later and points to where the reader was handed over:

```program
in: tour-10
show: after-close.rava lines 28-38
run: rava check after-close.rava
answer: after-close.check.txt
```

## Three jobs, one at a time

The next program runs three jobs as tasks, at most one at a time, and stops taking new work as soon as one of them fails. Here each job stands for checking one month's report.

```program
in: tour-10
show: jobs.rava lines 22-44
show: policy.toml
run: rava run jobs.rava --grants policy.toml
answer: jobs.run.txt
```

March finishes, April stops with a reason, and May never starts, because the batch stopped after April.

- `function() ret Outcome of Int because String = ...` is a job, a function without a name that can be handed to the task runner.
- `run until imperfect(in: [...], maximum: 1, using: workers)` runs the jobs in order, at most one at a time, and stops starting new ones after the first failure.
- The answer is a report, in which `report.progress.settled` lists each job that ran, with its position and its result, and `report.progress.unstarted` lists the positions of the jobs that never began.
- `workers` is a grant for running tasks, and the policy limits it to three tasks.
- `requires [...]` on `main` lists every effect a job in a batch could have, because the task runner can run any job. The list gives no access by itself, since a job can only read a file if it is handed a grant for one, and these jobs are handed nothing.

````aside
Coming from another language
In many languages a file that is never closed stays open until the program ends, and using one after closing it fails only when that line runs. When a batch of jobs stops after a failure, it is often hard to tell which jobs had already done their work and which never started.
````

````aside
Why Rava does it this way
A resource that only one part of the program holds at a time can be checked before the program runs, so a missing close or a read after the close is a mistake you fix while writing, not one that shows up later. And the report keeps finished, failed and unstarted work apart, because what to do next is different for each: keep the first, look at the second and decide whether to run the third again.
````

## Try it

1. Remove the close from `count bytes`. Before you run `rava check`, decide what Rava says.

````aside
Answer
Rava refuses the program, because `reader` still owns an open file when the function returns, and it shows where the reader was opened.

```program
in: tour-10/answer-1
show: reader.rava lines 14-30
run: rava check reader.rava
answer: check.txt
```
````

2. Change `maximum: 1` to `maximum: 3` and run the program again. Why does May finish this time?

````aside
Answer
With room for three tasks, all three jobs start together, and May has already finished by the time April fails. Stopping the batch stops new jobs from starting, and a job that has finished keeps its result. The report still lists the jobs in the order you gave them, whatever order they finished in.

```program
in: tour-10/answer-2
show: jobs.rava lines 33-33
run: rava run jobs.rava --grants policy.toml
answer: run.txt
```
````

## Recap

- An open file belongs to one part of the program at a time, and Rava checks that it is closed exactly once and never used after that.
- `repeat` with `next with` and `finish with` reads a resource piece by piece.
- `run until imperfect` runs jobs as tasks with a limit, and stops starting new ones after a failure.
- The report says which jobs finished, which failed and which never started.

The exact rules are in the specification, under [effects and capability security](/docs/reference/specification#19-effects-and-capability-security) and [parallelism and concurrent workflows](/docs/reference/specification#20-parallelism-and-concurrent-workflows). The next page puts the policy behind a small web service that keeps its data in a database.
