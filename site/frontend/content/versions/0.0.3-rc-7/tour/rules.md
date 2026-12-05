# Rules you can name, check and require

You will learn how to:

- write a requirement as a sentence, after giving its words a meaning;
- ask whether a value meets a rule, with `satisfies`;
- check a value with `must satisfy`, and require the checked value in a function's signature;
- raise concerns that do not stop anything, with `should satisfy`.

## A rule as a sentence

A team is resilient when it has at least two administrators, and before Rava can read that sentence, the program says what "team" and "administrators" mean.

```program
in: tour-07
show: team.rava
run: rava run team.rava
answer: team.run.txt
```

## Reading it

- `noun team names Team` lets a sentence say "team" for a value of type `Team`.
- `members administrators of Team use its administrators` says that a team's administrators are the values in its `administrators` field.
- `A resilient team must have at least 2 administrators` is then a rule, and its name is `resilient team`.
- `two satisfies resilient team` asks whether `two` meets the rule, and answers `true` or `false`.
- `administrators` is a `Set of Int`, which holds each value once, so `a set of Int with [1, 1]` has only one administrator in it and the third team is not resilient.

## Checking a value before you use it

A rule can also guard a function, so in this program only a resilient team can be given access, while two more rules raise concerns for someone to review without blocking anything.

```program
in: tour-07
show: access.rava lines 14-37
run: rava run access.rava
answer: access.run.txt
```

- `team must satisfy resilient team` checks the team and gives back an Outcome, which is either the checked team or a `RuleViolation` that says what failed.
- `Validated of Team by resilient team` is the type of a checked team, and `grant access` asks for one, so nothing can call it with a team that was never checked.
- `checked.value` is the team inside the checked value.
- `should satisfy` checks a rule without stopping anything, and gives back a review whose `concerns` list what did not hold. The second team gets access with two things to review, because it has four people and Noor is not verified.
- `rule verified for Member = it.verified` gives the word "verified" its meaning, so the sentence `at least 100% verified people` can use it.
- `violation.explanation` says which rule failed and why, and `plain text` turns it into a String. For the third team, it says that the team has 1 administrator, counted as distinct values.

## When an unchecked team is given access

Passing the team itself to `grant access` is refused, and Rava names the type it needs:

```program
in: tour-07
show: unchecked.rava lines 32-37
run: rava check unchecked.rava
answer: unchecked.check.txt
```

````aside
Coming from another language
In many languages a requirement is an `if` inside the function that needs it, or a comment asking callers to check first. The rule has no name, a new caller can skip it, and a failed check usually says only "invalid" without saying which part failed.
````

````aside
Why Rava does it this way
A rule written as a sentence can be read next to the policy it comes from, by someone who does not write code. Requiring the checked value in a signature turns "remember to check first" into something Rava enforces, and the explanation of a failed rule says exactly what to fix.
````

## Try it

1. Change `grant access` so that it lists the concerns themselves instead of counting them.

````aside
Answer
Each concern has an `explanation`, and a query turns the list of concerns into a list of Strings. `join strings` from `Rava.String` puts them on one line after "access granted".

```program
in: tour-07/answer-1
show: access.rava lines 22-29
run: rava run access.rava
answer: run.txt
```
````

2. Change `administrators` in the first program from a `Set of Int` to a `List of Int`. Is the team with `[1, 1]` resilient now?

````aside
Answer
It is, because a List keeps both copies of 1 and counts two administrators. The same person listed twice should not make a team resilient, which is why the first program uses a Set.

```program
in: tour-07/answer-2
show: team.rava
run: rava run team.rava
answer: run.txt
```
````

## Recap

- `noun` and `members` give a sentence's words their meaning, and the sentence becomes a rule with a name.
- `satisfies` answers `true` or `false`.
- `must satisfy` gives back the checked value or a violation, and `Validated of T by rule` lets a signature require the checked value.
- `should satisfy` gives back concerns to review and never stops the program.

The exact rules are in the specification, under [assertions and checked evidence](/docs/reference/specification#12-assertions-advisories-and-checked-evidence) and [narrative vocabulary](/docs/reference/specification#13-executable-narrative-vocabulary). The next page gives a program the right to touch files and the terminal, and only the ones it asks for.
