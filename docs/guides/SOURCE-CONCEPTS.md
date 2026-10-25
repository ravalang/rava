# Types, ownership and comparison

The joined source-concept implementation follows [Design 81](../design/81-source-concepts-and-shared-contracts.md)
and specification [R013–R015](../spec/v0.1/SPECIFICATION.md#6-types-construction-and-polymorphism).
This guide describes the source
contract used by that implementation.

A type gives a concept its identity. Its owner chooses which data callers can
observe, which functions create values, and what equality or order means.

## Joining record fields

The first field follows `has` on an indented line. Each later field starts with
`and`, including `and private` for an owner-only field. This makes the complete
record read as one declaration:

```rava
type Contact has
  name of String
  and address of String
  and private note of String
```

For files written before this spelling, run `rava format path/to/file.rava`.
The formatter inserts the field joins and checks the resulting syntax. Review
its changes before updating a shared project. Comments and literal contents
remain intact. A compiler diagnostic also offers the insertion at the field
that needs it.

## A public concept with an owned representation

A closed type keeps its fields or cases inside its defining module. Public
functions provide the operations callers use. Here, `Day` compares by ordinal,
and `Appointment` exposes its day while keeping a note private.

`rava.toml`:

```toml
[project]
name = "day-planning"
language = "0.0.1"
unicode = "16.0.0"
markdown = "commonmark-0.31.2-safe"

[grants]

[modules]
"Calendar" = "calendar.rava"
"Application" = "application.rava"
```

`calendar.rava`:

```rava
domain Calendar

public closed type Day has
  ordinal of Int
  supports order using function day key

def day key(from day of Day) ret Int =
  return day's ordinal

public def day(ordinal of Int) ret Day =
  return Day { ordinal: ordinal }

public def ordinal(of day of Day) ret Int =
  return day's ordinal

public type Appointment has
  day of Day
  and private note of String

public def appointment(on day of Day, note of String) ret Appointment =
  return Appointment { day: day, note: note }
```

`application.rava`:

```rava
domain Application
import Calendar as Calendar

def main() ret Bool =
  let first be call Calendar.day(ordinal: 1)
  let second be call Calendar.day(ordinal: 2)
  let meeting be call Calendar.appointment(on: second, note: "Review the plan")
  let days be call unique values(in: [meeting.day, first, second])
  let ordered be call ordered values(in: days)
  let ordinals be from ordered as day
    then transform each to call Calendar.ordinal(of: day) as ordinal
  return ordinals is [1, 2]
```

Run it with `rava run --manifest rava.toml`; its result is `true`.
`supports order` supplies equality through the same key, so the Set collapses
the repeated second day and ordering produces days 1 and 2. The key remains
private. A consumer reads `meeting.day`, calls `Calendar.ordinal`, and constructs
both types through their public functions.

For an ordinary public record, public fields remain readable. Any private field
makes construction owner-only, because the owner supplies the whole record.
Ordinary equality still includes its private fields. Closed comparison instead
follows the selected key; a closed type with no selection supports neither
equality nor order.

Access follows the canonical defining module through aliases, generics and
imports. It applies equally to constructors, patterns, dot/possessive access,
`its`/`their`, extraction and query paths. A private nominal returned from a
public function or exposed by a public alias keeps its owner-only representation.

## Place the clause with the type or separately

The Calendar example puts the clause last inside `Day`. The following complete
program uses the standalone form:

```rava
closed type Ticket has
  number of Int

Ticket supports equality using function ticket key

def ticket key(from ticket of Ticket) ret Int =
  return ticket.number

def main() ret Bool =
  let first be Ticket { number: 7 }
  let second be Ticket { number: 7 }
  return first is equal to second
```

A grouped clause targets the whole declaration, including all generic parameters:

```rava
closed type Box with any Item has
  value of Item

for Box
  supports equality using function box key

def box key with any Value(from box of Box of (Value))
    ret Value
    where Value supports equality =
  return box.value

def main() ret Bool =
  let left be Box { value: 42 }
  let right be Box { value: 42 }
  return left is right
```

These placements establish the same contract. Choose one placement for one
selection; repeated clauses report both source locations. A group establishes
the type target and contains defined clauses. The function remains a separate
ordinary declaration. Formatting preserves the chosen placement and comments.

The key has one labelled owner-type parameter, no effects, and a result that
supports the requested comparison. It can appear later in the same module.
Its name can use the existing quoted function-name spelling. Qualified names,
calls and lambdas are expressions, while this clause names an owner function.

The generic correspondence is exact: every type argument is a distinct function
generic, and each function generic appears once. Reordered and renamed generics
work. A key's explicit constraints govern comparison of each instantiation;
construction continues to follow the declared fields. For example, the Box key
above requires equality of its Item when boxes compare. An Int-returning key can
ignore an immutable Item without requiring that Item's equality.

## Closed variants use public observations

This complete owner module returns a public description of its private case:

```rava
domain Decisions

public closed type Decision is either
  Accepted with Int
  or Rejected with String

public def accept(number of Int) ret Decision =
  return Accepted with number

public def description(of decision of Decision) ret String =
  return when decision
    is Accepted with number then
      yield "Accepted"
    is Rejected with reason then
      yield reason

def main() ret String =
  return call description(of: call accept(number: 42))
```

Callers use `Decisions.accept` and `Decisions.description`. When a consumer needs
case analysis, the owner can return an ordinary public view type. The same inline,
standalone and grouped comparison clauses apply to closed variants.

A factory supplies values of the declared field types. A field typed
`Validated of T by rule` receives matching checked evidence produced by `must`.
Matching evidence can be reused, and the factory chooses when to perform checks.

## Comparison follows the whole value

Ordinary records compare fields in declaration order; ordinary variants compare
the case and payload; Lists compare items in order. Nested selected values use
their selected keys. Sets and Dictionaries use that same equality for membership,
duplicates and whole-collection comparison. Grouping, joins, uniqueness, extrema
and sorting share the contract.

Each selected comparison evaluates its operands once, then calls the left key,
then the right key, once each. Comparing a value with itself follows those same
calls. The first fault or divergence determines how far evaluation proceeds.
Written query key expressions run once per row; comparison keys run per reached
comparison. Sorting remains stable, Sets keep the first representative, and
Dictionary literals retain the later value for an equal key.

| Type or declaration | Equality | Order |
| --- | --- | --- |
| Int, Nat, Number, String, Index, Position, Instant, Duration | Yes | Yes |
| Bool, Unit | Yes | No |
| Ordinary record or payload-bearing variant | When all components support it | No implicit order |
| Ordinary variant with no payloads | Yes | Declaration order |
| Pair, List, Option, Outcome, Set, Dictionary | Under their component contracts | No implicit order |
| Closed type without a clause | No | No |
| Closed type selecting equality | Through the key when its requirements hold | No |
| Closed type selecting order | Through the same ordered key | Through the key when its requirements hold |

Other opaque library types retain their documented contracts. Float64 uses named
approximate operations. A selected value must also have comparison-safe storage:
affine resources, Cells and stored Function values keep their existing comparison
restrictions even inside hidden fields. Immutable closed data can be safe to
store without itself selecting equality.

A key's result and explicit generic requirements must establish comparison
without a selected dependency cycle. The compiler reports the participating
selections. Ordinary structural recursion remains available, and finite nested
instantiations retain the existing compiler limits.

## Diagnostics and editor help

Diagnostics show the failed requirement with numbered source frames. Missing
key names use an insertion slot after `function`; duplicate selections show both
clauses; signature failures show the declared signature and expected owner type;
effectful keys name their required effects. Color and emphasis follow the shared
diagnostic presentation. JSON retains the same checked facts
and original byte positions.

Type targets and key references participate in definition navigation, references,
rename, semantic highlighting and the type's outline. Consumer completion offers
public fields and operations. Hover describes construction and comparison while
preserving the owner's private fields, cases and key identity.

## Tooling, interfaces and delivery

`rava doc --json` and `rava explain --json --metadata` use `rava.tooling` version 3.
The active identity profile is `project-v1` with `package_graph: null`.
`resolved-v2` belongs to the external-package activation and is rejected here.
Each named type has a contract for representation, construction, layout
visibility, equality/order and inferred safety. An eligibility is `yes`, `no`,
or `dependent` on named argument properties; dependency ordinals index that
exact named type's arguments. Transfer may also depend on the actual captures.

Public closed/private nominal layouts are hidden. Mixed-private ordinary records
publish their visible fields and owner-only construction. Public exports omit
private key identities and types reachable only through hidden storage. The
owner's local view retains the complete source contract. Format 1 remains an
explicit API compatibility path for unextended models; it rejects extended
contracts instead of discarding their meaning.

Internal package interfaces use version 2, with complete reachable layouts,
canonical key identity/signature/generic correspondence and safety facts.
Changing a key body invalidates source/executable dependencies. Changing the key
selection, signature or access also changes the interface. Hidden-layout changes
can preserve the public projection while changing internal hashes. Refresh stale
locks explicitly with `rava lock --manifest rava.toml` after an intentional change.

Compiler, runtime, LSP, editor and standard-library payload ship as a matched
bundle under `rava.concepts/1`. Native programs include the semantic link guard,
including programs with no standard-library calls. Platform and extracted-release
qualification determine which bundle is ready for installation.

## Migrate existing APIs deliberately

1. **Public alias to a private variant.** Keep the alias and add a public factory
   in the defining module. Consumers call that factory; public observations or a
   public view provide any required case analysis. The alias keeps its target's
   nominal identity.
2. **Change an existing nominal declaration to closed.** The declaration keeps
   its identity, while construction, observation and implicit structural
   comparison change. Version the API, introduce the needed public operations,
   select comparison deliberately and migrate consumers.
3. **Replace a private nominal/public alias with a new closed declaration.** The
   replacement has a new nominal identity as well as its new public contract.
   Update signatures and provide explicit conversion at boundaries that retain
   old values; record the identity change in package compatibility.

For the first migration, the owner can publish this complete module:

```rava
domain Tokens

type HiddenToken is either
  Issued with Int

public alias Token to HiddenToken

public def token(number of Int) ret Token =
  return Issued with number

public def number(of token of Token) ret Int =
  return when token
    is Issued with value then
      yield value

def main() ret Int =
  return call number(of: call token(number: 42))
```

A consumer imports `Tokens` and uses `call Tokens.token(number: 42)` in place of
a constructor. `call Tokens.number(of: token)` supplies the public observation.
