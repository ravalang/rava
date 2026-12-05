<p align="center">
  <img src="site/frontend/public/rava-mark.png" alt="" width="96" height="96">
</p>

<h1 align="center">Rava</h1>

<p align="center">
  <strong>Code that speaks for itself.</strong><br>
  A programming language shaped like the way people state a rule, a decision or a process, and exact enough to run it.
</p>

<p align="center">
  <a href="https://ravalang.org"><strong>ravalang.org</strong></a>
  &nbsp;·&nbsp;
  <a href="https://ravalang.org/docs/0.0.3-rc-7">Documentation</a>
  &nbsp;·&nbsp;
  <a href="https://ravalang.org/docs/0.0.3-rc-7/getting-started/install">Install</a>
  &nbsp;·&nbsp;
  <a href="https://ravalang.org/docs/0.0.3-rc-7/think/start-from-the-words">Think in Rava</a>
  &nbsp;·&nbsp;
  <a href="https://github.com/ravalang/expense-desk">Expense Desk</a>
  &nbsp;·&nbsp;
  <a href="https://github.com/ravalang/rava/releases">Releases</a>
</p>

In Rava, a call names the role of every value, a rule is written as a sentence, a decision has to cover every case, numbers are exact, and a program can only touch the files, network and services it was given. A program reads like the policy it carries out, and the compiler checks that it holds. Programs compile ahead of time to native executables, and a reference engine runs the same programs for checking.

The current release is **0.0.3-rc-7**, for macOS on Apple silicon, and Linux builds come next. Rava is experimental and maintained by ravalang, with no promise of support or response times.

## Contents

