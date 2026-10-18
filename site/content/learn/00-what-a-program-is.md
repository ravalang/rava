# L00 · What a program is

*Part 0 · Before the first line. Needs: nothing. Checked on release {{release}}, language 0.0.3.*

**Aim.** Understand, before writing any code, what a program, a compiler and an executable are, and what
Rava promises about the programs you will write.

**What you need.** Nothing but this page. You install nothing until lesson L02.

## The idea in plain words

### A program is a recipe for a very literal cook

Imagine a cook who follows a recipe exactly, word for word, and never guesses. Told "add a pinch of
salt", this cook stops: how much is a pinch? Told "bake until golden", the cook stops again: what counts
as golden, and how often should it be checked? A person fills these gaps with experience. This cook
cannot.

A computer is that cook. A **program** is the recipe: a list of instructions, written so precisely
that nothing is left to guess. The computer does what the program says, in the order it says it, as
fast as it can, and never what you meant but did not write.

This is the whole difficulty of programming, and also its reward. Writing a program forces you to
say exactly what you mean. Once you have, the computer does it the same way every time, without
tiring.

### Values and instructions

A recipe talks about things (eggs, flour, minutes) and says what to do with them (crack, mix,
wait). A program talks about **values** (numbers, pieces of text, true and false, lists of other
values) and says what to calculate from them.

In Rava, a program mostly says how to *calculate* a result from values, rather than listing actions
to perform. "The number of eggs is the eggs per cake times the number of cakes" is a calculation.
Actions that touch the world outside the program, such as reading a file or asking a clock for the
time, are allowed only when the program says so explicitly and you allow it when you run it. You
will meet those much later, in Part 10.

### Input, calculation, output

Almost every program has three parts:

- **input**: what it is given (numbers you type, a file it reads);
- **calculation**: what it works out from the input;
- **output**: what it gives back (a number shown on the screen, a file it writes).

A pocket calculator is a small example. You press `7`, `×`, `6` (input), it multiplies (calculation),
and the display shows `42` (output).

### Source text, compiler, executable

A program is first written as **source text**: an ordinary text file that people can read and edit.
The computer's processor cannot follow source text directly. It follows **machine code**, long
sequences of numbers that are very hard for people to read.

A **compiler** translates source text into machine code. The result is an **executable**: a file
the computer can run by itself, like any application.

Rava compiles **ahead of time**. The `rava` command reads your source text, checks it, and builds a
native executable for your Mac. That executable runs on its own: you can move it to another folder,
or delete the source text, and it keeps working. During development you will use `rava run`, which
builds the program, runs it and tidies up, all in one step.

Rava also has a second way to run the same program, the **reference engine** (`rava reference`). It
follows the checked program step by step without building machine code. The two must always give
the same result, and in this tutorial they always will. Having two independent engines is how the
language makes sure that a program means one thing.

### Checking before running

Before building anything, the compiler checks your program. If something is unclear or inconsistent,
for example adding a number to a piece of text, it refuses to build and says why, pointing at the
line. This is not the compiler being difficult. It is the literal cook stopping at "a pinch of salt"
before you have wasted any ingredients.

Each value has a **type**, the kind of value it is: a whole number, a fraction, text, true or false,
a list of numbers. Checking types catches a large share of mistakes before a program ever runs.
Lesson L13 explains types in full.

### What Rava promises

These promises come from the first rules of Rava's specification, and you will see each of them at
work in later lessons.

- **One meaning.** The same source text, checked by the same toolchain, always means the same thing.
  Nothing about the meaning depends on the machine, the time of day or chance (rule R003).
- **Exact numbers.** Whole numbers never overflow, and decimals such as 0.1 are exact. Nothing is
  rounded unless you ask for rounding (Part 1).
- **Declared authority.** A program may touch files, the network, the clock or other outside things
  only through permissions you grant when you run it (Part 10).
- **Failure is a value.** When an operation can fail in an expected way, such as dividing by zero,
  its result says so as an ordinary value that the program must handle. Running out of memory or
  another limit is different, and stops the program with a message (Part 6).

### What Rava is made of

- **The specification**: the rule book of the language. Its rules are numbered R001 to R076, and
  lessons cite them for readers who want the exact wording.
- **The standard library**: ready-made operations, such as counting the characters of a text,
  which you use instead of writing them yourself.
- **The toolchain**: the programs you install. `rava` checks, runs, builds, formats, tests and
  explains your programs. `rava-lsp` lets an editor understand Rava as you type.

This tutorial teaches **language 0.0.3** with toolchain release **{{release}}**; the release each
example ran on is printed above it. "rc" means *release candidate*: a version being tested before it
becomes a full release. It runs on Macs with Apple silicon.

## Worked examples

### Example 1: a recipe for a literal cook

