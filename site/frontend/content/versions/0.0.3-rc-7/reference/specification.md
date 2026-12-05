# Rava
## Canonical language specification · Version 0.0.3

**Baseline date:** 19 September 2026\
**Status:** normative design baseline

Rava is a general-purpose, statically typed language in which programs express a connected account of their purpose, data, decisions, and effects. Its narrative syntax gives that account a readable form with precisely defined computational meaning.

This specification defines version 0.0.3 as one coherent language model. Language versions are semantic versions, and a package selects one with `language` in its manifest; a source without a manifest is checked as 0.0.3. Version 0.0.3 adds optional grant entry parameters (R054), multiline literals and String interpolation (R012), inline expression arms (R023), shorter Outcome handling (R027), and String joining with `+` and `plus`. Version 0.0.2 retains its earlier syntax. Version 0.0.1, earlier written `0.1`, is 0.0.2 without the 0.0.2 additions: the `Environment` and `Secret` effects (R053) and the standard modules `Rava.Environment`, `Rava.IO`, `Rava.Work` and `Rava.Security`, and the modules built on `Rava.IO`: `Rava.Files`, `Rava.Console`, `Rava.Time`, `Rava.HttpClient`, `Rava.Database` and `Rava.Decisions` (`STANDARD-LIBRARY.md`). Rules without a version-specific restriction apply to all three profiles. This document, the grammar, the standard-library contracts, and the conformance tests define the current baseline.

## 1. Authority, scope, and conformance

**R001: Specification authority.** The normative artifacts are this document, `grammar.lark`, and `LIBRARY.md`. The grammar defines surface structure; this document defines elaboration, typing, evaluation, and operational invariants; the library document defines named primitives. Examples illustrate these rules. Any inconsistency between the normative artifacts requires correction in a new specification revision.

**R002: Preserve the full ambition.** The language covers algorithms, recursive structures, higher-order functions, application state, I/O, capabilities, collections, temporal data, structured documents, and external intelligence services. Business rules use the same general mechanisms as the other application areas. Native media and service facilities are typed standard-library facilities with syntax where syntax provides a concrete benefit. They use the same types, outcomes, capability rules, and evaluation model as other programs.

A conforming implementation must report its supported language version and facilities, and reject unsupported constructs with `E_UNSUPPORTED_FEATURE`. `VERIFICATION.md` records the checks completed for this package and the remaining implementation work.

**R003: Deterministic interpretation.** Source, dependency locks, compiler version, native-format versions, and backend configuration determine parsing, name resolution, type checking, and elaboration. Compilation uses only declared environmental inputs. Language-model services are available through explicit program operations; parsing, resolution, type checking, and core execution are deterministic language mechanisms.

The observable contract covers values, ordering, outcome routing, and effects. Execution time and resource use depend on the program and implementation; general recursion may diverge. External information quality and backend performance are evaluated separately.

## 2. The semantic foundation

**R004: Values, effects, and control are distinct.** Ordinary values include numbers, records, functions, options, and outcomes. Effects describe interactions with state or the outside world. Control instructions determine which computation runs next. Constructing `imperfect with reason` creates a value; only an explicit control instruction can end the enclosing function.

The core representation is a typed calculus with immutable values, algebraic variants, lexical bindings, closures, applications, ordered matching, and explicit effectful primitives. Surface queries lower to typed transformations. Narrative rules lower to typed predicates and checked evidence. Blocks lower to lexical continuations. Elaboration records the complete computational meaning of each surface construct.

**R005: Evaluation order.** Rava is strict and evaluates function arguments in their written call-site order, independently of parameter-declaration order. Record fields and collection literals also evaluate left to right as written. `and` and `or` short-circuit left to right; only the selected conditional or match branch executes. Binding a value evaluates its right-hand side exactly once. A compiler may change internal execution only while preserving the relevant value, termination behaviour, and observable effect trace.

**R006: Explicit operations.** Conditions require Bool. Option and Outcome payloads are accessed through matching or the specified propagation operator. Function returns, retries, rollback, and provider substitution each require an explicit operation. Convenience syntax elaborates according to this document and is available through the compiler explanation view.

The semantic judgement for an expression is written `Γ ⊢ e : T ! ε`, meaning that in environment Γ, expression e produces T and may perform effects ε. A block also tracks its possible control exits. `Never` is the type used when an expression transfers control before producing a local value, as with an unconditional return.

## 3. Source text, layout, and names

**R007: Lexical contract.** Source is valid UTF-8. Outside literals, line endings are normalized to LF and source whitespace uses spaces; any tab outside literal content is a static error. Each indentation increase begins a block, and each decrease returns to an earlier indentation column. The formatter uses two spaces per nesting level; another consistent positive width is also valid source. Blank lines and `#` line comments leave scope unchanged. A final physical newline is optional because the lexer supplies one for parsing.

ASCII source identifiers match `[a-z_][a-zA-Z0-9_]*`; type and module identifiers begin with an ASCII capital. Version 0.0.2 fixes the identifier alphabet independently of the host Unicode tables. String, text, and native-document contents support Unicode. Extensions to the identifier alphabet require a language-version update.

Keywords are contextual. A word may form part of a function phrase wherever the grammar expects a phrase, while required delimiters keep their grammatical role. Whitespace between phrase words normalizes to one space, and names are case-sensitive. Function phrases end at their argument-list parenthesis. In declarations, `with` introduces the `any` generic clause. The grammar determines call boundaries, so delimited names can contain words such as `or` and `by` as ordinary parts of the phrase.

A whole phrase may be escaped with backticks, for example `` function `first or zero` ``. Escaping marks the phrase boundary while keeping the same binding identity. In an unescaped reference, grammar operators and delimiters end the phrase; backticks allow those words inside the name. Grammar keywords, `it`, `its`, and `their` are reserved in ordinary binding positions. When a phrase needs escaping at a reference site, the linter suggests the escaped form. Both spellings use the same name-resolution rules.

**R008: Block-valued expressions.** `when` matching, `take`, `from`, `repeat`, and anonymous-function bodies have indented forms. A block-valued expression can appear directly as a binding, return, yield, perform, or pipeline-step right-hand side. For use inside an inline argument list, bind the block result first. Multi-line ordinary argument lists and literals suppress layout between their opening and closing delimiters.

Modules use qualified references such as `Accounts.compute balance`. Imported types use `Accounts.Account`; imported constructors use `Accounts.Status.Open`. Locally owned cases can be spelled `Status.Open`. Capitalized type and constructor paths use adjacent dots and form one tokenized path. Data fields use `account's balance` or the concise `account.balance`; field projection and type qualification remain distinct AST forms. Identifiers contain no apostrophes. The token `'s` is reserved for possessive projection, and the subject pronoun is spelled `its`.

## 4. Values and numerical meaning

**R009: Numerical independence from the backend.** `Int` is an arbitrary-precision signed integer. `Number` is an exact rational represented abstractly by coprime integers p and q with q > 0. Decimal literals such as `0.1` denote exact rational values. Approximate floating-point values use explicit library operations. A positive integer literal defaults to `Int`, and arithmetic preserves the expression's statically determined numeric type. In an expected `Number` position (a field, an argument, a returned value, an annotated binding, a collection element, a rule subject, or a literal pattern on a Number subject), a whole-number literal, with or without a leading minus, is that exact Number, so `amount: 2400` and `is 0 then` need no `.0`. In arithmetic and comparison a whole-number literal takes the Number type of the other operand, as in `amount * 2`, `0 < amount` and `it > 0`. Only literals are typed this way; an `Int` binding or expression still needs `as number`.

`Nat` is the non-negative integer type. In an expected `Nat` position, a non-negative integer literal is accepted directly; arbitrary `Int` expressions need checked conversion. This contextual typing rule applies to literals; ordinary variables retain their inferred or declared static type. Counts and lengths return `Nat`. Index and position are distinct opaque wrappers around `Nat`; valid indexes begin at zero and valid positions begin at one.

Underscores may separate non-empty digit groups; leading, trailing, and repeated underscores are static errors. Hexadecimal `Int` literals use `0x`. Version 0.0.2 writes a decimal `Number` with digits on both sides of the decimal point, optionally followed by an exponent. Spellings such as `.2`, `12.`, `1 000`, and number words are handled through explicit parsing or formatting operations rather than literal syntax.

**R010: Arithmetic.** `+`, `-`, and `*` operate on two `Int` operands or two `Number` operands, with the corresponding result type. `+` also joins two values of the same document or string type: String, Text, Markdown, Html or Ui (R012). `+` and `*` also operate on two `Nat` operands and return a `Nat`, because neither can produce a negative value; `-` does not, and a `Nat` converts to `Int` with `as integer`. Their word forms `plus`, `minus`, and `times` are exact lexical aliases with identical precedence and effects. `Int` and `Number` remain distinct; conversion between them uses a named library operation. `/` and `divided by` accept operands of the same numeric type and return `Outcome of Number because ArithmeticIssue`. A zero denominator produces `imperfect with DivisionByZero`; every other denominator produces `perfect with` the exact quotient. Integer quotient, remainder, rounding, machine-width arithmetic, and approximate floating-point computation use explicit library operations.

