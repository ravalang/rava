# Working with narrative rules and collections

M03 adds executable requirements and collection workflows to Rava's functional core. The examples in this guide are complete source programs. The compiler checks their types, effects, names and control flow before native code generation.

Run a source file from the project root:

```sh
./target/debug/rava run examples/native/narrative-team.rava
./target/debug/rava explain examples/native/narrative-team.rava --json
./target/debug/rava reference examples/native/narrative-report.rava
```

The explanation includes a rule's selector, counting policy, threshold, fingerprint and dependencies. Query records retain source spans, row bindings and the input/output types of each stage.

## Executable requirements

A requirement sentence is declared against a noun and a members selector. Here the selector returns a Set of administrator IDs, so repeated IDs count once. The sentence compiles into that selector followed by a count comparison.

The program returns `true`. Empty teams, two distinct administrators, and repeated copies of fewer than three IDs return `false`.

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
A valid team must have at least 3 administrators

def acceptable(for team of Team) ret Bool =
  return team satisfies valid team

def main() ret Bool =
  return call acceptable(
    for: Team {
      members: [
        Member { id: 1, administrator: true },
        Member { id: 2, administrator: true },
        Member { id: 3, administrator: true }
      ]
    }
  )
```

## Selecting a stored collection

Use `its` when a members phrase means a field that already holds the collection.
This program returns `true`:

```rava
type Team has
  people of List of Int
noun team names Team
members people of Team use its people
A small team must have at most 3 people

def main() ret Bool =
  return Team { people: [1, 2, 3] } satisfies small team
```

A List counts every occurrence; a Set counts each distinct value once. The
selector can name one field of an ordinary record, including an imported record
whose field is accessible. Closed types and nested paths use a pure function
selector instead. `rava explain` displays `selector field people`. Changing the
selected field or its type changes the rule's fingerprint.

## Checked values

`satisfies` tests a rule and returns Bool. `must satisfy` returns an Outcome carrying either a checked value or a RuleViolation. The checked wrapper exposes its original immutable value through `.value`.

This program returns `42`. A failed check carries the subject, rule name, fingerprint and explanation. Routine formatting shows the rule information; applications can access the subject explicitly through the typed violation.

```rava
rule positive for Int =
  it > 0
def main() ret Int =
  return when 42 must satisfy positive
    is perfect with checked then
      yield checked.value
    is imperfect with reason then
      yield 0
```

## Assessments and concerns

`should satisfy` returns an Assessment containing the value and its concerns. Use, return or forward the assessment as part of the workflow. `combine assessments` checks that the subjects are equal and concatenates their concerns in argument order.

This program returns `2`: both checks contribute a concern. Applications choose how to present and prioritize those concerns.

```rava
rule positive for Int =
  it > 0
def main() ret Nat =
  let first be 0 should satisfy positive
  let second be 0 should satisfy positive
  return when call combine assessments(first: first, second: second)
    is perfect with review then
      yield call size(of: review.concerns)
    is imperfect with reason then
      yield call size(of: [1])
```

## Ordered collection queries

A query starts from a List and completes one stage before beginning the next. Each row has an explicit name and is also available as `it`. Mapping, grouping and joining establish a new row binding.

This report groups sales, calculates each regional sum, and sorts the finished reports by region. Its output contains East with a total of 3 and West with a total of 12.

```rava
type Sale has
  region of String
  and amount of Int

type RegionalReport has
  region of String
  and total of Int

