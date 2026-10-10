# Design 109 — macOS qualification pipeline

## Status

Implemented in `tools/qualify_macos.py`. A first run of every step took 39 minutes; the same
command again took 81 seconds, reusing native, review, read-back and the CLI campaign in place. It
builds on [Design 107](107-incremental-gate.md)'s incremental gate and its native-step reuse.

## The problem

After the gate, macOS qualification runs seven more steps: native release and profiles, pack
review, the 14 controlled cases, catalog publication, the shared Rust read-back, the public CLI
campaign and the scenario joins. Kept outside the repository, that chain was rebuilt by hand for
each run, pinned to one commit, every fix had to be re-applied to new copies, nothing was reused
between runs, and the gate-log binder accepted only `cargo xtask verify` as the gate command.

## Decisions

1. **One tracked tool runs the whole macOS qualification.** `tools/qualify_macos.py` runs the gate
   (`qualify_stdlib.py`), then the steps in order, and writes `QUALIFICATION.json`.
2. **The step programs live in the repository** as `tools/macos_qualification/`: `produce.py` (the
   macOS producer, reading the commit from the source manifest), `prepare_review.py`,
   `pending_cases.py`, `publish.py`, `readback_build.py` with `catalog_readback.rs`,
   `public_cli.py`, `adapters.py` and `bind_gate_logs.py`. The source manifest covers them, so they
   need no hash pins of their own.
3. **Every step after the gate goes through `gate_native.run_or_reuse`.** A step whose key matches
   a finished earlier step returns that step's folder unchanged. Keys:
   - native: source inputs and commit, key environment, plan, tool, SDK, clang resource and
     shared-cache identity;
   - review, controlled cases and publication, as one step: the native execution receipt's
     SHA-256, the review rows and the step programs;
   - read-back: the publication catalog digest, the reader source and the toolchain;
   - public CLI and adapter campaigns: the extracted compiler's SHA-256, the host selection's
     SHA-256, the runner and the key environment;
   - scenario joins: the gate `run.json` SHA-256 and the inventories. They always run; they take
     seconds.
4. **The binder accepts the incremental gate.** A `run.json` passes with either command, and for
   `tools/gate.py` it also requires `stages.status == "passed"`.
5. **Review identities are inputs.** `--coordinator` and `--reviewer` name the identities written
   into the review rows; both default to `ravalang`, one identity may hold both, and an empty one
   is refused.
6. **`QUALIFICATION.json` names every step's folder, receipt and SHA-256, whether it ran or was
   reused, and its wall time.** Completion records are written from it, outside this tool.
7. **`--full` reruns every step** and ignores stored results, like the gate.
8. **Steps run under the environment their keys record.** The pipeline passes its own environment,
   which adds `SDKROOT`, `RAVA_CLANG` and `RAVA_TREE_SITTER` from the machine plan, to every step.
9. **A native attempt is reused only for its own commit.** The review step requires `HEAD` and
   every source file to match the attempt's manifest, so the native key includes the commit.
10. **The two campaigns run at the same time.** The public CLI campaign and the adapter campaign
    each read the review step's publication and the host selection, and neither reads the other's
    output. They start together after the read-back, each with its own key, folder and receipt.
    Each runs to its end, so a passed campaign is stored for reuse even when the other fails; the
    run then fails and names every failed campaign.

## The shape

```text
python3 tools/qualify_macos.py --plan <machine plan.json> --output <folder> \
    [--coordinator <id>] [--reviewer <id>] [--inventory <scenario inventory> ...] [--full]

<folder>/gate-NN/              qualify_stdlib.py report folder
<folder>/QUALIFICATION.json    {"schema":"rava.macos-qualification","version":1,"source_commit":…,
                                "steps":[{"name":"native","status":"ran|reused","folder":…,
                                          "receipt":{"path":…,"sha256":…},"key":…,"seconds":…}, …]}
```

New step folders live under `<folder>/`; a reused step points to its original folder wherever it
is.

## Deliberately not in this design

- Linux qualification, which keeps its container path.
- Writing completion records and committing them.
- Changing what any step checks.

## Tests

- With fake step programs, a first run runs every step and a second run reuses every step after
  the gate (3).
- A changed native receipt reruns review, cases and publication; read-back reruns only if the
  catalog digest changes, and the campaigns only if the extracted compiler or the host selection
  changes (3).
- The binder accepts a `run.json` from `tools/gate.py` with passed stages and refuses one with
  failed stages (4).
- One identity holds both review roles, and a missing identity is refused before any step runs (5).
- `QUALIFICATION.json` lists each step's folder, receipt hash and ran/reused status (6).
- A fresh run gets the environment its key describes (8), and a native attempt is reused only for
  its own commit (9).
- The two campaigns run at the same time, and a failed campaign lets the other finish and be
  stored (10).