`Number` comparison is exact. Monetary values use a nominal amount type carrying a currency and a selected exact representation. Currency conversion and rounding require explicit operations and policies. Type aliases retain the properties of their underlying type. These numeric contracts apply to every backend.

**R011: Arithmetic outcomes and host faults.** Arithmetic with a possible domain failure returns an outcome or accepts an input type that excludes the failure. Resource exhaustion and implementation defects are reported as host faults, separately from operation outcomes.

## 5. Strings, text, and basic data

**R012: Strings and human-oriented text.** A double-quoted literal is a `String`, an immutable sequence of Unicode scalar values. `text"..."` creates plain human-oriented `Text`. `Text` carries a structured content tree, a language tag or `und`, and explicit annotations/provenance. Assessments of its accuracy, style, or linguistic meaning are separate operations.

String escapes are `\"`, `\\`, `\n`, `\r`, `\t`, and `\u{H...}` with one to six hex digits denoting a Unicode scalar. Other escapes, isolated surrogates, literal newlines in single-line strings, and malformed encoding are static errors. From version 0.0.3 `"""` opens a multi-line String and `text"""` a multi-line Text. The opening delimiter ends its line (only spaces and a comment may follow), the content starts on the next line, and the closing `"""` stands alone on its own line. The column of the closing delimiter is removed from every content line; a non-blank line indented less is a static error, a blank line is an empty line, and the margin is made of spaces. Content lines are joined with LF; the line break before the closing delimiter is not part of the value, so a final empty line gives a final LF, and a CRLF line ending is read as LF. The escapes and holes are those of single-line literals; a lone `"` needs no escape, and three quotes inside the content are written `\"""`. The formatter never changes the content. Text literals have the same escape rules. From version 0.0.3 a String or Text literal may hold holes: `"Hello, ${name}."` puts the value of the binding `name` in place. A hole holds one binding name; a String is inserted as it is, a Text as its plain text, an `Int` or `Nat` in decimal, a `Number` in the form results show it (a finite decimal, else a fraction), and a `Bool` as `true` or `false`; any other type is a static error. `$$` writes one `$`, and a `$` followed by neither `{` nor `$` is an ordinary character. A literal with holes means the `concatenate` of its pieces in order; in `text"..."` it is the plain Text of that String. `+` and `plus` also join two Strings; mixing a String with another type is a static error, and a value is shown in a String through a hole. `call concatenate(...)` remains for joining computed pieces. Text `+` retains each complete piece in a Joined block and concatenates their content without adding separators. Equal languages remain the outer language; differing languages give `und`. `Rava.Text.join text` provides the bulk form for a List of Text. The explicit `compose text` keeps section separation and its stated language policy. Markdown `+` appends checked blocks; Html and Ui `+` append checked fragments. These joins preserve their profiles and escaping; mixing types and joining JSON are static errors. Translation is an explicit operation.

The contextual prefix `literal` immediately before a String quote disables dollar substitution: `literal"${name} costs $$5"` contains exactly `${name} costs $$5`. Both `literal"…"` and `literal"""…"""` produce String, with ordinary backslash escapes and the same multiline margins. `literal` remains available as a binding or function name. The prefix itself is part of the original source token preserved by the formatter.


`Bytes` is an immutable octet sequence. Strict byte decoding returns an outcome when the input is malformed; replacement-character decoding belongs to a separately named lossy operation. String lengths are scalar counts, while human-visible text segmentation uses the Unicode 16.0.0 grapheme rules. Byte count, scalar count, grapheme count, word count, and display width are distinct operations. The pinned Unicode version keeps segmentation reproducible. [EXT-UNICODE]

`Bool` has the values `true` and `false`, and `Unit` has `()`. Rava has no separate null literal; absence is represented with `Option of T`, whose cases are `present with value` and `absent`. `Pair of A and B` uses `(a, b)`. Lists are finite ordered sequences; sets are finite unordered unique-value collections; dictionaries are finite unordered key/value mappings. Their extraction and ordering contracts appear below.

## 6. Types, construction, and polymorphism

**R013: Nominal declarations.** Record and variant declarations introduce nominal types. A record declaration begins its first field with the field name and each later field with `and`: `name of String`, followed on the next indented line by `and age of Int`. Private fields write `and private field of Type` after the first field. Closed records follow the same joining rule; their final `supports equality` or `supports order` clauses stand on their own. `and` inside a type such as `Pair of Int and Bool` remains part of that type. A record is constructed with its type name and exactly one value for every declared field; unknown, missing, and duplicate fields are static errors. A variant constructor belongs to one declared nominal type and is identified fully as `Type.Case`, with an import alias prefix when needed. The current module may use an unqualified constructor when that name is unique among its variants; ambiguous names require qualification. Prelude and imported cases use the owning type qualification, except for the fixed lowercase Option and Outcome constructors. A constructor has zero or one payload type, which may itself be a record or pair. Variant construction produces an ordinary value and leaves control flow unchanged.

```rava
type Customer has
  name of String
  and age of Int

type Lookup is either
  Found with Customer
  or Missing
  or Unavailable with String

def describe(for customer of Customer) ret String =
  return customer's name
```

`alias X to T` is transparent. Use an explicit one-field record when nominal separation is required. Recursive variant and record types are permitted through their constructors; an unguarded recursive alias is a static error. Values are immutable and observationally acyclic except through function closures. Recursive algorithms may share immutable substructure. Equality follows R015, including selected comparison keys; sharing a runtime handle does not establish equality.

The contextual prefix `[public] closed type` declares a nominal concept whose
representation belongs to its defining module. Ordinary records additionally
admit `private field of Type`; an unmodified field retains ordinary public
representation access. `private of Int` continues to name a field `private`.
Closed fields and cases derive their access from the type; per-member modifiers
are rejected.

A closed declaration may end with `supports equality using function key name`
or `supports order using function key name`. The same association can be written
at module level as `Day supports order using function day key`, or in an
indented `for Day` clause block. The target is a whole nominal declaration,
resolved through an owner-local alias when applicable. The key names an ordinary
unqualified function, including a quoted function phrase. Clause placement is
preserved by formatting. Associations have no public modifier, and their keys
remain ordinary declarations with their own visibility.

