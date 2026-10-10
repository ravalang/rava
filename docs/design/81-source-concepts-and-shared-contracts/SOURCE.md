# Source syntax and checking

**Status:** Source contract of [Design 81](../81-source-concepts-and-shared-contracts.md);
Design 80 supplies the semantic model. Comparison clauses have standalone and
grouped alternatives beside the inline form. Implemented in Rava 0.0.2.

## 1. Grammar and spelling — S1

Extend the existing public-declaration wrapper to admit closed type declarations.
Add standalone/grouped associations to the module declaration alternatives;
these association forms reject a public modifier:

```text
closed_record_decl:
  "closed" "type" TYPE_NAME generics? "has" NL INDENT
  closed_field_decl+ comparison_clause* DEDENT
closed_field_decl: NAME "of" type NL

closed_variant_decl:
  "closed" "type" TYPE_NAME generics? "is" "either" NL INDENT
  variant_field ("or" variant_field)* comparison_clause* DEDENT

ordinary_field_decl: ["private"] NAME "of" type NL

comparison_clause:
  "supports" ("equality" | "order") "using" "function" local_phrase NL

type_comparison_decl: TYPE_NAME comparison_clause
type_clause_block: "for" TYPE_NAME NL INDENT comparison_clause+ DEDENT
```

`generics`, `type`, variant payloads and `local_phrase` reuse current Rava forms.
The phrase is the existing unqualified ordinary function-name form, including
quoted names. It ends at the logical newline. Module qualification, calls,
lambdas and arbitrary expressions are rejected in this position. A function may
be declared later in the same module and may be private.

Modifier order is `[public] closed type`. Closed fields/cases have owner access
uniformly; individual `private`/`public` modifiers are rejected there. Ordinary
record fields default to public representation access, subject to the nominal
type's visibility. Ordinary variants have no per-case visibility modifier.
An inline comparison clause is admitted only on a closed type, at most once and
last. It is not a field/case and consumes no member slot. The two external forms
are module-level declarations without a public modifier. Their target names a
closed nominal type declared by that module. Collect target/key signatures before
resolving associations, permitting forward references. The external target is a
declaration name, not an applied type or value; `for Box` targets the complete
generic declaration, and its existing generic/key bijection still applies.

The grouped header establishes the type target only. It introduces no instance,
generic binder, implicit value subject, method scope or automatic validation.
The key function remains an ordinary separate declaration. Each body item must
be a defined clause; equality/order are the currently admitted family. An empty
block is a parse error. Current semantic uniqueness means two comparison clauses
cannot coexist even if the generic grouping grammar can parse both.

Normalize all three forms to one association keyed by canonical nominal identity,
retaining target/reference/clause spans at their actual original source positions.
Resolve aliases transparently before checking the nominal owner, closedness and
duplicate association; an alias confers no new declaration rights. A repeated
association, whether identical or different and wherever placed, reports E_TYPE
with both clause locations. No declaration wins by source order. Public exposure
follows the type contract; an external association does not export its key.
The target must remain a whole declaration after alias expansion: an alias to
Box of Int cannot establish a comparison for that single instantiation. An alias
to an owner-local closed type with no generic parameters remains transparent.
Inline/grouped grammar accepts a trailing sequence so repeated comparison
associations reach the same semantic uniqueness check. A field after an inline
clause remains a syntax error.

Recognition uses declaration/member context, without adding global keywords:

| Source | Meaning |
| --- | --- |
| `closed type …` at a declaration boundary | Closed declaration |
| `private score of Number` in an ordinary record | Owner-only field `score` |
| `private of Int` | Existing ordinary field named `private` |
| `private private of Int` | Owner-only field named `private` |
| `supports of String` | Existing ordinary field named `supports` |
| `supports equality using function …` in a closed body | Comparison association |
| `Day supports order using function …` at module level | Separate comparison association |
| `for Day` followed by an indented clause body at module level | Grouped type clauses |

Parse a shared type header before choosing `has` or `is either`; the current
scan for any `either` in a header must not become the new grammar authority.
Recovery recognizes closed declarations, the standalone comparison prefix and
grouped header alongside existing declaration starts. Grouped declarations are
distinct from the existing `for each` expression. The formatter preserves the
chosen placement and comments: inline/grouped bodies use ordinary two-space
indentation, and a standalone association stays at module indentation. It never
relocates clauses between forms. Highlighting/navigation treats an external
target as a type reference and the key as a function reference. The outline
associates each clause with its canonical type. Existing names remain unchanged.

Current declaration/member/name/nesting limits remain. The syntax tree retains
separate modifier, member-name and comparison-reference spans in original bytes.
Diagnostics for missing text use insertion spans, not the final character of
the preceding token.

## 2. Access — S1/B1

The owner is the canonical defining module. Aliases, matching domain names in
another package, public signatures and imports confer no owner privilege.

| Type | Consumer construction | Consumer observation |
| --- | --- | --- |
| Ordinary public record, all members public | All exact fields required | All fields |
| Ordinary public record with a private member | Owner factory | Public fields only |
| Public closed record/variant | Owner factory | Public operations only |
| Private nominal exposed through a public alias/signature | Owner factory | Existing opaque boundary |

These checks apply to braces, variant constructors, field/case patterns,
projections, possessives, extraction, query paths and compiler-generated access.
A consumer can bind and pass the entire value. A closed variant requires a
public view operation when callers need case analysis. No hidden case list is
offered as an exhaustiveness fix.

An owner constructs an ordinary or closed type only with values of the declared
member types. `Validated of T by rule` therefore requires existing checked
evidence even inside the owner module. A factory can reuse matching evidence;
there is no implicit validation pass or synthesized default field.

