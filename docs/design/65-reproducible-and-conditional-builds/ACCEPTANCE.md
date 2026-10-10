# Design 65 tests

Part of [Design 65](../65-reproducible-and-conditional-builds.md): the cases its
implementation covers. Rows about `fetch`, `vendor` and `update` apply when those
commands exist.

| ID | Obligation and required result |
| --- | --- |
| B01 | Absent build table retains existing semantics; present table requires explicit configuration, rejects unknown/duplicate rows/features and admits empty feature sets. |
| B02 | Every conditional domain has exactly one source per declared row; missing, repeated, undeclared rows or unmapped domains fail at original manifest spans. |
| B03 | Parse/check all alternatives, including unused ones; one invalid branch fails source validation; per-row imports remain acyclic. |
| B04 | Common public signature/layout/effect/narrative/rule contracts and every private nominal layout agree. Show both original declarations on mismatch. Ordinary private helper bodies may vary. |
| B05 | Source/type checking on another target is distinguished from native availability/qualification. No tool execution during source checking or resolution. |
| B06 | Configuration is preselection data, exact profile/catalog/tool identity; candidate support cannot be inferred from a version banner or future effect names. |
| B07 | Every alternate/native input participates in source identity before selection; changing an unused alternative changes the instance. Selecting another target/feature alone preserves nominal owner and changes build identity. |
| B08 | Same bytes after relocation produce identical content/configuration keys; retain each original physical URI and never format an equivalent copy. |
| B09 | Configuration → instance → binding/plan → descriptor → admission → output forms an acyclic derivation. Recipe/build_plan contains no future descriptor/admission/output self-reference. |
| B10 | v1/v2 retain their previous byte shapes; explicit v3 migration preserves pins/Standard identity. Unknown versions and lossy downgrade refuse before writes. |
| B11 | v3 source/graph/instance/configuration digests are recomputed; stale/mismatched/missing locks refuse. Updates change only62's explicit IDs/previous forward closure. |
| B12 | Offline commands make no network requests or implicit tool installation; missing inputs are not dependency conflicts. Fetch verifies/mutates only caches and cannot run scripts or rewrite a lock. With an existing pin and missing newer payload, explicit fetch --package selects/materializes the same scoped update graph; subsequent offline update succeeds. Retain-fetch preserves pins, and update selectors without a previous graph refuse. |
| B13 | Mirror/vendor/cache bytes require exact digest plus admitted origin; same-spelled sources cannot substitute ownership. Latest verified blocks defeat stale available records; exact yanks preserve62 behavior. |
| B14 | No-follow materialization rejects path traversal, symlinks, hardlinks, case aliases, devices, undeclared files and changed-open-source races; all paths/counts/bytes bounded before extraction. |
| B15 | Killed lock/cache writers lose advisory ownership; old lock survives prepublication failures. Postrename sync failure reports published=true/uncertain durability without unsafe retry. |
| B16 | A package, source import, runtime grant or cache hit cannot itself start native build execution. A matching current admission (or the recorded campaign in qualification mode) precedes subprocess creation. |
| B17 | Cargo target/build/proc-macro source, feature, role, lock/vendor/tool closure is complete and offline; no user Cargo config/wrapper/ambient environment is consulted. Undeclared hook/link input refuses. |
| B18 | Host execution profile is disclosed as trusted invoker authority; hosts requiring hard isolation refuse. Qualification never claims clean environment is a sandbox. |
| B19 | Budgets, timeout/cancel/child failures settle owned processes and discard outputs; detached work blocks qualification; hard-limit support is checked against host policy. |
| B20 | Output exact paths/regular identity/target/ABI/guard/symbols/length verified. Ordinary and qualification modes have disjoint guards/cache/publication rules. A first candidate creates QualificationInputs without a future admission, builds under its recorded campaign, receives review and admission, then creates an ordinary lock and newly built ordinary outputs. Every ordinary consumer rejects qualification-only input records/products, including renamed files or altered mode strings. |
| B21 | New native admission freshness/policy is checked on output cache hits; suspended/expired input is not revived by old evidence. Frozen direct-launch semantics remain61. |
| B22 | Generated .rava files exist before snapshot, remain explicit inputs and original diagnostic sources. Native build intermediates cannot inject new Rava declarations. |
| B23 | Secret values or hashes never enter build inputs, keys, logs or lock data. Secret-bearing recipes refuse under this version. |
| B24 | Two clean different-path builds compare actual output bytes before byte-identical qualification. An unqualified build remains usable only under its explicit input/host contract. |
| B25 | Native/reference products share exact configuration and descriptor table; tool/runtime/Standard mismatches refuse before linking/execution. A Standard import occurring only in an unselected alternative still requires explicit admission and participates in the preselection Standard union. Missing admission fails without implicit union expansion. Standard payloads remain unread only when the entire all-alternative checking union is empty. |
| B26 | Source diagnostics retain original bytes; non-source failures show safe identities, stages and concrete next action. Private endpoint/environment/raw subprocess values stay out of ordinary diagnostics. |
| B27 | LSP local previews preserve live overlay diagnostics with pinned dependency/configuration inputs, distinct snapshot identity and original bytes; they cannot publish locked evidence or native outputs. Immutable published/Standard/native overlays remain untrusted/refused. |

Integration gates run these cases at package/compiler/CLI level, plus
native/reference, existing local package/Standard compatibility, both qualified
platforms and deliberate crash/corruption fixtures. the registry design publication must supply
the authenticated source/index/observation inputs before online fetch is usable.
