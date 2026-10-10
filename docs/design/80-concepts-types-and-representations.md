# Design 80 — Rava concepts, types and representations

**Status:** The language model for concepts, types and representations. Its
source spelling, comparison account and shared representation are
[Design 81](81-source-concepts-and-shared-contracts.md), implemented in Rava
0.0.2; generated codecs (C7) and runtime descriptors (C8) are later work.

## Problem

Rava already has nominal types, rules, checked evidence, explicit modules,
capabilities, owned resources, metadata and codecs. The rules connecting them
need to make a concept equally meaningful to its author, consumer, compiler,
editor and external representations.

Today's private-record/public-alias pattern provides useful protected storage,
but it needs two names, lacks generic aliases, and behaves differently for
private variants. Individual record members have no visibility setting. The
planned native bridge also conflates storage choices with semantic properties:
its opaque rows exclude ordering, while civil dates need an order and temporary
directories a resource obligation the bridge cannot describe.

Independent library patches would make those inconsistencies part of the
language. The common model must determine what every implementation preserves.

## Design criteria

A type declaration should be the canonical description of a concept in the
program. The criteria are:

1. A concept has one nominal identity and one checked account of its meaning.
2. Ordinary authors can protect construction and representation using Rava.
3. Declared guarantees have an enforcement mechanism and useful failure evidence.
4. Additional policy is explicit: disclosure, encoding, persistence and authority
   each belong to their actual owner.
5. Existing narrative calls, rules, outcomes and composition remain the common
   vocabulary. Every new mechanism must solve an identified gap.
6. Compilation, generation and runtime inspection have separate, documented costs.

## Model decisions

**C1. Extend the existing checked type model.** Type identity, members,
construction permissions, rule references, comparison, ownership and transfer
facts feed compiler checking, core verification, tools and native admission.
Documentation supplies explanation; it cannot change these semantic facts.
“Concept” names the programmer's meaning, without introducing another declaration
kind beside `type`.

**C2. Keep explicit exports and ordinary type-only modules.** Public declarations,
qualified imports and package ownership remain. A module may contain only types;
using a type does not require a dummy value, a special package category or automatic
export. Aliases stay transparent. A new nominal declaration creates a new identity.

**C3. Add directly declared closed records and variants.** The spelling is
`public closed type Email has ...`. Consumers can name and pass Email;
only its defining module can construct or inspect its representation. This works
with ordinary generic and recursive types. A separate `private` record-member
modifier permits selected hidden fields in otherwise ordinary records. Existing
record defaults remain unchanged. The contract distinguishes these two choices.

**C4. Establish invariants through existing rules and evidence.** A protected
field of `Validated of T by rule` makes successful validation a construction
requirement, including for the owner. Fallible raw-input factories return Outcome
and preserve typed failure; a factory receiving matching evidence can reuse it.
This reuses Rava's current checked-evidence
semantics. A factory returning an unchecked String wrapper promises only what its
implementation establishes. Email syntax, deliverability and verified ownership
are different guarantees.

**C5. Publish meaningful comparison; infer safety restrictions.** New closed
types have no implicit equality or order. Their owner may select a pure equality
key or ordered key; one ordered key determines both equality and order. Ordinary
records retain structural equality. Hidden Cells and exclusive resources retain
their task and ownership restrictions through every wrapper. A source modifier
cannot grant transfer permission or manufacture native storage or host authority.

**C6. Preserve explicit resource settlement.** TemporaryDirectory remains owned.
Reading its path borrows it; finishing consumes it on both success and failure.
Its outcome reports whether removal completed and any residual external state.
Normal exits account for ownership. Cancellation, host failure and interrupted
cleanup keep their separate runtime contracts. CivilDate retains chronological
ordering using a numeric day key, independently of its stored text or native form.

**C7. Derive from declarations plus named representation policy.** Reuse field
types, identity and declared evidence. The author chooses disclosed members,
external names, numeric mappings, absence rules, tags and validation entry points.
Generated codecs use the existing ValueCodec contract. An Account public response
can be an encode-only projection; omitted private state cannot be invented to
decode that response back into an Account. Arbitrary Rava rules remain executable
validation where a target schema cannot express them.

**C8. Make runtime knowledge explicit.** Compiler/tool metadata is the default
source of facts. Generated codecs, schemas and documentation do not require runtime
reflection. A later explicit descriptor request may retain a bounded public type
description; it confers no access to values, casts, construction or invocation.
Private layouts remain available to the authorized compiler without becoming a
public runtime reflection surface. Detailed descriptor and generator APIs are
named follow-on design work under this model.

## Shape and alternatives

The checked shape and defaults are specified by
[Design 81](81-source-concepts-and-shared-contracts.md)'s source and shared
contracts.

The existing alias pattern remains useful. A direct closed declaration is the
recommended addition because it gives generic records and variants the same
boundary and keeps the public concept's name as its nominal identity. General
classes, inheritance, interfaces and dynamic invocation add separate obligations
without being necessary to close these gaps. Ordinary functions and composition
remain the behavior model.

## Consequences and boundaries

This design settles the semantic direction. The source grammar, comparison
declaration spelling, generated-artifact policy/API, descriptor API and versioned
compiler/core/bridge/tool schemas each need their exact contract before
implementation; Design 81 supplies the first of them. The order is source
identity/construction/member visibility and evidence composition first, with
shared ownership/bridge conformance, then explicit generation and then optional
runtime descriptors.

## Tests

Tests check construction, access, rule evidence, aliases, comparison, ownership,
generic recursion, representation policy, metadata privacy and exact source
locations, on the compiler, reference/native execution, CLI/LSP/docs, offline
packages and both supported platforms.