Ordinary record equality includes private fields when their types support
equality. Closed equality follows its selected contract. This difference is
explained in docs and hover rather than inferred from a field's visibility.

## 3. Comparison association — S2

Resolve the named binding after collecting owner signatures. It must be an
ordinary function in that exact module, with exactly one labelled value
parameter, no effects and no captured environment. Its canonical parameter
type is the owning nominal type, after transparent alias expansion. Its result
must support the requested equality/order under its explicit generic constraints.

For a type with `n` generic parameters, the function quantifies exactly `n`.
Each argument of its Self parameter is one distinct function generic, and every
function generic occurs once there. That bijection substitutes function result
and constraints into the owning declaration's parameter positions. Alpha-renaming,
permuted declarations and phantom arguments are valid. Concrete/compound Self
arguments, repeated arguments and additional/unmapped generics are rejected.

```rava
public closed type Box with any Item has
  value of Item
  supports equality using function box key

def box key with any Value(from box of Box of (Value)) ret Value where Value supports equality =
  return box's value
```

This permits constructing `Box` for any otherwise legal Item. Comparing two
boxes also requires that Item support equality. A key returning an Int may
establish comparison without requiring comparison of an unused Item, provided
the whole source value remains eligible under ownership/mutable-identity rules.
The compiler does not infer an undeclared constraint to rescue an invalid key.
No type-level `where`, generic aliases or higher-rank inference is added.

There is exactly one selection: none, equality key, or ordered key. Order entails
equality through that same key. Every comparison evaluates its original operands
under existing written-order rules, then invokes the left key and the right key
once each, then compares the two results. A left-key fault/divergence prevents
the right call; normal short-circuit behavior in enclosing structures remains.
Keys are pure functions with ordinary costs and possible divergence.

An affine value or task-local mutable identity cannot acquire value comparison
through hiding its storage or selecting a key. Inferred `comparison_safe` facts
inspect the full transitive representation independently of whether each member
itself supports equality. Stored Function values are conservatively comparison-
ineligible in this revision: their type does not describe captured mutable state.
This still permits an ignored immutable closed member with no equality selection.
The restriction is checked statically; there is no runtime equality-admission
test. Existing task transfer retains its value-sensitive capture checks.
`comparison_safe` is a compiler/tool fact, with no new source constraint spelling.

## 4. Finite capability resolution

Construct the instantiated capability dependency graph, distinguishing structural
edges from selected-obligation edges. Selected edges include both the key result's
required capability and every substituted explicit generic constraint of the key.
An obligation is `(canonical instantiated
type, capability)`; normalize order's equality consequence to the same selected
ordered contract. Reject every dependency cycle containing a selected-key edge.
Cycles containing only structural edges retain their existing rule. This must
hold from every entry point: ordinary R → closed A → key result R rejects just
as A → R → A does. Structural memoization cannot close a mixed cycle as success.
This rejects direct self-result keys, mutually selected cycles and cycles through
List/record fields. A bounded SCC analysis or equivalent active-edge traversal
may implement this exact rule.
For example, a Box<T> key returning Int but requiring T equality still creates
a selected dependency on T. Instantiating it at an ordinary R containing Box<R>
cannot justify its constraint circularly merely because the key returns Int.

Existing purely structural recursive equality retains its current cycle rule.
`Box of (Box of Int)` resolves distinct instantiated obligations and is legal.
Nonrepeating expanding substitutions consume the existing bounded compiler
type-expansion/specialization budget and reject on exhaustion. This is a finite
capability proof; it does not prove termination of the key function body.

Reject a declaration-level cycle at its comparison clause, with source labels
for the participating selections. A cycle exposed only after substitution is
reported at the comparison/constraint use, with the declaration chain attached.

## 5. Diagnostics, tooling and compatibility

Use existing diagnostic families with structured reason data:

| Family | Reasons and useful evidence |
| --- | --- |
| `E_PARSE` | Modifier position; nonfinal inline clause; empty grouped block; required phrase or missing field/type |
| `E_SCOPE` | Unknown key function, with eligible visible spelling suggestions |
| `E_TYPE` | Repeated comparison association, invalid target, key signature/generic mismatch, unsupported result, unsatisfied instantiated bound, circular selection |
| `E_EFFECT` | Key requires effects; identify the checked function/effect |
| `E_PRIVATE` | Owner-only construction/member access; name the public concept and accessible operation when known |

Existing ownership/task/limit diagnostics remain at their current boundaries.
Human output follows the accepted intent-first presentation, numbered source
frames, restrained color/weight and original-byte spans. Structured facts carry
expected/actual signatures, owner reference, eligibility and cycle edges.
Public diagnostics never enumerate hidden fields/cases or private key details.
Owner-local diagnostics may show their own declaration. A fix suggestion must
refer to an actually checked accessible operation and its required arguments.

The key reference participates in definition navigation, references, renaming
and semantic highlighting. Outside the owner, completion offers public fields
or public operations according to access. Hover reports construction and
comparison guarantees without showing hidden layouts or private key names.

Release migrations are distinct:

1. Private variant through a public alias: owner-only construction now applies;
   move construction behind an explicit public factory.
2. Existing nominal changed to closed: identity remains, but construction,
   inspection and implicit structural comparison change; version the API.
3. Private nominal/public alias replaced by a new closed nominal: identity also
   changes; record that separately in package compatibility.

The complete source profile activates together across checking, execution and
tools. Its internal semantic contract revision is `rava.concepts/1`; shipping
version selection remains a release action. New syntax is never advertised by
an installed bundle whose verifier/runtime/tooling lacks that paired contract.