def summarize(group of Group of (String, Sale)) ret RegionalReport =
  let total be from group's items as sale
    then calculate sum of sale's amount
  return RegionalReport { region: group's key, total: total }

def report(for sales of List of Sale) ret List of RegionalReport =
  let reports be from sales as sale
    then group by sale's region as group
    then transform each to call summarize(group: group) as report
    then sort by report's region ascending
  return reports

def main() ret List of RegionalReport =
  return call report(
    for: [
      Sale { region: "West", amount: 5 },
      Sale { region: "East", amount: 3 },
      Sale { region: "West", amount: 7 }
    ]
  )
```

## Relationships and left joins

Joins keep every matching pair, in left-major and right-minor input order. A left join uses an Option for the right-hand value, preserving unmatched left rows. The example retains both orders for Lina and an absent order for Ada.

```rava
type Customer has
  id of Int
  and name of String

type Order has
  customer_id of Int
  and amount of Int

def orders by customer(customers of List of Customer, orders of List of Order)
    ret List of (Pair of Customer and Order) =
  let related be from customers as customer
    then join with orders as order on customer.id == order.customer_id into pair
  return related

def including unmatched(customers of List of Customer, orders of List of Order)
    ret List of (Pair of Customer and (Option of Order)) =
  let related be from customers as customer
    then left join with orders as order on customer.id == order.customer_id into pair
  return related

def main() ret List of (Pair of Customer and (Option of Order)) =
  return call including unmatched(
    customers: [Customer { id: 1, name: "Lina" }, Customer { id: 2, name: "Ada" }],
    orders: [Order { customer_id: 1, amount: 10 }, Order { customer_id: 1, amount: 20 }]
  )
```

## Dictionary duplicate policy

Dictionary literals retain the last value supplied for an equal key. `checked dictionary(in: pairs)` provides a duplicate-rejecting construction and reports the first repeated key. `ordered entries(in: dictionary)` returns a List sorted by key.

This program selects the final value for key 1. Keys use their checked equality contract, so ordinary records, unordered sets and selected closed concepts can serve as keys when their requirements hold. Nested selected values use their keys throughout these operations; see [source concepts](SOURCE-CONCEPTS.md).

```rava
def main() ret List of (Pair of Int and String) =
  let values be a dictionary of Int to String with { 1: "old", 2: "kept", 1: "new" }
  return call ordered entries(in: values)
```

## Optional field paths

Literal field paths are checked against the source types. Each traversed Option is inspected, and an absent segment yields `absent`. A successful path produces one Option around the final leaf.

The example returns `present("1000")`. A Person with an absent address produces `absent`. Misspelled or impossible fields are source errors.

```rava
type Address has
  postcode of String

type Person has
  address of Option of Address

def postcode(for person of Person) ret Option of String =
  return extract path "address.postcode" from person

def main() ret Option of String =
  return call postcode(for: Person { address: present with Address { postcode: "1000" } })
```

## Dynamic tree selection

DataTree represents tagged dynamic nodes. Compile a selector, then choose its cardinality operation. `select nodes` returns every match; `select one` returns an optional node or an ambiguity situation; `replace one` requires exactly one location and returns a new tree.

A selector such as `users > * > name` traverses immediate children. This program returns `["Lina", "Ada"]`. List order and sorted object-key order determine traversal.

```rava
def node string(node of DataNode) ret String =
  return when node
    is DataNode.StringNode with value then
      yield value
    otherwise
      yield "other"
def main() ret List of String =
  let input be DataTree {
    root: DataNode.ObjectNode with (
      a dictionary of String to DataNode with {
        "users": (
          DataNode.ListNode with [
            DataNode.ObjectNode with (
              a dictionary of String to DataNode with {
                "name": (DataNode.StringNode with "Lina"),
                "active": (DataNode.BoolNode with true)
              }
            ),
            DataNode.ObjectNode with (
              a dictionary of String to DataNode with {
                "name": (DataNode.StringNode with "Ada"),
                "active": (DataNode.BoolNode with false)
              }
            )
          ]
        ),
        "metadata": (
          DataNode.ObjectNode with (
            a dictionary of String to DataNode with { "status": (
              DataNode.StringNode with "ready"
            ) }
          )
        )
      }
    )
  }
  return when call compile selector(source: "users > * > name")
    is perfect with selector then
      let nodes be call select nodes(in: input, using: selector)
      yield from nodes as node
        then transform each to call node string(node: node) as text
    is imperfect with issue then
      yield []
```

## Typed decoding

A Codec carries a pure decoder with a declared result type. The decoder uses ordinary pattern matching to interpret a DataNode and returns its own schema situation when the input has a different shape.

This program returns `decoded`. TreeSchema applies the same pattern to an entire tree and produces a ValidatedTree containing the tree and the schema identity. Immutable replacement produces a fresh DataTree that can be checked again.

```rava
def decode string(node of DataNode) ret Outcome of String because SchemaIssue =
  return when node
    is DataNode.StringNode with value then
      yield perfect with value
    otherwise
      yield imperfect with SchemaIssue.Mismatch with SchemaDiagnostic {
        location: "$",
        expected: "String",
        actual: "other"
      }
def main() ret String =
  let codec be Codec { decode: function decode string }
  return when call decode node(as: codec, from: DataNode.StringNode with "decoded")
    is perfect with value then
      yield value
    is imperfect with reason then
      yield when reason
        is SchemaIssue.Mismatch with detail then
          yield detail.expected
```

## Exact quantified conditions

`all`, `any` and `none` test List or Set populations. List predicates short-circuit; Set predicates visit all distinct elements. Count thresholds and percentages evaluate every predicate once. A dynamic Nat threshold is evaluated before its population.

```rava
def main() ret Bool =
  let verified be [true, true, false, true]
  return at least 75% of verified as flag satisfy flag
```

The percentage comparison uses exact arithmetic. On an empty population, `all` and `none` are true, `any` is false, and percentage tests are false. Count comparisons use the ordinary comparison against zero matches. `most` means strictly more than half.

## Stage and carrier contracts

Filtering preserves row order. Sorting computes the written query key expression once per row and is stable for equal keys. A selected comparison key runs per reached comparison of those values. Uniqueness keeps the first row for each equal key. Groups appear in first-key order and preserve the order of their items. `take first n` returns a List, including when n is one.

Count, sum, average, minimum and maximum end a query. Empty sum is zero; empty average and extrema are absent. Average returns an exact Number inside an Option. Numeric aggregation names the projection to calculate.

Sets provide uniqueness and membership under their element equality contract. Use `ordered values` when a query needs their sorted List view. Dictionaries use their key equality contract and named duplicate policies. Their ordered view contains key/value pairs. Equality for both carriers is independent of insertion order.

Query callbacks and rule predicates are pure. Function calls inside them retain their own lexical exits; the callback itself supplies its value locally. Outcome-producing transformations preserve every outcome in the resulting List. Higher-order functions, closures and generics work in these callbacks under their declared constraints.

## Identity, resources and execution

Rule fingerprints use SHA-256 over the rule's significant tokens and resolved dependency closure. Comments, layout and unrelated declarations leave the identity unchanged. Referenced rule, selector and type changes update it. Checked evidence belongs to the immutable value and rule identity; reconstructing the value requires a new check.

The current runtime uses stable merge sorting and bounded equality-based scans for grouping, deduplication and dictionary construction. Those scans can be quadratic in the number of distinct keys. Managed-storage and execution limits are available through the [native workflow](NATIVE-WORKFLOW.md). Tests cover failed-operation rollback, shared immutable values, deep selectors and repeated replacement.

The source and reference commands use the same verified core. Normal builds produce native executables. Module packaging, host resources and native media formats continue in their assigned roadmap milestones.

## More runnable examples

`examples/native/narrative-examples.json` lists the eleven runnable examples and their expected outputs. In addition to the programs above, `narrative-replacement.rava` checks original-tree preservation and `narrative-tree-validation.rava` returns the validated schema identity.

The canonical contracts are R031–R046 and the collection and selector sections of [LIBRARY.md](../spec/v0.1/LIBRARY.md).