Here is an instruction a person understands at once:

> Make a cup of tea.

Here is the same instruction for the literal cook:

1. Fill the kettle with 300 millilitres of cold water.
2. Switch the kettle on.
3. Wait until the kettle switches itself off.
4. Put one tea bag in the cup.
5. Pour 250 millilitres of the water into the cup.
6. Wait 3 minutes.
7. Remove the tea bag.

Each step can be followed without guessing. Each says what to use and how much, and step 3 says
exactly when the waiting ends. The first version was not wrong. It relied on knowledge that the
cook does not have. Programs never can.

### Example 2: a first look at a Rava program

You do not need to understand every word yet. Read it aloud, the way a recipe is read.

<!-- example: examples/learn/00-what-a-program-is/eggs/kitchen.rava -->

Read aloud, it says:

- `domain Kitchen`: this file belongs to an area of the program called Kitchen.
- `# How many eggs ...`: a line starting with `#` is a **comment**, a note for people that the
  computer ignores.
- `def main() ret Int =`: define the part called `main`, where the program starts. It returns
  (`ret`) a whole number (`Int`, short for integer).
- `let eggs_per_cake be 3`: from now on, the name `eggs_per_cake` stands for the value 3.
- `let cakes be 4`: the name `cakes` stands for 4.
- `return eggs_per_cake times cakes`: the result is 3 times 4.

Run with `rava run`, it shows the result printed under the program above.

Two things are worth noticing already. First, the program never says "print 12". In this release,
a Rava program shows its result by returning it from `main`, and `rava run` displays that value.
Second, `eggs_per_cake` is written with underscores. The name of a value is always a single word,
so `let eggs per cake be 3` would be refused, even though, as you will see, the names of
calculations may be several words long.

## Try it

No computer is needed. Write your answers down before you read the ones below.

1. **A routine for the literal cook.** Write the steps for brushing your teeth so that someone who
   never guesses could follow them. Then read each step and ask: could it be followed without
   deciding anything?
2. **Find the gap.** Each instruction below leaves something to guess. Say what.
   - "Take the second street on the left after the bakery."
   - "Add salt to taste."
   - "Wait a while, then check the oven."
3. **Input, calculation, output.** Name the input, the calculation and the output of a lift (an
   elevator), of a kitchen scale, and of a thermostat.
4. **Read and predict.** In Example 2, `cakes` becomes 6. What does the program show?

### Answers

1. Answers vary. A good test is whether any step contains a judgement such as "enough", "a little"
   or "until clean". Replace each with something exact: an amount, a count, or a condition that can
   be checked ("brush each of the four areas for 30 seconds").
2. "Second street on the left": counted from where, and does a lane count as a street? "To taste":
   whose taste, and how is it measured? "A while": how long, and what should the check look for?
3. Lift: the button pressed and the current floor (input); which way to move and where to stop
   (calculation); the lift moving and the doors opening (output). Kitchen scale: the weight on it;
   converting the sensor's reading to grams, minus the tare; the number on the display. Thermostat:
   the measured temperature and the setting; whether the room is too cold; switching the heating on
   or off.
4. `18`, because 3 times 6 is 18.

## Common misunderstandings

- **"The computer understands what I mean."** It understands only what is written. Most mistakes
  are differences between what was meant and what was written.
- **"If it runs, it is right."** A program can run perfectly and calculate the wrong thing. That is
  why lesson L14 shows how to write checks.
- **"The compiler's messages are complaints."** They are the cheapest help you will get: each one
  is a mistake found before the program ran.
- **"Programming is mostly mathematics."** It is mostly careful description. The arithmetic in this
  tutorial never goes beyond what a shop assistant uses.

## Recap

- A program is a precise recipe that a computer follows exactly.
- Programs work with values, and turn input into output by calculation.
- Source text is compiled into an executable; Rava does this ahead of time and checks the program
  first.
- Rava promises one meaning for every program, exact numbers, declared authority, and failure as a
  value.
- In this release a program shows its result by returning it from `main`.

## Where the specification says it

- R001, *Specification authority*: what the rule book consists of.
- R002, *Preserve the full ambition*: what the language is meant to cover.
- R003, *Deterministic interpretation*: why a program has one meaning.

## Not yet

- Printing text to the screen needs a permission you grant when you run the program. This tutorial
  reaches it in Part 10, in *Talking to the terminal*; until then, results come back through `main`.
- Only Macs with Apple silicon are supported for {{release}}.
- There is no online playground; lesson L02 installs the toolchain on your Mac.

## New words

program, instruction, value, input, calculation, output, source text, machine code, compiler,
executable, ahead of time, native, reference engine, type, comment, specification, standard
library, toolchain, release candidate. Each is defined in the glossary, which is added as the lessons are.
