# Rava performance

Rava measures compiler and runtime performance as separate phases so every number has a clear meaning. The maintained benchmark corpus covers startup, tail recursion, managed records, trees, exact finance, a character-list parser, collection reporting, and narrative validation.

## What is measured

Parsing, checking and lowering, IR emission, native build, and executable runtime are measured independently. Native build includes reading source, compilation, Clang, and linking. Runtime starts an already-built executable in a fresh process and includes initialization and result rendering.

Each compiler phase uses warm-up work before recorded samples. Short phases run calibrated batches. Process memory comes from the host operating system, while the reference engine separately records logical heap and live-value information.

The benchmark requires native and reference outputs to agree with the maintained expected results. A failed process, unexpected output, missing metric, timeout, changed source, or changed artifact fails the run.

## Reference measurements

The following measurements are medians in milliseconds from the release-candidate benchmark environment. They are useful for understanding the relative cost of compiler phases and representative programs. They are not a promise about unrelated hardware.

| macOS arm64 program | Parse | Check/lower | Emit | Native build | Execute |
| --- | ---: | ---: | ---: | ---: | ---: |
| answer | 0.0028 | 0.0754 | 0.0017 | 135.256 | 6.339 |
| tail-sum | 0.0094 | 0.1084 | 0.0061 | 142.555 | 68.015 |
| record-counter | 0.0143 | 0.1653 | 0.0110 | 132.952 | 17.404 |
| tree-walk | 0.0376 | 0.5493 | 0.0385 | 135.762 | 7.754 |
| exact-finance | 0.0264 | 0.4972 | 0.1094 | 162.151 | 7.535 |
| tiny-parser | 0.1539 | 3.7544 | 0.1809 | 156.252 | 16.484 |
| collection-report | 0.0577 | 1.3011 | 0.4486 | 277.981 | 8.651 |
| team-validation | 0.0488 | 2.8165 | 0.3249 | 257.551 | 9.377 |

| Linux arm64 program | Parse | Check/lower | Emit | Native build | Execute |
| --- | ---: | ---: | ---: | ---: | ---: |
| answer | 0.0022 | 0.0608 | 0.0015 | 1695.083 | 4.273 |
| tail-sum | 0.0083 | 0.1459 | 0.0060 | 1676.487 | 64.925 |
| record-counter | 0.0328 | 0.1734 | 0.0138 | 4289.129 | 14.937 |
| tree-walk | 0.0428 | 0.8486 | 0.0532 | 1798.228 | 4.259 |
| exact-finance | 0.0300 | 0.5096 | 0.0974 | 2428.182 | 5.489 |
| tiny-parser | 0.1761 | 3.8531 | 0.1643 | 2089.116 | 4.397 |
| collection-report | 0.0409 | 1.0772 | 0.2518 | 1744.836 | 8.376 |
| team-validation | 0.0561 | 1.2953 | 0.2366 | 1714.544 | 5.276 |

The Linux native-build column includes the filesystem characteristics of that benchmark environment, so comparisons should be made within one platform and one controlled campaign.

## Current runtime optimization

Rava keeps generated native code at Clang `-O0` for this release. An immutable `Int`, `Number`, or `String` can be retained directly in the pending root set, avoiding an unnecessary temporary graph traversal for scalar values. Aggregate values and mutable programs keep the full traversal. Exact values, evaluation order, capability validation, and logical budgets remain unchanged.

A 100,000-step tail-recursive sum improved by **19.87% on macOS arm64** and **19.66% on Linux arm64** in paired measurements. The other maintained programs stayed within the regression limits used for the release-candidate campaign.

Performance work is evaluated against semantic conformance first. An optimization is accepted only when values, ordering, termination behavior, resource rules, and observable effects remain unchanged.
