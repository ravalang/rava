# Design 128 — The gate checks what would be published

**Status:** Implemented. Rava's public repository is a subset of a larger working source; this
design makes the gate check, on every run, that the subset stays publishable. It builds on
[Design 107](107-incremental-gate.md) (stages, keys and reuse) and
[Design 109](109-macos-qualification-pipeline.md) (qualification runs the gate first).

## The problem

The rules for the published tree were checked only by a separate command that nobody was obliged
to run. When eleven bundled modules were added whose sources and specification cited design
notes with no published version, the gate passed and the problem was found by hand afterwards.
The same gap could let any private reference reach a published file. A published tree also had
no check of its own that its design citations and links resolve, and a scan of a folder that did
not exist passed, because no files means no findings.

## Decisions

1. **The gate has one stage, `export-check`, which checks what would be published.** Every gate
   run, and so every qualification, checks it.
2. **In the working source the stage runs the full publication check over a fresh export**
   (`publication/check_private.py --fresh-export`): it exports the published subset into a new
   temporary folder, scans every file for anything that must not be published, including design
   citations and links, and removes the folder.
3. **In a published tree the stage checks citations and links** with
   `tools/published_citations.py`: every design a tracked file cites must have its note in
   `docs/design/`, and every relative markdown link must name a file inside the tree.
4. **One rule, one implementation.** The citation pattern and the link rule live in
   `tools/published_citations.py`; the export uses the same functions.
5. **Absence is failure.** A scan of a missing or empty folder fails, and in a tree without
   `docs/design/` every citation fails.
6. **The stage's key covers every tracked file**, notes and markdown included, so any change
   reruns it and an unchanged tree reuses its result.

## Cost

A fresh export and scan take about 27 seconds on an Apple M3 for about 2,100 files (38 MB). The
stage reruns when any tracked file changed.

## Deliberately not in this design

- Scanning release binaries in the gate: the gate builds no release archive; the release
  procedure scans it.
- Checking commit messages: that stays part of publishing.

## Tests

1. A file citing a design without a published note fails the stage, in the working source and in
   a published tree (1–3).
2. A citation of a published design, and a link to its note, pass; a link that leaves the tree
   or names a missing file fails (3).
3. A scan of a missing folder, of an empty folder and of a tree without `docs/design/` that cites
   a design each fails (5).
4. The export and `tools/published_citations.py` use the same rule functions (4).
5. The stage's key includes notes and markdown files (6).
6. With the working source's publication check present the stage runs it; without it the stage
   runs the published-tree check (2, 3).
