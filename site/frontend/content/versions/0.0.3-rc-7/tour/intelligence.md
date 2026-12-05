# Answers from a model

You will learn how to:

- read a model's answer as a value with a confidence, and not as a fact;
- decide in your own code what each kind of answer allows;
- keep a declined answer apart from a "no";
- test those decisions without calling a model.

The café now gets messages from customers, and a model reads each one and suggests which department should answer it. The model only suggests, and your program decides whether that suggestion is good enough to act on.

## Deciding what an answer allows

`Rava.Decisions` gives back each answer as a value of type `Decisions.Answer`. The program below builds three answers by hand, in the same shape a model's reply arrives in, and routes each one.

```program
in: tour-12
show: route.rava lines 1-42
run: rava run route.rava
answer: route.run.txt
```

The first answer is sure enough and goes to billing. The second is only 55% sure, and the third is a model that declined to answer, so both go to a person for review, each with its reason.

## Reading it

- `Decisions.Answer` is either `Probability`, `Chosen`, `Scored` or `Declined`, one for each kind of question a model can be asked and one for no answer at all.
- `Chosen with chosen` gives you a `ChoiceAnswer`, which holds the choice, the probability of every choice and a `confidence`.
- The bar of 0.8 belongs to your program and not to the model, so the policy for acting on a guess is written down and easy to change.
- `Declined with _` is a model that would not answer, and it goes to review with a reason of its own, because no answer is not the same as a wrong one.
- `is anything` sends every other kind of answer to review, so a question that comes back in a shape the program did not expect never turns into an action.
- `chosen` builds an answer by hand, which is how you try the routing without a model.

## Tests that need no model

Because the answers are ordinary values, the tests at the end of the file check the routing exactly at the bar, just below it and for a declined answer:

```program
in: tour-12
show: route.rava lines 44-63
run: rava test route.rava
answer: route.test.txt
```

## Asking a model

`Decisions.decide` sends the questions and the evidence to a model through a provider grant, and gives back the answers. The program below asks one question with two choices about one message. It lives in a project, because the model and the key are set up in the project's manifest, `rava.toml`.

```program
in: tour-12/triage
show: triage.rava lines 21-45
show: rava.toml
run: rava run --manifest rava.toml --grant using=decisions
answer: run.txt
```

No key has been given, so `decide` answers `MissingCredential` and nothing is sent to the provider.

## Reading it

- `Decisions.Question.Choice with Decisions.ChoiceQuestion { ... }` asks the model to pick one of the listed values, and each choice carries a meaning in plain words.
- `Decisions.Evidence.Words with message` is the text the model reads, and `text"..."` makes a `Text` value.
- `main(using provider of ProviderGrant)` receives the right to call the provider as an argument, and `requires [Network]` says that it sends something over the network, through that grant and no other way.
- `decide` can fail before any answer arrives, for example when the key is missing or the provider is busy, and `?` passes that failure on as a `DecisionIssue`, which is a different thing from a declined answer.
- `result.answers` holds the model's answers, and the first one goes through the same `route` that the tests check.

## Setting up the model

Three parts of `rava.toml` make the call possible:

- `[grants.decisions]` is the provider grant. It allows only the operation `decide`, it may reach only the address in `endpoints`, `credential_env` names the environment variable that holds the key, and `maximum_bytes` and `timeout_nanoseconds` limit the size and the length of each call.
- `[adapters.decide]` chooses the code that speaks to the provider, here `openai-decisions` at version 1.0.0 for OpenAI, and connects it to the grant by its name. `[adapters.decide.config]` names the model it asks, which you change to a model your account can use.
- `[standard]` lists `Rava.Decisions`, because a project names every standard module it imports.

When the program starts, `--grant using=decisions` gives the grant called `decisions` to the `using` argument of `main`. To ask a real model, put your key in the environment variable and run the same command:

```bash
export TRIAGE_DECISIONS_KEY="your key"
rava run --manifest rava.toml --grant using=decisions
```

The key stays with Rava, which adds it to the request for the address in the grant, so the program itself never sees it and cannot print it or send it anywhere else. Each run sends one request, and the provider charges it to your account.

## When only one kind of answer is handled

If `route` handles only `Chosen`, Rava refuses it and names the kinds of answer that still need a decision:

```program
in: tour-12
show: choices-only.rava lines 8-15
run: rava check choices-only.rava
answer: choices-only.check.txt
```

````aside
Coming from another language
In many programs a model's reply is a string, and the code checks whether it contains "billing". A refusal, an empty reply and an unexpected word all end up in the same `else`, and often that `else` acts as if the answer had been "no".
````

````aside
Why Rava does it this way
A model gives you an estimate, and an estimate has to be weighed before anything is done with it. Answers with their probabilities as typed values let the program say exactly how sure it must be, keep a refusal separate from a "no", and test all of that with answers written by hand.
````

## Try it

1. Raise the bar from 0.8 to 0.98 and run the program again. Which answer changes route?

````aside
Answer
The billing answer, at 0.97, now goes to review as well, so all three answers reach a person. The test for a sure answer fails after the change, which is what it is there for, so move its confidence to 0.98 and the unsure one to 0.97.

```program
in: tour-12/answer-1
show: route.rava lines 8-19
run: rava run route.rava
answer: run.txt
```
````

2. Why does a declined answer go to review instead of being treated as "not billing"?

````aside
Answer
A model that declines has told you nothing about the message, and reading that as "not billing" would invent an answer it never gave. Sending it to review keeps the message in front of someone who can decide.
````

## Recap

- A model's answer is a typed value with a confidence, and `Declined` is one of its cases.
- The bar for acting on an answer lives in your code, where you can read it and test it.
- Answers written by hand test the routing without a model or a key.
- A provider grant in `rava.toml` says which operation, which address and which key a program may use, and an adapter in the same file names the model.

The exact rules are in the specification, under [intelligence services](/docs/reference/specification#22-intelligence-services) and [conditionals and matching](/docs/reference/specification#9-conditionals-matching-and-operation-local-handling).

That is the end of the tour. To see these pieces work together on one real policy, from its first words to a tested program, read [Think in Rava](/docs/think/start-from-the-words), and look up anything else in the [specification](/docs/reference/specification).
