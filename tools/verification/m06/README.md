# M06 integrated campaign

`campaign.json` fixes 28 stages and their expected populations. `tools/m06_campaign.py` executes those stages against one source manifest and one compiler/runtime pair. The historical campaigns retain their published seeds and source generators. The M05 campaign selects its recorded M06 semantic expectations explicitly.

`tools/qualify_m06.py` runs the repository, task and service gate before freezing the pair and starting this campaign. The same driver runs in the cached Linux Docker image through `tools/docker_service_qualification.py --driver tools/qualify_m06.py`. Results live in the chosen report directory, separate from the source tree.

Completed stages can be resumed only with identical source, plan, artifacts, commands and retained evidence. Each new or corrected campaign uses a separate directory. Successful generated executables are released by their owning case harness; fixture sources and process records are retained.

The portable format suites under `tools/verification/media` come from the earlier JSON, Text and markup qualification fixtures. Portable copies use checked-in fixtures and the current markup guide. The `documented.py` runner checks the functional, narrative, native, module and resource examples against their established outputs.

The complete recording batch is `examples/workflows/concurrent-recordings.rava`. Its canonical report function is checked verbatim in the Rust test. Three task-service tests exercise durable success, an individual save collision and a transcription refusal, through native and reference execution with controlled local service peers.
