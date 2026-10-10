# Test matrix and delivery boundary

**Status:** The cases [Design 81](../81-source-concepts-and-shared-contracts.md)'s
implementation covers.

| ID | Decision | Required evidence |
| --- | --- | --- |
| S01 | Contextual grammar | Parse/format/Tree-sitter agreement for closed records/variants, inline/standalone/grouped clauses, comments, quoted functions and forward references; old identifiers `private`, `closed`, `supports` retain meaning. Formatter preserves placement; all three forms produce the same contract. |
| S02 | Grammar limits/recovery | Duplicate/misplaced modifiers, fields after inline clause, private case, empty grouped block, unsupported ordinary-type clause and missing text produce original-byte diagnostics. Duplicate associations across any placements report both sites; Unicode/CRLF and budget boundaries stay valid. |
| S03 | Access everywhere | Multi-module generic/recursive examples cover construction, constructor aliases, patterns, projection, possessive, extraction and query paths for owner/consumer. Same package/name confers no access. |
| S04 | Evidence | Owner raw input cannot fill Validated field; matching evidence reuse works; different rule/subject cannot substitute. Existing pure factories/codecs still compose. |
| S05 | Generic selection | Alpha-renaming/permutation/phantom parameters pass; extra/repeated/compound/concrete Self arguments fail. External `for Box` targets the generic declaration with the same key bijection, while applied targets reject even through aliases. Conditional support never restricts ordinary construction. |
| S06 | Capability cycles | Direct/mutual/wrapper-selected cycles fail with chain evidence, including a traversal beginning at the ordinary wrapper and a cycle caused only by a key's explicit generic bound; ordinary recursive equality and Box<Box<Int>> work; expanding substitution stops at existing limits. |
| S07 | Diagnostics/DX | Intent-first numbered/color-aware frames, accurate insertion spans, external target/key navigation and rename, type-associated outline and privacy-filtered completion/hover. No hidden-case help or invented factory arguments. |
| B01 | Shared provenance | Wrong source owner, source digest, declaration span/kind, substituted owner or missing source/type fact fails core verification. Source lowering preserves owner. |
| B02 | Helper integrity | Mutated recipe, extra access, changed body/duplicate policy, erased selected plan, wrong generic key result/effect, raw structural bypass and mismatched ABI reject. |
| B03 | Comparison order | Left key then right once; original operands once. Same-handle comparison still invokes keys. Left faults/divergence prevent right. Nested records/Lists/Options/Outcomes and every comparison-dependent collection use the selection. |
| B04 | Collection semantics | Keys with equal meaning/different hidden storage give correct Set/Dictionary behavior, replacement/duplicate outcomes, grouping, uniqueness, joins and stable ascending/descending order. Query projections run once per row. |
| B05 | Resource/transfer | Hidden affine/Cell state through records, variants, aliases and generics retains restrictions; safe immutable concepts transfer; closure transfer uses actual captures; no new native resource is admitted. A generic key ignoring its member accepts immutable no-equality data, rejects Cell/Stream/Function members, and exports the corresponding comparison_safe prerequisite. |
| B06 | Roots and bounds | Force collection during the right key and nested calls; left key/operands survive. Long loops, recursion, heap/work/step limits, cancellation and faults release temporary roots/regions. Nested helper cannot reset work allowance. |
| B07 | Engine parity | Identical result, typed failure, fault and source explanation in reference/native for complete concept/collection programs; inspect generated core for actual key call order and checked helper origin. |
| B08 | Tool formats/privacy | Schema3 project-v1 round-trip; resolved-v2 unsupported rejection; old-format rejection for unrepresentable facts; alias-to-private target contract retained. Partial layout never suggests public construction; no hidden type rows/counts/key identities. |
| B09 | Caches/locks | Closedness, private field, key selection/signature/body changes tested cold/warm; new interface hash invalidates dependents as specified. Public member/contract projection can stay unchanged across hidden-layout changes while input/snapshot/export digests change. Stale locks require explicit refresh. |
| B10 | Delivery/migration | Legacy private-variant alias rejection with public-factory migration; complete paired compiler/runtime/LSP/editor release, pure program link guard, old-runtime mismatch rejection and extracted offline release checks. |

Use existing limits as test inputs; retain boundary failures. Performance checks
measure generated helper count/IR growth, comparison-free regressions, stable sort
and worst-case uniqueness. The design introduces no new performance threshold;
an execution card fixes measurable regression bounds before implementation, using
the baseline measurements and unchanged existing scaling gate.

The final unit runs `cargo xtask verify`, including editor/Tree-sitter/WASI,
specification and native/reference/package checks. Qualify macOS arm64 and Linux
arm64 and an extracted release. Required input hashes, source revision, retained
logs and final artifacts accompany the completion record. Reviews cover public
Rava examples, shared invariants and neighboring libraries before integration.

No syntax, metadata flag or passing isolated test alone marks the unit delivered.
Its completion boundary is S01–B10 plus the existing full platform/release gates.
Time/Files native additions, representation generation and public runtime
descriptions retain their own readiness and qualification records.