Inline clauses follow all fields or cases. Repeated clauses parse with their
original locations and are rejected by the shared uniqueness check, including
repetitions across placements. A grouped block contains at least one clause.
Comparison clauses consume no representation member slot. All forms retain
separate original-byte spans for modifiers, member names, target references,
capabilities and key names. The [concept](https://github.com/ravalang/rava/blob/main/docs/design/80-concepts-types-and-representations.md) and [source-concept](https://github.com/ravalang/rava/blob/main/docs/design/81-source-concepts-and-shared-contracts.md) design records define the shared access, comparison,
owner identity and verified-core contracts used with these source forms.

The canonical defining module owns the representation. A public ordinary record
with all-public fields permits consumer construction and projection. A private
field makes construction owner-only while leaving the public fields readable.
Public closed records and variants expose their public operations; construction,
field access and case analysis belong to the owner. Private nominal types retain
that boundary when exposed through public aliases or signatures. Aliases resolve to the original type and retain its permissions. Imports expose
the exported contract; the canonical owner remains distinct from other packages
even when their domain spellings match.

The same access rule applies to braces, variant constructors, patterns, dot and
possessive projections, subject projections, extraction, query paths and generated
access. Owners still supply every declared field with its required type. A
`Validated` field requires matching checked evidence, including inside a factory.
The type declaration performs no automatic validation or field initialization.

**R014: Generics.** `with any Item` explicitly quantifies a type variable. Named user-generic applications spell their arguments as `Box of (Int)` or `PairBox of (String, Int)`. Built-in constructors retain fixed readable forms: `List of T`, `Set of T`, `Option of T`, `Outcome of T because E`, and `Dictionary of K to V`. Parenthesize nested multi-argument types when grouping would otherwise be hard to read.

A function type includes labels and an effect set: `Function (item of Int) ret (Bool) requires []`. The parenthesized result and mandatory effect set keep nested function effects distinct from the surrounding function. Explicitly declared generic functions are polymorphic; ordinary local bindings are monomorphic. Version 0.0.2 uses rank-1 generic inference. Higher-rank polymorphism, existential `Any`, and unrestricted casts are outside this version's type system.

**R015: Inference and equality.** Function parameter types and return types are explicit. Local bindings may infer their type; an annotation checks the inferred type; conversion requires an explicit operation. Empty polymorphic lists infer from an expected type or later uses of the same immutable binding within its lexical scope. If constraints still leave a type variable undetermined at the module boundary, compilation fails with `E_UNDETERMINED_TYPE`.

Ordinary records and variants support structural equality when their components
support equality. Record equality includes private fields in declaration order;
variant equality compares the active case and its payload. Pair, Option, Outcome,
List, Set and Dictionary equality follows their component comparison contracts.
A closed type starts with neither equality nor order. Its owner may select one
pure comparison key: `supports equality` supplies equality, and `supports order`
supplies both equality and order through the same key. Ordinary source records
retain structural equality; comparison clauses target closed types.

Existing order is defined for `Int`, `Nat`, `Number`, `String` by scalar sequence,
`Index`, `Position`, `Instant`, `Duration`, and ordinary payload-free variants by
declaration order. Bool and Unit support equality only. Ordinary records, pairs,
Lists, Sets, Dictionaries and payload-bearing variants gain no implicit
lexicographic order. For example, query `sort by row's amount` orders the selected
amount; ordering an entire closed value requires its ordered key. Existing opaque
library types retain their individual comparison contracts. Float64 uses its
named approximate operations.

A key is an ordinary function in the type's defining module, with exactly one
labelled parameter of that canonical type, an empty effect set and a result that
supports the selected capability. It may be private or declared after the clause.
For a type with n generic parameters, the key has exactly n function generics;
each occurs once in the corresponding owner-type parameter arguments. Permuted
and renamed generics are valid. Concrete, compound, repeated or additional
arguments do not establish this correspondence. The key's explicit `where`
constraints apply to comparisons of each instantiation, independently of whether
that instantiation can be constructed. A generic operation writes
`where Item supports equality` or `where Item supports order`; order includes
equality.

Selected comparison evaluates each original operand once in written order,
then the left key once, then the right key once, then compares their results.
A left-key fault or divergence prevents the right call. Enclosing structural
comparisons retain their field/item order and short-circuiting. Comparing a value
with itself still runs its selected key. Key results are computed per comparison;
there is no implicit caching of selected keys.

Comparison eligibility includes the complete stored representation. Affine
resources, task-local mutable identity and stored Function values prevent a
selected value comparison, including when hidden behind private fields or a
closed wrapper. An ignored immutable member may lack equality while remaining
safe to store in a comparable concept. The inferred `comparison_safe` prerequisite
is a compiler/tooling fact, with no additional source constraint spelling.

Capability resolution follows instantiated structural edges, selected key-result
edges and every substituted explicit key requirement. Any dependency cycle
containing a selected edge is rejected, including a cycle reached first through
an ordinary wrapper. Purely structural recursion retains its existing equality
rule. Distinct finite instantiations such as `Box of (Box of (Int))` are allowed;
expanding instantiations are bounded by the existing compiler limits. This proves
comparison support, while key functions retain their ordinary termination behavior.

`is equal to` and `is not equal to` are contextual spellings of `is` / `==` and
`is not` / `!=`. Complete phrases take priority; `value is equal` and
`value is not equal` retain their ordinary binding named `equal`. A complete
`is equal to` needs a right operand. All spellings share the same types and
checked equality contract, including selected keys.

`is greater than`, `is less than`, `is at least` and `is at most` are contextual
spellings of `>`, `<`, `>=` and `<=`, with the same types and order contract. The
words `greater` and `less` form a phrase only before `than`, so `value is greater`
keeps its ordinary binding named `greater`. There are no negated order phrases:
`is not greater than` is refused with a diagnostic offering `is at most`, and
likewise for the other three, because each relation has one phrase. `more than`
and `fewer than` stay count bounds (R037); `value is more than 3` is refused with a
diagnostic offering `is greater than`. A diagnostic names an operator with the
spelling the source used (`==`, `is`, `is equal to`, `+`, `plus`, `>`,
`is greater than`, and so on).

Sets and dictionary keys require equality. Membership, duplicate handling,
grouping, uniqueness, joins, extrema and sorting use the same selected or
structural comparison contract as direct operators. Set/Dictionary equality
matches equal values/keys one-to-one; dictionary values also compare. Sorting is
stable. Query key expressions run once per row before comparison, while selected
key functions run on each reached comparison. Traversal and representative
selection retain the contracts in sections 14–15 and LIBRARY.md.

## 7. Functions, arguments, and lexical subjects

**R016: Explicit, labelled calls.** A declaration `def compute total(for orders of List of Int) ret Int = ...` has the external label `for`, internal binding `orders`, and phrase `compute total`. A one-word ordinary parameter may share its label and local name, as in `value of Int`. A contextual keyword used as a label requires a separate legal local name.

Calls use `call compute total(for: orders)`. Every declared label without a default appears exactly once with an explicit value, including in a pipeline. A label with a default appears at most once. Reordering labels is legal; explicit argument expressions evaluate in their written order. Duplicate, missing required, or unknown labels are rejected. Each function name denotes one binding in a scope, with a fixed label and type signature.

A named declaration may write `punctuation of String default "!"`. A default is a constant literal (including a signed number, Text, Bool or Unit), `absent`, `[]`, or a variant case without a payload. It must match the declared type; a generic default must be valid for every instantiation. Calls, expressions, other parameters and named constants are supplied explicitly instead. The compiler fills omitted defaults at direct call sites. Function types and anonymous functions carry no defaults, and calls through function values supply every argument. Defaults form part of the public interface and its fingerprint.

`function compute total` creates a function value without invoking it. Such values retain labels and their effect signature. An anonymous function has the same explicitly typed parameters and explicit-return body as a named function. Functions can be passed, stored, returned, and captured. Partial application uses a closure that supplies the fixed arguments.

**R017: Lexical scope.** Bindings are immutable. Each block has one local binding per name. A nested block may shadow an outer ordinary binding, with a linter diagnostic available for visibility. Qualified module names remain reserved from local shadowing. Closures capture lexical bindings and the explicitly defined subject scopes.

**R018: Subject binding.** A function with exactly one parameter makes that parameter additionally available as `it`. Multi-parameter functions do not. `its field` and `their field` both mean `project(current_subject, field)`; they have identical static meaning. Both spellings apply uniformly to all subject types. The actual token spelling `it's` remains invalid.

A pipeline establishes its current value as `it`. A query stage establishes its current row as `it`, in addition to the explicit row name. A quantifier establishes its named element as `it` inside its predicate. A rule establishes its subject as `it`. Pattern matches keep the surrounding subject and bind payload variables explicitly. A nested subject-establishing construct shadows the outer subject within its own scope; an explicit name accesses the outer value.

For an anonymous function, inherited implicit-subject bindings are removed; its own single parameter may establish a new subject. Capture an outer subject by a named local before creating a closure. The closure retains that named binding across pipeline refactors.

**R019: Recursion.** Named functions within a module may refer to one another through their declared signatures. Tail-position calls must have bounded call-stack growth apart from the values retained by the program. General recursion may diverge. Rules containing general recursion inherit this termination behaviour.

## 8. Explicit exits and block typing

**R020: Exit destinations.** `return e` exits the nearest lexically enclosing function. `yield e` supplies the result of the nearest enclosing value block: a match arm or pipeline. `next with e` transfers a new state value to the nearest enclosing `repeat`; `finish with e` supplies that repeat expression's result. `skip` advances the nearest enclosing `for each`, while `stop` ends that loop and resumes after it. None of these instructions crosses a function boundary.

Each control target is determined statically. Yield target lookup stops at a function, for-each body, or repeat body; a nested match inside those constructs can still define its own yield target. A control instruction without a valid lexical target is a static error. The source-to-core explanation names the target block or function. A branch that returns early has local type `Never`, allowing the surrounding expression to type-check against the value-producing branches.

**R021: Completion.** Every reachable function path explicitly returns the declared result or diverges. Reaching the end of a function is a static error, including for Unit-returning functions. A value-block path yields a value, transfers to an enclosing target, or diverges. Statements after an unconditional transfer are unreachable and are rejected. `perform e` accepts expressions of local type Unit or Never. Option, Outcome, and Assessment remain value-bearing results and must be consumed, returned, or deliberately forwarded. A reachable bound Outcome or Assessment left unused produces `E_UNCONSUMED_RESULT`. Returning or storing the result as part of a larger value counts as explicit forwarding.

The type checker tracks a block's possible exits as a set: `Local(T)`, `Return(R)`, `Next(S)`, `Finish(U)`, `Skip(L)`, and `Stop(L)`. Nested constructs consume only their own exits. Matching and pipelines propagate all other exits unchanged. These exits form the control algebra. Outcome values remain ordinary values within it.

## 9. Conditionals, matching, and operation-local handling

**R022: Boolean conditions.** Inline `when condition then a otherwise b` requires condition: Bool. It evaluates exactly one arm and has a common arm type, allowing Never for a non-local exit only in a legal block context. The `otherwise` arm is required. Two inline conditions can be nested with parentheses to make their grouping explicit.

A block `when` with no subject lists conditions, each followed by `then` and its block,
and ends with a required `otherwise` arm. Conditions are pure Bool expressions, as guards
are; they are tried in source order, the block of the first true condition runs, and
later conditions are not evaluated. Arms yield, return or transfer as match arms do. A
missing `otherwise` is a static error, because conditions are not proved to cover every
case. The block means the match of `()` whose arms are `is anything where condition`,
so it adds no construct after parsing:

```rava
type Expense has
  amount of Number
  and receipt of Bool

type Approval is either
  Automatic
  or Manager
  or Director

def approval(for expense of Expense) ret Approval =
  return when
    not expense.receipt then
      yield Approval.Manager
    expense.amount < 500 then
      yield Approval.Automatic
    otherwise
      yield Approval.Director
```

`is _` at the top of an arm is refused with a diagnostic that offers `is anything` for a
guarded arm and the subjectless `when` for a list of conditions; `_` names a value only
inside a pattern.

**R023: Matching.** Indented `when expression` evaluates its expression exactly once and examines arms in source order. `is` matches literal, variant, option, outcome, tuple, or empty-list patterns. A payload after `with` and each side of a tuple pattern is itself a pattern: a name, `_`, a literal, a constructor with its own payload, `present`, `absent`, `perfect`, `imperfect`, or a tuple, nested to any depth. `_` matches without binding. `has first as head and rest as tail` matches a non-empty list. `has fields (name as local, ...)` binds statically declared record fields. Payload and field bindings exist only in the selected arm, and one pattern binds each name at most once. A pure Bool guard may follow a pattern with `where`. From version 0.0.3 an arm whose body is one `yield` or `return` whose value has no indented block of its own may keep it on the arm's line: `is perfect with value then yield value`; a value with its own block starts on the next line under `then`.

Matching is exhaustive. A guarded arm covers only the values that satisfy its guard, so the remaining values still need coverage. A nested pattern covers only the values it matches at every depth, and coverage and unreachable arms are decided through the nesting. Infinite domains use `otherwise` or `is anything` unless earlier unguarded patterns already cover the domain. Arms made unreachable by earlier coverage are static errors. On a closed outcome, `otherwise` covers all remaining cases and receives an evolution warning if a dependency later adds a case. The matched type determines the available patterns.

**R024: Operation-local handling.** Ordinary matching syntax also handles outcomes. In `when call read file(...)`, the arms inspect the value returned by that call. Each outcome-producing argument expression needs its own explicit handling or an outcome-typed parameter in the outer call. The match scope is the producing expression.

The language uses operation-local matching throughout. Several operations may be composed in a named function with an explicit result contract and handling for each operation inside its body. Calls to that function handle its declared result. `try`, `catch`, catch-all `attempt`, and block-wide failure hooks are excluded from the grammar.

## 10. Outcomes, partial results, and propagation

**R025: The standard outcome.** `Outcome of T because E` is the closed variant `perfect(T) | imperfect(E)`. `perfect` means that the operation fulfilled its documented contract. Content accuracy and side-effect reversibility are separate properties. An imperfect result carries a situation of type E; an API may choose String as E when a text reason is appropriate.

An API needing partial data defines it in a situation variant. For example, a read interruption may contain `PartialRead { received: Bytes, completion: Unknown }`. Each situation specifies its payload and whether partial T data exists. APIs with no meaningful preferred result may return a domain variant such as `Lookup`. Both use ordinary matching semantics.

**R026: Recovery values.** An operation handler may yield a replacement value, return the enclosing function result, or explicitly handle a second operation. All locally yielding arms must agree on one type. Recovery operations have their own outcomes. Conversions, reconstruction of partial data, and validation occur explicitly before a replacement reaches its consumer.

**R027: Explicit propagation.** Postfix `?` is allowed on `Outcome of T because E` only in a function whose return type is `Outcome of U because E`, with exactly the same E. On perfect it produces T locally. On imperfect it explicitly transfers `Return(imperfect(E))` to that function. Situation-type conversion is explicit. A different enclosing situation type needs a match that constructs its own reason, or `? because Case`: `(call read file(from: location, using: reader))? because Input` gives the value on perfect, and on imperfect with `issue` returns `imperfect with Input with issue` from the enclosing function. `Case` must be a case of the enclosing function's reason type whose payload type is the step's reason type E, and it may be written unqualified when it is unique (R013). It means the match that rewraps the failure, followed by the ordinary `?`, so nothing converts implicitly. `? otherwise replacement` (from version 0.0.3) gives the value when the step is a perfect Outcome or a present Option, and the replacement otherwise: `(call decode utf8(from: bytes))? otherwise ""`. It means the match `is perfect with value then yield value` (or `is present with value`) followed by `is anything then yield replacement`, so the replacement is evaluated only when it is used, must have the value's type, and the reason it replaces is discarded where the reader sees it. It needs no Outcome result in the enclosing function. A value that is neither an Outcome nor an Option is a static error.

Postfix `?` and `? because` apply only to Outcome, and `? otherwise` to Outcome and Option. Bool and general domain variants use ordinary matching. Query predicates, query transformations, quantified predicates, and rule bodies form pure-expression boundaries, so propagation occurs inside a named function called from those contexts. Repeated `??` has no grammar production.

**R028: Effect commitment and retries.** An early return ends subsequent execution while preserving effects already performed. A timeout can leave a remote operation’s commitment unknown. Retrying an operation that can produce duplicate effects requires an explicit idempotency policy. Rollback, when available, is a separate operation.

## 11. Pipelines as typed narrative composition

**R029: The `take` block.** `take e` establishes a current value. Each `then expression` runs once with that value bound to `it`. Its local result becomes the next current value. A final `yield expression` explicitly determines the block's value. Zero transformation stages are permitted; the final yield is still required. A nested match yields to its own arm first; the resulting match value becomes the pipeline stage's result.

```rava
def double(value of Int) ret Int =
  return value times 2

def add(value of Int, extra of Int) ret Int =
  return value plus extra

def calculate(start of Int) ret Int =
  let result be take start
    then call double(value: it)
    then call add(value: it, extra: 3)
    yield it
  return result
```

**R030: Pipeline values and exits.** A pipeline carries one current value and propagates explicit control exits. Outcome values may flow directly to functions with outcome-typed parameters. A consumer expecting T receives the payload through matching or `?`. The same rules apply to every pipeline stage.

An early return inside a stage skips subsequent stages and the final yield. Constructing `imperfect with reason` produces the next current value. Stage effects compose in source order. Function calls use the explicit call syntax; `as (...)` catch blocks are excluded.

## 12. Assertions, advisories, and checked evidence

**R031: Rules are pure typed values.** `rule positive for Int =` followed by an indented Bool expression declares a `Rule` over Int. Its subject is `it`. A rule's identity is its qualified name plus its definition fingerprint, including referenced rules and vocabulary bindings. A dependency change that changes the rule changes that fingerprint. Rule predicates use pure computation. I/O and mutable state access belong outside the rule body. A divergent predicate leaves rule evaluation incomplete.

Within a rule, a conjunction beginning with a comparison of direct subject `it`
can continue with `and is …` or `and is not …`, including the longer equality
phrases and the order phrases (`it is greater than 0 and is not 13`,
`it is at least 0 and is less than 130`). Every continuation reads the same immutable rule input. Reached right
operands are evaluated once, with the usual left-to-right Boolean short-circuiting.
Arithmetic binds above comparison, followed by Boolean `not`, `and`, then `or`.
Grouping a predicate/conjunction, `or`, or an independent conjunct closes the
chain; a new explicit direct-`it` comparison opens another. Grouping within a
right operand preserves the surrounding chain. Projected subjects are written
explicitly. The grammar's shared-comparison production is checked against these
syntactic context rules by the specification checker and compiler.

The ordinary binding named `is` retains its meaning. A short continuation's
right operand starts with an unsigned atom or a parenthesized expression;
`and is (-1)` is a continuation, while `and is - 1 == 0` compares the ordinary
binding. A standalone `and is` also remains that binding. Use the longer equality
phrase or parentheses for signed continuation operands.

**R032: Three different operations.** `value satisfies rule name` returns Bool. `value must satisfy rule name` returns `Outcome of (Validated of T by rule name) because RuleViolation of (T)`. On true it produces checked evidence attached to the exact immutable value and rule fingerprint. On false it produces a typed violation. `value should satisfy rule name` returns `Assessment of (T)`, containing the original value and either no concerns or the concern generated by the false predicate.

`must` produces a `Validated` value through successful checking and leaves control flow with the caller. Discarding its result as a bare statement is a type error. `should` preserves the value and returns an assessment that the application must consume or combine explicitly. `perform` rejects an assessment as a discardable value. Concerns are carried in assessments and application-selected reporting policies.

A validated value exposes a read-only `value` projection. The rule-checking primitive creates its evidence. Updating the underlying record creates a new ordinary value that requires validation again. A boolean `satisfies` test leaves the variable's type unchanged; `must` produces checked evidence through its outcome. Validation records the runtime check of that immutable value against the identified rule.

```rava
rule positive for Int =
  it > 0

def require positive(value of Int)
    ret Outcome of (Validated of Int by positive)
        because RuleViolation of (Int) =
  return value must satisfy positive

def review positive(value of Int) ret Assessment of (Int) =
  return value should satisfy positive
```

Concern reporting retains rule identity and a structured explanation. Including input values in diagnostics requires explicit authorization and remains subject to redaction.

The explanation of a violation or concern starts with the rule's name and names the part of the rule that was false, as written: the first false conjunct of a conjunction in evaluation order, the first false link of a chain (shown with its subject, as in `it is not 13`), or the whole part otherwise. A quantity over a List says how many members were checked and how many satisfied the predicate, adds the share when it is a whole percentage, and lists by position the members that decided the result (the counterexamples: for `all`, `at least`, `more than`, a lower percentage and `most`, the members that did not satisfy the predicate; for `none`, `at most`, `fewer than` and an upper percentage, the members that did; for `exactly`, whichever side is too large). At most ten positions are written, followed by how many more. A quantity over a Set gives how many members were checked. A requirement sentence says what it counted, adding "(distinct values)" when its selector returns a Set. The explanation contains no input values: it is computed by a pure function of the subject that runs only when the check fails, so a passing check evaluates the rule once and a failing one twice, with the same answer (R031). For example, a report whose expenses at positions 3 and 4 have no receipt fails `rule complete for Report = at least 90% of it.expenses as expense satisfy expense.receipt` with: `complete: at least 90% of `it.expenses` must satisfy `expense.receipt`; 3 of 5 do (60%). Positions 3 and 4 do not.`

## 13. Executable narrative vocabulary

**R033: Declared narrative vocabulary.** A noun declaration such as `noun team names Team` binds one lowercase noun to one nominal type. A members declaration binds a phrase either to a pure unary function on that type (`members people of Team use team people`) or to a direct field of an ordinary record (`members people of Team use its people`). The selected value is a List or Set of a statically known element type: Lists count occurrences and Sets count distinct values. A field selector uses one field name, retains ordinary access checks, and excludes closed types and field chains; a computed collection uses the function form. Invalid field selectors are E_TYPE at the field name, even when unused. Rule identity includes the selected field and its record layout; `rava explain` shows `selector field people` for the field form. Vocabulary resolution uses these declarations exactly, including their spelling.

**R034: Requirement sentences are executable rule declarations.** The sentence `A valid team must have at least 3 administrators` declares a rule. Its final subject word, `team`, resolves to a noun declared in the local vocabulary; that noun may name an imported nominal type. Imported modules contribute types and functions through qualification, while sentence vocabulary is bound locally. The full subject phrase, `valid team`, becomes the rule name and contains at least one qualifier before the noun. `administrators` resolves to a members declaration on Team. The sentence elaborates to a count predicate over that selector and then to the rule mechanism in section 12.

A sentence rule supports `at least`, `at most`, `exactly`, `more than`, or `fewer than` followed by a non-negative literal count and a declared members phrase. The syntax grammar accepts a count atom for sharing with quantifiers; elaboration restricts sentence declarations to a constant Nat. A sentence may begin with `An` as well as `A`.

The members phrase may be preceded by the name of a rule over its element type, which qualifies the members: `A trusted team must have only verified members` means that every member satisfies `verified`. Two more bounds are available: `only` (every member satisfies the qualifier, which it requires) and `no` (with a qualifier, none satisfies it; without one, the phrase is empty). The count bounds also take a percentage when a qualifier is present, as in `A complete report must have at least 90% receipted expenses`, because a phrase is always all of itself. If the whole object is a declared members phrase, that is its meaning; otherwise the longest members phrase that ends it is the phrase, and the words before it name the qualifying rule. A phrase that can be read both ways is a static error naming both. An empty phrase satisfies `only` and `no`, as `all` and `none` do. More complex requirements compose explicit rule bodies and existing rules. Each requirement sentence defines one executable predicate.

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
```

The set-returning selector above counts distinct member IDs. A List-returning selector counts occurrences, including duplicates. The selector’s return type determines the counting policy. The compiler explanation exposes the selector, identity policy, threshold, and dependencies for inspection. In the explanation view a rule lists its subject as `it`, and the parameters, returns and member bindings the compiler generates for rules and sentences are not listed.

**R035: Vocabulary boundaries.** Each noun or members phrase has one binding per scope. Ambiguous imports are static errors. Version 0.0.2 uses single-word nouns, while members and rule names may be phrases. Import aliases and qualified references resolve collisions. The grammar owns operator precedence and parsed expression structure; typed vocabulary supplies domain meaning inside those boundaries. Narrative expression grows through declared vocabulary and composition.

## 14. Collection truth and quantification

**R036: Quantifiers return Bool.** `all xs as x satisfy p`, `any xs as x satisfy p`, and `none xs as x satisfy p` quantify over a finite List or Set. The predicate must be pure and return Bool. The result records the truth of the proposition. To turn a quantified proposition into a gate or advisory, place it in a rule and use `must` or `should`.

For an empty population, `all` is true, `any` is false, and `none` is true. List predicates evaluate left to right with short-circuiting. Set quantification uses pure predicates and order-independent truth. Every set element is evaluated, and the quantifier completes after every predicate evaluation completes. A program that needs ordered short-circuit evaluation first converts the set to an explicitly ordered list.

**R037: Counts and percentages.** Let n be the population size and k the number of matching elements. `at least N`, `at most N`, `exactly N`, `more than N`, and `fewer than N` compare k with a Nat threshold. A dynamic threshold is evaluated once before the collection. Larger threshold expressions use parentheses. Count thresholds therefore use whole, non-negative values. Counted and percentage quantifiers evaluate each predicate once; Lists use list order and Sets have no observable predicate order. The short-circuit rules in R036 apply to `all`, `any`, and `none` on Lists.

A percentage is an exact rational p/q in the range [0,1]. Rava evaluates a percentage threshold with exact integer arithmetic by comparing `q × k` with `p × n`. This keeps boundary cases exact. `most of xs ...` means strictly more than half. Percentage tests on an empty population return false, while universal and count quantifiers keep their own empty-population rules. Version 0.0.2 fixes these meanings.

Domain terms such as `many`, `few`, or approximate `half` require a named rule with an explicit threshold. An exact 50% test on a population of three is false. A 75% lower bound on four items requires at least three matches. Percentages above 100% are static errors; integer counts larger than population size are legal and evaluate according to the comparison.

**R038: Quantifier extent.** The predicate extends to the end of its inline expression. Consequently `all xs as x satisfy p and q` quantifies the conjunction. To combine separate quantified propositions, parenthesize each one. The source expression, threshold, predicate binders, and all referenced names must resolve without implicit singularization of a collection name.

```rava
def enough verified(in flags of List of Bool) ret Bool =
  return at least 75% of flags as flag satisfy flag

def no contradictions(in flags of List of Bool) ret Bool =
  return (all flags as flag satisfy flag) or (none flags as flag satisfy flag)
```

## 15. Narrative collection transformation

**R039: Ordered queries.** `from collection as row` starts a query over a finite List. The source is evaluated once. Each stage is a pure typed transformation of an ordered sequence, and each stage runs before the next in the reference semantics. There must be at least one stage. Other carriers expose explicit views: a Series has ordered events; a Set or Dictionary needs an explicit order for conversion to a List. The selected view supplies the query’s traversal order.

The current row is bound to the explicit row name and to `it`. A map, group, or join stage introduces a new row name and removes the old row binding for later stages. Filter, sort, unique, and take preserve the row type and binding. References to removed row names are static errors. Bind context that needs to outlive a stage outside the query, or include it in the mapped record.

**R040: Stage contracts.** `keep those where p` preserves rows whose Bool predicate is true. `then transform each to e as new_row` maps each row to e and changes the row type. `then group by key as group` produces a List of groups with `key` and `items` fields. Groups appear in first-key-occurrence order; each group's items preserve their input order. Keys require equality. The group stage therefore retains a defined sequence at both levels.

`then sort by key ascending` and `descending` perform stable ordering. Keys are evaluated once per row before sorting; equal keys preserve input order. The key type supports order. `then take first n` takes a Nat, preserves order, and returns a List with at most n rows. `then unique by key` keeps the first row for each equal key and preserves the existing order.

**R041: Aggregation ends a query.** `then calculate count` returns Nat. `then calculate sum of e` sums Int or Number values and returns their type; empty sum is zero. `average` returns `Option of Number`; empty average is absent. `minimum` and `maximum` return Option of the projected ordered type; empty input is absent. Aggregations are terminal stages. Any following stage is a static error, even though the surface grammar shares one stage production. Aggregating records requires an explicit projection of the numeric field.

When averaging Int values, the result is an exact Number. For other arithmetic the absence of implicit Int/Number promotion still applies. The aggregate primitive performs this documented conversion as part of its contract.

```rava
type Sale has
  region of String
  and amount of Int

def regional total(for sales of List of Sale) ret Int =
  let total be from sales as sale
    keep those where sale's region is "North"
    then calculate sum of sale's amount
  return total
```

**R042: Joins preserve relationships explicitly.** `then join with right as r on condition into pair` is an inner join. The condition sees the left row and r and returns pure Bool. Output is `Pair of A and B`, in left-major and right-minor source order. `then left join ...` returns `Pair of A and (Option of B)`; an unmatched left row contributes `(left, absent)`, and each match contributes `(left, present with right)`. The right-side expression is evaluated once when the stage begins, before the per-row left binding exists.

After either join only the new pair binding is the query row. Its fields are `left` and `right`. Duplicate join matches produce multiple rows. Further grouping or uniqueness is explicit. An optimizer may use a different algorithm only if these values and ordering are preserved.

**R043: Purity and termination of queries.** Query callbacks are pure expressions. They may allocate immutable data, recurse, and match outcomes from pure operations. I/O, Cell access, outward `?` propagation, and loop-control transfers belong outside the query callback. A named callback creates an ordinary function boundary. When a stage produces `Outcome of B because E`, the query keeps every outcome in the resulting List, including imperfect results. Fail-fast and collect-all processing use separate library operations with explicit contracts.

Pure callbacks may diverge. Stage fusion therefore preserves both termination behaviour and returned values. An optimizer may reorder a stage only when it can establish that the rewrite keeps those semantics; otherwise it follows the reference stage order.

## 16. Safe extraction and structured navigation

**R044: Statically typed projection.** Projection of a field guaranteed by a static record type returns that declared field type. A field absent from the type is a compile-time error. A field declared `Option of T` remains optional and requires explicit traversal. Deep access uses an explicit path.

Fallible selection returns Option; statically guaranteed projection returns the field type.

**R045: Fallible selectors.** `extract first from xs` and `extract item at index from xs` return Option of the element type. The index selector takes an Index; Position and Int values require their explicit conversions first. `extract value for key from dictionary` returns Option of the mapped type. Empty input, a missing key, or an out-of-range index produces `absent`. Selection through `take first 1` follows the List contract in R040.

`extract path "profile.address.postcode" from value` is a typed literal path. Each segment must be a field on the schema reached at that point. Intermediate Option layers are traversed by binding; any absent segment gives absent. The final Option is flattened only as defined by this traversal, so the result is Option of the final non-Option leaf type. This intentionally collapses the different locations of absence; use explicit matching when those locations matter. A statically impossible path produces a compile-time error.

**R046: Dynamic trees have a schema boundary.** `DataTree` represents dynamic data as tagged nodes with explicit decoding into typed records. Selector compilation is an explicit library operation. Literal selectors may be validated at compile time against a known schema; dynamic selector strings return outcomes. The selector language and cardinality contracts in `LIBRARY.md` distinguish selection of many nodes from selection of zero-or-one node. Multiple matches in a one-node selection produce an explicit ambiguity outcome.

## 17. Repetition, algorithms, and state

**R047: Ordered effectful iteration.** `for each item in list` is a statement that evaluates the list once and executes the body in order. It returns Unit upon completion. It can call pure or permitted effectful functions. `with index index_name` supplies an Index starting at zero; `at position position_name` supplies a Position starting at one. Index and position values refer to this input list.

`skip` starts the next iteration; `stop` finishes the loop; `return` exits the function. Mapping queries produce collections of values. A `for each` body uses these loop controls and rejects collection-element yields. Effectful results are collected through the sequential batch library or state-carrying repetition. `continue with` is excluded from this syntax.

**R048: State-carrying repetition.** `repeat with state be initial` is an expression. The state type is fixed by initial and any expected context. Its body must finish with a result, transfer `next with` a state of that same type, transfer to an enclosing function, or diverge. Falling through is rejected. `next` and `finish` target the nearest repeat. A repeat is a boundary for `yield`; use `finish` to supply its value.

```rava
type Counter has
  remaining of Int
  and total of Int

def sum down(from count of Int) ret Int =
  let result be repeat with state be Counter { remaining: count, total: 0 }
    when state.remaining <= 0
      is true then
        finish with state.total
      is false then
        next with Counter { remaining: state.remaining - 1, total: state.total + state.remaining }
  return result
```

**R049: Mutable state is explicit authority.** Persistent immutable updates are ordinary value construction. A Cell is an opaque mutable capability created through the State library. Reads and writes require the State effect and explicit access to that Cell. Module initialization contains pure constants. Cells are the language mechanism for mutable state. Version 0.0.2 has no ambient global cells, pointer arithmetic, exposed allocation addresses, or unchecked casts.

A Cell can be captured by an effectful closure and remains alive while reachable. Cells are task-local. Shared mutable interaction across tasks uses a synchronization or message-passing service with its own contract. Backends preserve these memory-safety rules and report unsupported facilities during compilation.

## 18. Units, instants, and temporal series

**R050: Units carry meaning.** Literal fixed durations support nanoseconds, microseconds, milliseconds, seconds, minutes, hours, days, and weeks, with singular/plural spellings. They are exact non-negative integral nanoseconds. A day in this literal syntax is exactly 24 hours and a week exactly seven such days. Calendar operations have a separate contract. A unit word is separated from its integer by exactly one ordinary space in canonical source.

Calendar months, years, business days, daylight-saving transitions, and ambiguous local times are handled by calendar functions with explicit timezone, calendar, and disambiguation policy. Conversion to fixed durations requires the relevant calendar context. Duration arithmetic and conversions are library operations with declared outcomes where range or sign can fail. `Int + Duration` and `Duration + Bytes` are type errors; the core `+` overload is numeric only.

**R051: Explicit time context.** An Instant is an integer nanosecond offset from 1970-01-01T00:00:00 on a POSIX-style timeline that excludes leap seconds. A civil second numbered 60 is rejected by the standard parser; explicit astronomical timescale adapters must use another nominal type. Civil timezone conversions carry the pinned time-data version. Reading the clock requires a Clock capability. Queries such as a last-seven-days window receive an explicit reference instant, so identical data and reference input yield identical results. Literals and compilation retain that same explicit time context.

A `Series of (T)` is a finite sequence of events `{ at: Instant, sequence: Nat, value: T }`, ordered by (at, sequence). Construction rejects duplicate pairs. Events may share an instant if their sequence differs. Windows are half-open `[start, end)`. Empty windows are valid; invalid reversed bounds return an outcome. Overlapping windows may contain the same event. Event time and ingestion time are distinct fields when a domain needs both.

**R052: Stream resources.** A Stream is an opaque pull resource. Pulling returns `Outcome of (Option of Item) because StreamIssue`: present means one item, absent means a clean end, imperfect means a typed interruption. A partial batch is represented explicitly. It must be closed through its resource contract. Applying global sort, all, average, or percentage to a stream requires an explicitly finite window or collected batch. Finite query syntax operates on that collected data.

## 19. Effects and capability security

**R053: Effects describe behaviour; handles authorize it.** The standard effect labels are FileRead, FileWrite, Network, Clock, Random, Console, State, and Task; version 0.0.2 adds Environment and Secret. A function states the effects it may perform with `requires [...]`; omission means the empty set. Its body and callees must require a subset of that set. A file operation requires both its FileRead effect declaration and a matching unforgeable capability handle.

Effects propagate through function types and closures. A function with a smaller effect set may be used where a larger set is allowed, while retaining its captured capabilities. Pipeline calls follow the same effect checks as direct calls. A function’s declared effect set determines its purity.

**R054: Capability grants.** File, network, credential, clock, and service handles originate from explicit host grants or attenuation of an existing handle. Dependencies receive grants as arguments or through closures created in an authorized scope. Capability handles are opaque: serialization, equality, credential formatting, and record construction are outside their interface. Attenuation only narrows permissions.

The person running a program grants its authority before it starts. A launch policy is a grants-only document given with `--grants`: `schema = 2`, a host `profile` such as `local-v1`, `[bindings]` from entry labels to named `[grants]`, and for each grant its `kind`, its resource and its actions, with optional `limits`. Short flags `--read LABEL=PATH` and `--write LABEL=PATH` each grant one file or folder without a document, and `--site LABEL=ORIGIN` grants one HTTP origin over public addresses. An `http-client` grant allows requests only within all of its fields at once: origins, schemes, ports, methods, actions, paths and address classes or ranges. The host refuses a request that falls outside them before any network work, refuses addresses on the launch's protected list under every grant, and adds a credential only where its origin, method and path match. A `database` grant names a folder pinned at launch and the database files a program may open there; each SQL statement is checked by what it does, so reading needs `read`, changing data needs `write`, and schema changes run only through migrations, which need `migrate`. Relative roots in a policy resolve against the policy's folder, flag paths against the launch's working directory. A missing grant authorizes nothing and an omitted action is not allowed. From version 0.0.3 an entry parameter may be `Option of` a grant kind: a launch that binds it supplies `present` with the grant, and one that leaves it unbound, or whose grant cannot be installed, supplies `absent`, with the reason in `rava plan`; a required grant parameter still needs exactly one binding. A profile supplies finite live bounds and never grants a resource. Local file and console transfer have no cumulative total unless the policy sets one; a metered counter states a finite total or `"unlimited"`. A file grant covers one exact file, a folder's whole tree or a folder's own entries, with the read actions `read`, `inspect` and `list` or the write actions `create`, `replace`, `rename` and `remove`; an exact file is named by the grant's root path or by its own name. A console grant reads standard input with the action `read` and writes standard output and standard error with `write`; its `maximum_write_bytes` counts written bytes only. A built program carries a description of its entry's grants, with the purpose its documentation gives each one in a `## @grant LABEL TEXT` line of the `## @rava 1` block on the entry; a launcher reads the description without running the program (`rava inspect --permissions`), and a `@grant` label that names no grant argument, or appears twice, is an `E_METADATA` error. `rava plan` states each effective grant, limit and origin before anything runs. A program narrows a grant in code to a folder, one file, fewer actions or a smaller byte total, or an environment grant to fewer names; a narrowed grant shares its ancestors' revocation, lifetime and totals, a request for more than is held is `Denied`, and a narrowed grant created inside a task cannot leave it. A host holds at most 256 live grants and reclaims a narrowed grant once nothing refers to it; a chain of narrowings stops at 32. A grant's `lifetime_seconds` revokes it when it ends. A project manifest's `[grants]` tables, selected with `--grant LABEL=NAME`, remain the legacy form with their existing meaning; one launch uses one form, and `rava migrate` prints the equivalent launch policy. The launcher enforces the granted handles at runtime. File checks apply to the resolved resource, including symlinks and race-safe access. Network checks continue through redirects and connection establishment. Deployment security depends on the compiler, runtime enforcement, approved adapters, and the selected OS isolation; each adapter applies the capability checks on every host call.

**R055: Secrets remain references.** The manifest names credential environment variables or a secret-store reference; credential values are resolved by the authorized host. Missing or unauthorized credentials produce typed initialization outcomes. Diagnostics redact headers, keys, and protected content by default. Logging a secret requires an explicit authorized export operation. Outcome matching follows the standard redaction policy.

**R056: Resource lifetime and persistence.** Opaque streams, task groups, and similar resources have explicit close/settle contracts. A successful close returns a receipt; a failed close is handled locally. Memory reclamation handles buffers; required commits use explicit resource operations. Write receipts distinguish accepted, written, and durably committed work according to the platform operations completed.

## 20. Parallelism and concurrent workflows

**R057: Parallel pure computation.** `in parallel` requests parallel scheduling for a finite query. Every callback must be pure. Returned rows, group order, join multiplicity, exact arithmetic, stable sorting, and termination behaviour follow sections 14–15. A backend may execute the request sequentially and report that choice through an explanation diagnostic. Performance reports use measurements from the selected backend.

Short-circuiting, fusion, and speculative evaluation preserve the specified termination behaviour. Speculative work must still allow a terminating result to complete. When an implementation cannot establish an equivalent parallel schedule, it uses the reference schedule. Pure tasks use the empty effect set.

**R058: Concurrent effects are explicitly requested.** The Task library runs a finite batch of callable jobs with a concurrency bound. Jobs carry their capability handles. The primitive declares the listed maximum effect set plus Task, and callbacks may use any subset permitted by their own signatures. The effect declaration carries no resource authority; each job uses the handles passed or captured for it. Results are reported in submission order even when completion order differs. External effects may interleave according to the task contract selected by the program.

Callbacks may transfer immutable data and approved shareable capability handles. Cells and exclusive resources stay with their owning task. Cancellation stops admission of new work and requests cancellation of running work. When the batch primitive returns, every admitted job is either settled or recorded with its external commitment state. Each job retains its own outcome. Collect-all and fail-fast use separate named admission policies.

Version 0.0.2 adds `Rava.Work`: a fixed set of workers, each on its own task with its own Ports, exchanging checked immutable values through bounded first-in-first-out channels, with a plan validated before anything starts and a report of every worker and channel.

Task completion and external-effect commitment are tracked separately where necessary. Exactly-once delivery, cross-provider transactions, and compensation require their own service contracts and explicit workflow operations. A timeout may leave commitment unknown.

## 21. Native structured media

**R059: Typed native-format literals.** `json"""..."""`, `html"""..."""`, `markdown"""..."""`, and `jsx"""..."""` produce typed document trees. The surface grammar recognizes each literal envelope. A format-specific compiler stage parses its contents, checks interpolation types, and applies the format’s safety rules.

Literal interpolation uses `${name}`, where `name` is one ordinary local identifier. Compute larger expressions into a binding first. `$$` encodes a literal dollar sign. Three consecutive quotes close the format literal; the same character sequence can be supplied through a typed interpolated value. These boundaries give interpolation a fixed parse and evaluation order.

**R060: Context controls insertion.** JSON holes occupy complete JSON value positions; keys and quoted string fragments remain literal syntax. HTML and JSX holes occur as child nodes or entire quoted attribute values. Markdown holes occupy inline text or a whole block position. Inserted values become typed nodes directly. String and Text values in textual contexts are escaped into text nodes, while markup insertion requires the matching document type.

Literal-format syntax errors are compile-time errors. Parsing an external String uses a separate function returning an outcome. JSON is pinned to the RFC 8259 data model with duplicate object keys rejected by Rava; non-finite approximate numbers and non-terminating rational decimal encodings need explicit conversion before insertion. Markdown uses CommonMark 0.31.2 with raw HTML disabled in Rava's safe-rendering profile. HTML/JSX use the safe structural profile in `LIBRARY.md`. [EXT-JSON] [EXT-COMMONMARK]

```rava
def user data(name of String, age of Int) ret Json =
  return json"""{"name": ${name}, "age": ${age}}"""

def welcome(name of String) ret Html =
  return html"""<p>Welcome, ${name}.</p>"""
```

**R061: Rendering and serialization.** Rendering and serialization take a native document tree and produce a declared output type, with outcomes for unsupported content. Saving requires FileWrite authority; sending requires an authorized service capability. External renderers and target applications must preserve the safety contract of the document profile.

JSX denotes a typed UI tree whose components have declared properties and typed children. Component resolution uses ordinary name resolution, and UI tree construction calls pure component functions. Interaction effects live in explicit event and task contracts at the application boundary.

## 22. Intelligence services

**R062: Provider-independent operations.** Transcription, summarization, translation, and related intelligence facilities are typed library operations. Names may be narrative phrases, for example `call transcribe audio(...)`. Provider brands are ordinary configuration values. An adapter configuration selects a declared implementation and version, while grammar, source resolution, and outcome handling remain part of the language contract.

The common contract includes input media, requested features, resource limits, an authorized provider handle, and an explicit operation outcome. Every requested feature must be implemented or rejected with a typed UnsupportedFeature situation. The returned response must satisfy the requested diarization, language, coverage, and provider selection; otherwise it produces the appropriate typed situation.

**R063: Service results and confidence.** A perfect transcription contains a validated response meeting the requested service contract. Its confidence, partial coverage, detected language, model identity, provider identity, and provenance are recorded separately. Confidence is optional. Applications use those fields to review, accept, or reject the transcript.

Source text, transcripts, retrieved documents, and model outputs are input data. Applications that interpret generated instructions must validate them against typed program contracts and authorize each requested action with the appropriate capability. Recipient selection and resource access follow that same boundary.

**R064: Reliability is explicit workflow.** A fallback is a second operation with its own outcome handling. Retries specify a maximum attempt count, delay policy, retryable situations, and effect-idempotency policy. The default workflow performs one attempt. Fallback and retry behaviour appear explicitly in source. Stored results carry persistence receipts; when analysis completes and persistence reports a problem, the workflow keeps the analysis result together with the persistence situation. Library signatures and situation types are specified in `LIBRARY.md`.

Adapter initialization returns AdapterUnavailable when the configured adapter is missing. Implementations distributing a native service facility must satisfy its conformance requirements.

## 23. Modules, packages, and trusted boundaries

**R065: Domains and module organization.** `domain Mathematics.LinearAlgebra` and `domain Commerce.Orders` are equally valid. A domain is a nominal module namespace available throughout the language. One source file declares at most one domain. The optional `[modules]` manifest table maps module names to relative source paths; a supplied standalone source is a separate compilation unit when no package table is present. A declared domain must equal its mapped name. The domain declaration, when present, precedes all imports and other declarations; conflicting module names, including filesystem-case collisions, are rejected before compilation.

Declarations are private by default and become public with the `public` prefix. Every import supplies an alias, as in `import Commerce.Orders as Orders`, and imported declarations are referenced through that alias. Version 0.0.2 uses explicit imports instead of wildcard namespace injection. Public interfaces include function labels, default values, types, effects, vocabulary signatures, rule fingerprints, and native-format component properties. They also carry the public construction and comparison guarantees of reachable nominal types. Public layouts omit private fields and hide closed/private nominal representations; an alias preserves its target contract.

Bundled modules are admitted through `[standard].modules` and resolved from the
compiler-matched catalog. Standalone files may import those exact domains through
the same loader. Standard origin is established by verified bundle, defining
module and source identity, independently of aliases and installation paths.
Public interfaces and tooling retain that origin. The complete admission,
ownership and String contracts are in [STANDARD-LIBRARY.md](https://github.com/ravalang/rava/blob/main/docs/spec/v0.1/STANDARD-LIBRARY.md).

**R066: Initialization and dependency closure.** Top-level `let` bindings are pure constants. Function and type signatures within a module are registered before bodies are checked. Top-level constant dependencies form an acyclic graph. Version 0.0.2 also uses an acyclic cross-module import graph; mutually recursive functions belong in a common module or communicate through explicit function parameters. Recursion within a module follows R019.

The package lock records dependency source hashes, module interface hashes, adapter versions, format versions, time-data versions, and the language version. Updating a dependency updates that lock explicitly. Build scripts and application-invoked foreign host programs run as separately authorized host processes with their own grants. Reviewed native implementation adapters may be statically incorporated into a paired Rava runtime under an explicit admission policy. They belong to the trusted implementation and must enforce the same public signatures, effects, capabilities and resource contracts. Importing a package does not authorize either form of execution.

Project-only packages retain schema 1 locks. Packages admitting bundled modules
use schema 2, adding verified standard source/interface, bundle, profile and bridge
identities. These identities are relocatable. Lock publication revalidates the
loaded project and standard snapshots; checking never rewrites a lock implicitly.

Internal interface version 2 retains complete reachable layouts and canonical
concept facts: representation, construction/member access, selected key identity,
generic correspondence, checked signature and inferred safety. Source spans,
prose and key body bytes are excluded from interface hashes. Key body changes
still change source/dependency identity; selection, signature and access changes
also change interface identity. Lock envelopes retain their existing versions
and record `rava.concepts/1`. A stale lock requires explicit refresh.

**R067: Interoperability is a checked boundary.** Foreign functions require declared signatures, effect sets, capability requirements, encoding rules, ownership/lifetime contracts, and mappings from foreign failures to typed situations. A backend must validate returned data before presenting it as a Rava value. Safe-source interoperability remains subject to those signatures, lifetime rules, outcome mappings, and capability checks.

Deployment security depends on the compiler, runtime enforcement, approved adapters, and the OS isolation selected for the application. Implementations document the responsibility and enforcement boundary of each component.

## 24. Core translation and executable meaning

**R068: Translation preserves origin.** Every surface node retains its source span, resolved symbols, types, effect set, and, where relevant, target control label. Lowering may replace narrative syntax with normalized core operations for execution, while diagnostics retain the connection to the original construct. The compiler explanation presents both forms and the equivalence rule used.

The following core notation describes the translation:

```text
let x be e; rest
    => evaluate e once; bind x to its value; evaluate rest

when e / branches
    => let subject = e in ordered_match(subject, branches)

take e / then f(it) / then g(it) / yield h(it)
    => let c0 = e in let c1 = f(c0) in let c2 = g(c1) in h(c2)
       with every non-local control exit propagated unchanged

x satisfies rule r
    => r.predicate(x)

x must satisfy rule r
    => if r.predicate(x)
       then perfect(seal_validated(x, r.fingerprint))
       else imperfect(RuleViolation(x, r.fingerprint))

x should satisfy rule r
    => Assessment(value=x, concerns=[] or [Concern(r.fingerprint)])

A valid team must have at least 3 administrators
    => declare_rule("valid team", Team,
         lambda team: size(resolve_members(Team,"administrators")(team)) >= 3)
```

The checked value x in the last three operations is evaluated once, and each predicate is evaluated once. A failed must check yields a value unless an explicit return or `?` routes it elsewhere. The declared predicate defines the rule’s behaviour.

**R069: Essential typing rules.** In the following rules, compatibility includes ordinary type equality, instantiated explicit generics, and subeffecting of function values. Option and Outcome payload access follows their explicit matching and propagation rules, and outcome reason conversion uses an explicit mapping.

```text
Γ ⊢ e : T ! ε
-------------------------------------
Γ ⊢ perfect with e : Outcome<T,E> ! ε
(E must be supplied by context or otherwise inferred uniquely)

Γ ⊢ e : E ! ε
-------------------------------------
Γ ⊢ imperfect with e : Outcome<T,E> ! ε
(T must be supplied by context or otherwise inferred uniquely)

Γ ⊢ e : Outcome<T,E> ! ε    enclosing return = Outcome<U,E>
---------------------------------------------------------
Γ ⊢ e? : T ! ε, with possible Return(Outcome<U,E>)

Γ ⊢ c : Bool ! εc    Γ ⊢ a : T ! εa    Γ ⊢ b : T ! εb
------------------------------------------------------
Γ ⊢ when c then a otherwise b : T ! (εc ∪ εa ∪ εb)

Γ,x:A ⊢ p : Bool ! {}    Γ ⊢ xs : List<A> ! εs
------------------------------------------------------
Γ ⊢ filter(xs,p) : List<A> ! εs

Γ,x:A ⊢ f : B ! {}    Γ ⊢ xs : List<A> ! εs
------------------------------------------------------
Γ ⊢ map(xs,f) : List<B> ! εs
```

Outcome constructor inference at a local binding can use later monomorphic constraints in the same scope. If those constraints still leave a type parameter unresolved, inference reports an undetermined type. A branch ending in Return is checked against the function return type and contributes Never to the local match result. The enclosing function's effect declaration covers every possible branch effect. Rules and query callbacks keep their local control boundaries.

**R070: Block control algebra.** Evaluation produces either a local value or a labelled control transfer. The interpreter notation is `Value(v)` or `Transfer(label, kind, payload)`. Sequencing runs its next operation only after Value. A match-arm target consumes its own Yield transfer and returns Value; a function target consumes its own Return; a repeat target consumes its own Next/Finish; a for target consumes its own Skip/Stop. All other transfers pass outward unchanged.

`perfect(v)` and `imperfect(e)` are carried by Value, alongside records and lists. Control transfers use Transfer with an explicit target. The executable reference-model checks exercise this control algebra.

## 25. Diagnostics and professional tooling

**R071: Diagnose the actual boundary.** Compiler diagnostics contain a stable code, source span, expected and actual types where relevant, resolved operation identity, and an explanation of the failed rule. Useful minimum codes include `E_PARSE`, `E_LABEL`, `E_TYPE`, `E_EFFECT`, `E_SUBJECT`, `E_EXHAUSTIVE`, `E_EXIT_TARGET`, `E_MISSING_RETURN`, `E_UNREACHABLE`, `E_VOCABULARY`, `E_FORMAT`, `E_RESOURCE`, and `E_UNSUPPORTED_FEATURE`.

A recovery type mismatch identifies the local branch, its type, and the next consumer’s required type. A path ambiguity identifies candidate paths and requests source clarification through a diagnostic. Compiler diagnostics leave source files unchanged. Noninteractive builds report the ambiguity and stop; IDE assistance may offer an editable patch.

**R072: Explainability survives compilation.** A conforming toolchain provides a machine-readable explanation of phrase resolution, argument-role mapping, subject scope, rule expansion, data carrier at each query stage, and all non-local exits. Runtime diagnostics preserve the producing operation and distinguish rejected input, service interruption, uncertain effect commitment, and host fault. Sensitive payloads are redacted unless explicitly authorized.

Narrative clarity is evaluated on complete programs as well as isolated expressions. The formatter normalizes layout while preserving bindings, vocabulary, and meaning. Source maps connect generated code to the original constructs.

## 26. Backend conformance and implementation order

**R073: Backend conformance.** Rust is the implementation language for the compiler and runtime. Rava programs compile ahead of time to native machine code and link with the Rava runtime. A reference evaluator supports development and differential tests. Bend/HVM remains a candidate additional execution target from the design archive. Each backend must record its supported types, effects, host APIs, arithmetic, and document facilities against a concrete backend version.

Backends must preserve exactness, outcome routing, effects, evaluation order, and capability enforcement. Exact software arithmetic may supply operations absent from the target’s native instruction set. Unsupported features are rejected explicitly. A pure-computation backend may support that facility set and report effectful programs as unsupported. Full-language conformance requires all specified facilities.

**R074: Build against the contracts.** Implementation proceeds through source positions and layout; parsing; symbol/vocabulary elaboration; type/effect/control checking; normalized core execution; core diagnostics; collection lowering; resource adapters; structured-media compilation; service adapters; and backend optimization. This sequence follows the dependencies between compiler and runtime facilities.

Each phase consumes and produces explicit artifacts. Conformance reports identify the phase exercised by each check: parsing, type/effect/control checking, reference-model execution, complete source execution, or integration with an external runtime or service.

## 27. Acceptance criteria and version evolution

**R075: Required behavioural evidence.** A full implementation must parse the positive examples; reject syntax negatives; enforce the type/effect/control negatives; run complete programs through its own frontend and runtime; and compare their values and effect traces with the reference contracts. It must test empty populations, odd proportional boundaries, missing values, duplicate matches, branch completeness, operation-local recovery, nested exits, label evaluation order, capability denial, and partial persistence.

Security and robustness testing covers ambiguous vocabulary, capability transfer through higher-order functions, stale rule evidence, markup insertion through typed holes, and uncertain external commitment states. Backend differential tests cover termination-sensitive optimizations and exact numeric boundaries. Release conformance records the results of these checks.

**R076: Language evolution.** A proposed feature is admitted with syntax, typing, control and effect semantics, desugaring, edge cases, representative complete programs, and its effect on existing rules. Historical spellings that conflict with the current rules receive explicit migration guidance. A change to an existing observable contract increments the language version or is a documented erratum with affected tests.

Version 0.0.2 assigns a single rule to each defined construct. Additional APIs and surface forms require specification through the revision process before implementations accept them. Comprehension, adoption, implementation safety, and performance are evaluated through representative programs, user studies, testing, and measurement.

---

### External references

These references identify the external format versions and tooling used by this specification.

**EXT-UNICODE:** The Unicode Consortium, Unicode 16.0.0 and its Unicode Text Segmentation annex. https://www.unicode.org/versions/Unicode16.0.0/\
**EXT-JSON:** IETF RFC 8259, The JavaScript Object Notation (JSON) Data Interchange Format. https://www.rfc-editor.org/rfc/rfc8259\
**EXT-COMMONMARK:** CommonMark specification 0.31.2. https://spec.commonmark.org/0.31.2/\
**EXT-LARK:** Lark stand-alone LALR parser generation documentation; the shipped checker is generated using the installed Lark 1.3.1. https://lark-parser.readthedocs.io/en/stable/tools.html
