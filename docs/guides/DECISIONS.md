# Decisions from text and images

`Rava.Decisions` asks a model questions about text, images and JSON and returns typed answers
with their probabilities. A program decides what to do with them: Rava never picks a threshold
for it.

```rava
domain Photos
import Rava.Decisions as Decisions

def subject(of image of Decisions.Image, using grant of ProviderGrant)
    ret Outcome of Decisions.Decisions because Decisions.DecisionIssue
    requires [Network] =
  let question be Decisions.Question.Choice with Decisions.ChoiceQuestion {
    name: "subject",
    ask: "What is the main subject of the photo?",
    choices: [
      Decisions.Choice { value: "vehicle", meaning: "A car, van, bus or truck" },
      Decisions.Choice { value: "animal", meaning: "An animal" },
      Decisions.Choice { value: "other", meaning: "Anything else" }
    ],
    image: absent
  }
  return call Decisions.decide(
    questions: [question],
    from: [Decisions.Evidence.Picture with image],
    using: grant
  )
```

## Questions

- `Predicate` asks whether a statement is true; its answer is a `probability` from 0 to 1.
- `Choice` picks one of the values you name, each with its meaning; its answer is the `choice`,
  a probability for each value and a `confidence`.
- `Score` places the evidence on 2 to 10 ordered levels; its answer is a `score` that can fall
  between levels, a probability for each level and a `confidence`.

Each question has a unique `name`, which its answer keeps, and may carry its own `image`. One call
asks up to 400 questions. Rava checks them before sending anything: a question without a name, a
name used twice, a choice question with fewer than two choices or a score question outside 2 to 10
levels is `imperfect with DecisionIssue.InvalidQuestion` naming it.

A question the model declines comes back as a `Declined` answer; the rest of the call still
succeeds. `probability of`, `choice of` and `score of` read an answer by its question's name:

```rava
import Rava.Decisions as Decisions

def chosen subject(from decided of Decisions.Decisions) ret String =
  return (call Decisions.choice of(name: "subject", in: decided.answers))? otherwise "unknown"
```

## Evidence and images

The evidence is a list of `Words` (a Text), `Picture` (an Image) and `Data` (a Json), sent in
order. `decode image` checks that bytes are a PNG, JPEG, GIF or WebP image, including every encoded frame, and
reads its size; an image is sent with the request, and no address is fetched on the program's
behalf.

## Choosing the question

A yes-or-no question can be confidently wrong. Measured on 24 October 2026, a bicycle photo got
probability 1.0 for "a car, van or other motor vehicle", while a choice question on the same photo
answered "bicycle". Ask a choice question when the answer is one of several kinds, combine two
questions when an action depends on the answer, and check your threshold against examples you have
labelled.

## The grant

A provider grant with the operation `decide` and an adapter that decides:

```toml
[grants.decisions]
kind = "provider"
operations = ["decide"]
endpoints = ["https://api.openai.com"]
credential_env = "DECISIONS_KEY"
maximum_bytes = 24000000
timeout_nanoseconds = 60000000000

[adapters.decide]
implementation = "openai-decisions"
version = "1.0.0"
grant = "decisions"
[adapters.decide.config]
model = "gpt-6-luna"
```

The key stays in the host. `QuotaExhausted` means the account has no credit left, `RateLimited`
carries the provider's retry advice, and `InvalidResponse` means the reply did not answer the
questions asked.

Image validation shares the original immutable Bytes. It has four host controls:

| Setting | Default |
| --- | ---: |
| `RAVA_MAX_IMAGE_ENCODED_BYTES` | 20 MiB |
| `RAVA_MAX_IMAGE_WORKING_BYTES` | 64 MiB |
| `RAVA_MAX_IMAGE_PIXELS` | 32,000,000 canvas pixels across frames or JPEG scans |
| `RAVA_MAX_IMAGE_FRAMES` | 256 |

A resource excess returns `TooLarge`. Hosts can raise these positive limits for larger images;
the runtime's remaining heap allowance also applies. Encoded size alone does not determine
memory use: dimensions, animation and JPEG scan structure affect admission. Programs can
handle `TooLarge` by selecting a smaller input or asking their host for an appropriate budget.
Decisions also enforces aggregate service request and scratch limits as it writes each image
occurrence into the request.
