# Rava 0.1 · Conformance and testing

This document turns the contracts in `SPECIFICATION.md`, `grammar.lark`, and `LIBRARY.md` into implementation checks.

## Verification stages

**Syntax checks** use the generated LALR parser and lexical validator. They cover source structure, indentation, names, literals, and grammar-level acceptance. Native JSON, HTML, Markdown, JSX, and interpolation contents continue into their format-specific compiler stages.

**Semantic reference checks** run `tools/semantic_model.py` and `tools/test_semantics.py`. They cover selected contracts such as outcome values, control transfers, quantifier boundaries, joins, extraction, and collection cardinality.

**Source semantic checks** use `conformance/static-negative/`. Each case has an expected diagnostic and governing rule ID in `static-expectations.json`. These cases provide the test suite for the Rava type, effect, control, and resource checker.

**Runtime and integration checks** run complete Rava programs through the compiler, resource runtime, format compilers, service adapters, and selected backend. They cover capability enforcement, persistence behaviour, provider responses, execution, and performance.

## Frontend behaviour

The frontend rejects missing returns, unreachable statements, invalid call labels, unbound or stale subjects, incompatible branch types, incomplete or shadowed matches, invalid Option/Outcome use, mismatched propagation reasons, illegal exits, unconsumed results, effect violations, missing resource authority, invalid affine-handle use, ambiguous narrative vocabulary, unsupported native holes, and unsupported language facilities.

Successful elaboration preserves the distinctions defined by the language. The executable team rule expands through its declared selector and counting policy. Multi-word and escaped names resolve to the same binding. Type and constructor qualification remain distinct from field projection. Explicit generics stay explicit, and source spans and control targets remain available to the explanation view.

`examples/modules-example.toml` defines the cross-module example pair. The other example files are separate compilation units with independent local declarations.

## Differential execution tests

For features covered by both the frontend and a normalized core evaluator, run the same program through both paths and compare values, outcome shapes, terminating control paths, and observable effect traces.

Collection tests compare narrative queries with their reference operations on generated finite data. Counts and percentages use exact arithmetic. Lists preserve order. Group keys follow first appearance. Joins preserve multiplicity. First-element extraction returns an Option, while first-N selection returns a List.

Control-flow tests cover nested matches, loops, pipelines, repeats, and function exits. They verify each transfer destination and the value delivered to the next consumer. Concurrency tests record admission, callback completion, cancellation acknowledgement, and external commitment as separate events.

## Resource and integration tests

Capability tests cover denied grants, symlink escapes, redirected endpoints, credential isolation, unavailable guarantees, and permission revocation.

File tests cover create-only collisions, content-hash conflicts, interruptions, partial writes, and each supported persistence level.

Service tests cover malformed responses, unavailable features, partial transcripts, missing confidence data, delayed commitment, explicit fallback, and preservation of useful results when persistence fails.

Native-format tests cover hostile text holes, duplicate JSON keys, exact numbers with non-terminating decimal forms, invalid Unicode, unsafe URL schemes, nested templates, interpolation-looking strings, active markup, component effects, malformed structures, and raw HTML in Markdown.

## Revision gates

A grammar change rebuilds the generated parser and updates the build hashes. Resolved ambiguities receive a positive or negative fixture. Changes to observable semantics update the decision ledger, affected source cases, and the reference-model checks that cover the rule. Verification reports identify the implementation stage exercised by each result.