- [Install](#install)
- [A first program](#a-first-program)
- [What Rava checks for you](#what-rava-checks-for-you)
- [A complete application: Expense Desk](#a-complete-application-expense-desk)
- [Learn Rava](#learn-rava)
- [Commands](#commands)
- [In this repository](#in-this-repository)
- [Build from source](#build-from-source)
- [Licence](#licence)

## Install

```sh
curl -fsSL https://ravalang.org/install.sh | sh
```

The script downloads the latest release from GitHub Releases, checks every file against the release's SHA-256 sums, and puts the `rava` and `rava-lsp` commands in `~/.local/bin`. It needs no administrator rights, leaves your shell files alone, and tells you the line to add if `~/.local/bin` is not on your `PATH` yet. To install a particular release, name it:

```sh
curl -fsSL https://ravalang.org/install.sh | sh -s -- --version 0.0.3-rc-7
rava --version
```

The [install guide](https://ravalang.org/docs/0.0.3-rc-7/getting-started/install) also shows how to download and verify the archive by hand, and how to [build Rava from source](#build-from-source).

## A first program

Save this as `transfer.rava`:

```rava
type Account has
  holder of String
  and balance of Number

type TransferIssue is either
  NotEnoughMoney with Number
  or SameAccount

def transfer(amount of Number, from source of Account, into target of Account)
    ret Outcome of (Pair of Account and Account) because TransferIssue =
  return when source.balance >= amount
    is true then
      yield perfect with (
        Account { holder: source.holder, balance: source.balance - amount },
        Account { holder: target.holder, balance: target.balance + amount }
      )
    is false then
      yield imperfect with TransferIssue.NotEnoughMoney with amount - source.balance

def main() ret Outcome of (Pair of Account and Account) because TransferIssue =
  let savings be Account { holder: "Lina", balance: 1200.50 }
  let checking be Account { holder: "Lina", balance: 80.25 }
  return call transfer(amount: 500, from: savings, into: checking)
```

Then run it:

```sh
rava run transfer.rava
```

```text
perfect((Account { holder: "Lina", balance: 700.5 }, Account { holder: "Lina", balance: 580.25 }))
```

A transfer either succeeds with both new balances or fails with a reason that has a name, and whoever calls it has to handle both. Numbers are exact decimals, so `0.1 + 0.2` is `0.3` and money adds up to the cent.

## What Rava checks for you

### Rules written as sentences

A rule names what it is about and says what must hold, in words close to the policy it comes from.

```rava
type Member has
  id of Int
  and administrator of Bool

type Team has
  members of List of Member

def administrator ids(for team of Team) ret Set of Int =
  let ids be from team's members as member
    keep those where member's administrator
    then transform each to member's id as id
  return call unique values(in: ids)

noun team names Team
members administrators of Team use administrator ids
A valid team must have at least 2 administrators
A small team must have fewer than 4 administrators

def main() ret List of Bool =
  let team be Team {
    members: [
      Member { id: 1, administrator: true },
      Member { id: 2, administrator: true },
      Member { id: 2, administrator: true }
    ]
  }
  return [team satisfies valid team, team satisfies small team]
```

`rava run` answers `[true, true]`. The administrators are a set, so member 2 is counted once.

### Every case decided

When a decision leaves a case out, the program does not compile, and the compiler asks the question you would want a reviewer to ask:

```rava
type Payment is either
  Card
  or Transfer
  or Cash

def fee(for payment of Payment) ret Number =
  return when payment
    is Payment.Card then
      yield 0.30
    is Payment.Transfer then
      yield 0.10
```

```text
What should happen when `payment` is `Cash`?

 7    return when payment
                  ^^^^^^^

`payment` is Payment. Covered: Card, Transfer. Still needed: Cash.
```

### Authority in the signature

A function says what it may touch with `requires`, and anything else is refused before the program runs. This greeting may write to the terminal and nothing more, so reading a file does not compile:

```rava
import Rava.Console as Terminal

def greet(using console of Console, notes of FileRead)
    ret Outcome of Unit because Terminal.PrintFailure
    requires [Console] =
  let file be when call path(value: "secrets.txt")
    is perfect with value then
      yield value
    is imperfect with _ then
      return perfect with ()
  let peek be call read file(from: file, using: notes)
  return call Terminal.print line(value: "hello", using: console)
```

```text
`read file` needs `FileRead`, which this function does not permit.

 11    let peek be call read file(from: file, using: notes)
                   ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^
```

Whoever launches a program decides which folders, addresses and services it gets, and `rava plan` prints exactly that before anything runs.

## A complete application: Expense Desk

[Expense Desk](https://github.com/ravalang/expense-desk) is a full expense approval application with a Rava back end and a [Basis UI](https://github.com/noesiadotsite/basisui) interface. People file monthly reports with receipts, managers and the finance director approve what the policy sends them, and finance pays the reports that are complete. It has sign-in with Argon2id passwords, a JSON API, receipt images checked by Rava, a CSV import that answers line by line, an audit log, and a separate worker that asks a language model to read receipts.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="site/frontend/public/expense-desk/refused-dark.png">
  <img alt="Expense Desk: finance tries to pay a report, and the server refuses with Rava's explanation that too few expenses have receipts" src="site/frontend/public/expense-desk/refused-light.png">
</picture>

The policy at the heart of it is ordinary Rava, and the server runs it as written. When a rule does not hold, the explanation people see in the interface is the one Rava writes:

```rava
public def approval(for expense of Expense) ret Approval =
  return when
    not expense.receipt then
      yield Approval.Manager
    expense.amount is less than 500 then
      yield Approval.Automatic
    expense.amount is at most 5000 then
      yield Approval.Manager
    otherwise
      yield Approval.Director

rule complete for Report =
  at least 90% of it.expenses as expense satisfy expense.receipt

rule decided for Report =
  none it.expenses as expense satisfy call still pending(expense: expense)

noun report names Report
members director expenses of Report use director expenses
A routine report must have at most 2 director expenses

## Only a report that has been checked against `complete` can be paid, and only its approved
## expenses are paid.
public def payment(for checked of Validated of Report by complete) ret Number =
  return from checked.value.expenses as expense
    then calculate sum of call paid amount(for: expense)

public def pay(report of Report) ret Outcome of Number because Refusal =
  when call decided explanation(of: report)
    is present with reason then
      return imperfect with Refusal.Undecided with reason
    is absent then
      yield ()
  return when report must satisfy complete
    is perfect with checked then
      yield perfect with call payment(for: checked)
    is imperfect with violation then
      yield imperfect with Refusal.Incomplete with call plain text(from: violation.explanation)
```

`payment` takes a `Validated of Report by complete`, so there is no way to pay a report that has not passed the rule. The whole application is about 4,000 lines of Rava in 21 modules, with 31 tests, and it runs on your machine with three commands:

```sh
git clone https://github.com/ravalang/expense-desk && cd expense-desk
RAVA_MAX_HEAP_BYTES=268435456 rava reference --manifest setup.toml --grants grants/setup.toml
RAVA_MAX_HEAP_BYTES=268435456 rava reference --manifest rava.toml --grants grants/server.toml
```

Its [README](https://github.com/ravalang/expense-desk#readme) walks through the sample company, the JSON on the wire and what each program is allowed to do.

## Learn Rava

| Where | What you find there |
| --- | --- |
| [Why Rava](https://ravalang.org/why) | The ideas behind the language, each one followed by a program that shows it. |
| [Rava at a glance](https://ravalang.org/glance) | Fifteen short programs grouped by what they show, each with Rava's answer. |
| [The tour](https://ravalang.org/docs/0.0.3-rc-7/tour/first-project) | Twelve lessons, from a first project through values, rules and authority to services and concurrency. |
| [Think in Rava](https://ravalang.org/docs/0.0.3-rc-7/think/start-from-the-words) | One expense policy, built up chapter by chapter, the way you would design a real program. |
| [Reference](https://ravalang.org/docs/0.0.3-rc-7/reference/specification) | The specification, the standard library and the grammar of Rava 0.0.3. |
| [llms.txt](https://ravalang.org/llms.txt) | A brief that teaches Rava to language models, with [llms-full.txt](https://ravalang.org/llms-full.txt) holding every guide page. |

## Commands

| Command | What it does |
| --- | --- |
| `rava init DIRECTORY` | Starts a project with a manifest and a first module. |
| `rava check FILE` | Checks a program without running it. |
| `rava run FILE` | Compiles a program to native code in a temporary folder and runs it. |
| `rava reference FILE` | Runs a program on the reference engine. |
| `rava test FILE` | Runs the tests in a file or a package. |
| `rava format FILE` | Formats a program, or with `--check` says whether it is formatted. |
| `rava explain FILE` | Lists what each name in a program is, with its type and where it is defined. |
| `rava plan FILE --grants POLICY` | Prints everything a launch would allow, before it runs. |
| `rava build FILE -o PROGRAM` | Publishes a native executable. |
| `rava launch PROGRAM --grants POLICY` | Starts a built program under a launch policy. |

Each of these also takes `--manifest rava.toml` for a package, and most take `--json`. `rava --help` lists every option.

## In this repository

- [The specification](docs/spec/v0.1/SPECIFICATION.md) defines Rava 0.0.3, and the retained 0.0.2 and 0.0.1 profiles, through numbered rules. [LIBRARY.md](docs/spec/v0.1/LIBRARY.md) gives the standard library's contracts, and [STANDARD-LIBRARY.md](docs/spec/v0.1/STANDARD-LIBRARY.md) describes each bundled module.
- [The guides](docs/guides) show working programs and the commands that run them, from [the native workflow](docs/guides/NATIVE-WORKFLOW.md) and [modules and packages](docs/guides/MODULES.md) to [grants](docs/guides/GRANTS.md), [HTTP](docs/guides/HTTP.md), [decisions](docs/guides/DECISIONS.md), [mail](docs/guides/MAIL.md), [audio](docs/guides/AUDIO-SERVICES.md) and [text services](docs/guides/INTELLIGENCE-SERVICES.md).
- [The examples](examples) are complete programs for each area, including an HTTP server, a client, services and workflows.
- [docs/design](docs/design) holds the design records that the code and documents cite by number.
- [site](site) is the source of [ravalang.org](https://ravalang.org), which GitHub Pages serves.

<details>
<summary>The 27 modules of the standard library</summary>

Programs import each module they use and list it in the manifest's `[standard] modules`.

- Text: `Rava.String`, `Rava.Bytes`, `Rava.Text`, `Rava.Pattern`
- Data and numbers: `Rava.List`, `Rava.Mathematics`, `Rava.Statistics`, `Rava.Binary`, `Rava.Codec`, `Rava.Json`, `Rava.Csv`, `Rava.Toml`, `Rava.Url`, `Rava.Http`, `Rava.Random`
- Programs and their inputs: `Rava.Arguments`, `Rava.Environment`, `Rava.Failure`, `Rava.Security`
- Resources and work: `Rava.IO`, `Rava.Work`, `Rava.Files`, `Rava.Console`, `Rava.Time`, `Rava.HttpClient`, `Rava.Database`
- Services: `Rava.Decisions`

`Rava.Environment`, `Rava.IO`, `Rava.Work`, `Rava.Security`, `Rava.Files`, `Rava.Console`, `Rava.Time`, `Rava.HttpClient`, `Rava.Database` and `Rava.Decisions` need language 0.0.2 or later.

</details>

## Build from source

The compiler, runtime and tools are written in Rust. The repository pins Rust 1.96.0 and builds offline from the locked, cached dependencies:

```sh
cargo build --workspace --frozen
python3 -B tools/gate.py
```

`tools/gate.py` runs formatting, Clippy, the Rust tests, the Python harness tests, the coverage registry and diagnostic catalogue checks, the specification reference suite, the source-to-native regression checks and the Tree-sitter and Zed editor gate. It needs Python 3.11 or newer, and if your system's default is older, set `PYTHON` to a newer interpreter and run the gate with it. Clang does native code generation and linking on macOS arm64 and Linux arm64. The gate reuses stages and test executables whose inputs have not changed, `--full` asks for a fresh run, and `cargo xtask verify` runs the uncached path.

Prepare the editor checks once:

```sh
rustup target add --toolchain 1.96.0 wasm32-wasip2
python3 -B tools/install_tree_sitter.py
cargo fetch --manifest-path editors/zed-rava/Cargo.toml --locked
```

A build from source runs the examples with `./target/debug/rava`:

```sh
./target/debug/rava run examples/native/functional-search.rava
./target/debug/rava check --manifest examples/modules/rava.toml
./target/debug/rava format examples/native/narrative-report.rava --check
```

## Licence

Rava is available under either the [MIT licence](LICENSE-MIT) or the [Apache License 2.0](LICENSE-APACHE), at your option. Third-party components keep their own licences, and releases ship their notices.
