# Complete Rava programs

These seven programs exercise the supported 0.1 language and the M07 tools.

| Program | What it does |
| --- | --- |
| `tree-walk.rava` | Walks a recursive tree and accumulates ordered leaves, count and total. |
| `exact-finance.rava` | Calculates an invoice with exact decimal/rational arithmetic and records explicit payment rounding. |
| `tiny-parser.rava` | Lexes a `Character` list, parses integer expressions with precedence and parentheses, evaluates a tree and rejects malformed input. |
| `collection-report.rava` | Groups sales, totals amounts, resolves repeated dictionary keys and orders dictionary/set output. |
| `team-validation.rava` | Validates distinct administrators through nouns, members and rules, retaining checked values and failure explanations. |
| `file-transform.rava` | Reads and decodes a file, transforms its text, saves it, replaces it against its content hash and returns both write receipts. |
| `meeting-delivery.rava` | Decodes audio, transcribes, summarizes, prepares a document, persists it and delivers mail, retaining completed stages on failure. |

Run any of the first five with `rava run examples/complete/NAME.rava`. Use
`rava explain FILE`, `rava check FILE` and `rava format FILE --check` on all seven.

For file transformation, create `examples/complete/data/input.txt`, then run:

```sh
rava run --manifest examples/complete/file-transform.toml \
  --grant input=reader --grant output=writer
```

The destination is `data/output.txt`. An existing destination produces a typed
write failure. Successful output starts with `Processed: ` and ends with
`Verified`; both durable receipts remain available to the caller.

Meeting delivery runs in qualification with the existing deterministic local
service peers. Its native executable is relocated and receives explicit checked
capabilities through the fixture host. The four scenarios are successful delivery,
partial transcription, an existing destination and mail rate limitation. Each runs
on the native and reference engines and checks retained data, files and requests.

Run the maintained qualification after an offline workspace build:

```sh
python3 -B tools/complete_programs.py --workspace . \
  --report target/qualification/m07-complete-programs.json
```

This command also runs inside `cargo xtask verify`. Its 93 checks cover syntax and
checking, human/JSON explanation, original-byte fact locations, formatting and
idempotence, native builds, reference behavior, source/executable relocation and
file/service effects. No external account is used by the qualification peers.
