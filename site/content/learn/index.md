# Learn Rava

A bottom-up tutorial for a capable adult who has never programmed. It starts with what a program is and ends with the edge of the language. Each lesson teaches one thing, shows programs that were run on a stated release, and gives exercises with answers.

The plan has **106 lessons in 18 parts**, written for language 0.0.3. Lessons are published as they are written and checked, so only the first is available today; the rest are listed here so that you can see where the path goes.

You can start anywhere. The order below is the recommended path, not a gate: each lesson says what it relies on and links it, so you can begin with whatever you need and look back when a lesson asks.

## Before the first line

What a program is, the terminal, installing Rava, an editor, and a first program you can run.

- [L00 · What a program is](/learn/00-what-a-program-is/): Understand, without any code, what a program, a compiler and an executable are, and what Rava promises.
- L01 · The terminal and your files: Move around the machine by typing commands, which is all the rest of the tutorial asks of you.
- L02 · Installing Rava: Download, verify and install the toolchain, and see it answer.
- L03 · An editor that understands Rava: Set up a comfortable place to write Rava, with or without the language server.
- L04 · Your first program: Create a project, check it, run it, change it and build a stand-alone program.
- L05 · How Rava reads a file: Know the layout and naming rules well enough that no line looks mysterious.

## Values

Numbers, truth, text and names: the things a program talks about, and how Rava checks them.

- L06 · Whole numbers: Calculate with whole numbers of any size, and know exactly what an expression means.
- L07 · Names, not variables: Give a value a name, and understand from the start that a name is not a box whose content changes.
- L08 · Fractions and decimals: Calculate with exact decimals and fractions, and see why 0.1 + 0.2 equals 0.3.
- L09 · Counting numbers: Use Nat, the number that cannot be negative, and know why Rava keeps it apart from Int.
- L10 · Truth and comparison: Ask questions of values, and combine the answers.
- [L11 · Text](/learn/11-text/): Write, join and compare text, and understand what a character is.
- L12 · Operators: Know every operator Rava has, how tightly each one binds, and what Rava leaves out on purpose.
- L13 · Types and the checker: See what a type is, what the checker promises, and how to read a type message.
- L14 · Finding and fixing mistakes: Learn the habits that find a mistake quickly, and write your first checks.

## Functions

Giving a calculation a name, composing calculations, passing them around, and repeating them by recursion.

- L15 · Your own functions: Give a calculation a name, inputs and a result, and use it.
- L16 · Composing calculations: Build a result step by step, and break a problem into small functions.
- L17 · Functions as values: Pass a function to another function, return one, and keep values inside one.
- L18 · Constants: Name a value for a whole file, and know when it is computed and who can see it.
- L19 · One function for many types: Write a function once and use it for any type that fits.

## Deciding

Choosing between possibilities, matching values, and leaving a block.

- L20 · Choosing: Make a program take different paths depending on a value.
- L21 · Matching values: Compare a value against patterns in order, and take the first that fits.
- L22 · Scope and shadowing: Know where each name can be seen, and what happens when an inner block uses a name again.
- L23 · Leaving a block: Know exactly where each way of leaving a block leads.

## Structured data

Pairs, lists, records, variants and optional values, with the patterns that take them apart.

- L24 · Pairs and lists: Hold several values together and take them apart.
- L25 · Records: Describe a thing with named fields.
- L26 · Variants: Describe a value that is one of several kinds.
- L27 · Aliases and generic types: Name a type for readers, and build types that hold any other type.
- L28 · Absence: Say that a value may not be there, without a null.
- L29 · Patterns in full: Combine every kind of pattern, including patterns inside patterns.

## Repetition, the Rava way

Repeating work without variables: queries, state carried from round to round, recursion, and walking a list for its effects.

- L30 · Repetition, the Rava way: See the four ways Rava repeats work, and why none of them changes a variable.
- L31 · Recursion: Solve a problem by solving a smaller copy of it.
- L32 · Repeating with state: Carry a value from one round to the next, and finish when you decide.
- L33 · Going through a list in order: Walk a list item by item for what each step does, and know why such a walk builds no value.

## When things go wrong

Failure as a value: outcomes, propagation, arithmetic failures, limits and failure context.

- L34 · Outcomes: Represent success and failure as ordinary values.
- L35 · Passing failure along: Chain steps that can fail without a match at every step.
- L36 · Division, ranges and limits: Know which failures are values and which stop the program.
- L37 · Many outcomes at once: Run a step over a whole list and decide what a failure inside it means.
- L38 · Failure with context: Say not only what failed but where and why.

## Collections

Lists, sets and dictionaries in depth, and everyday algorithms built from them.

- L39 · Lists in depth: Measure, search and pick from lists, and point at positions safely.
- L40 · Sets: Keep distinct values and combine groups of them.
- L41 · Dictionaries: Look values up by key.
- L42 · Algorithms workshop: Solve classic problems with what you now know, and test each solution.

## Questions about data

Narrative queries, grouping, joins, quantifiers, paths, and rules written as sentences.

- L43 · Asking questions of a list: Filter, transform, order and trim a list in one readable sentence.
- L44 · Totals and groups: Count, add and summarise, and group rows into reports.
- L45 · Describing data: middle, spread and frequency: Summarise a list of numbers exactly: its median, quantiles, variance and most frequent values.
- L46 · Relating two lists: Match rows of one list with rows of another, and keep what has no match.
- L47 · All, any, none, at least: Ask how many items satisfy a condition.
- L48 · Reaching into data: Follow a path through nested records, safely.
- L49 · Rules written as sentences: State a requirement in words and have it checked.
- L50 · Checks that carry evidence: Turn a failed requirement into a value that explains itself.

## Precision

Exact and approximate numbers, rounding, time, calendars, Unicode text, bytes and structured text.

- L51 · Whole numbers in depth: division, remainders and powers: Divide whole numbers with a chosen rounding, take remainders and powers, and keep counts non-negative.
- L52 · Exact and approximate numbers: Use floating-point only on purpose.
- L53 · Roots, logarithms and angles: Use square roots, logarithms and trigonometry on approximate numbers, and know how far to trust them.
- L54 · Rounding and money: Round exactly and say how, and calculate an invoice without losing a cent.
- L55 · Durations and moments: Work with lengths of time and points on the timeline, exactly.
- L56 · Calendars and time series: Reason about dates, time zones and sequences of events.
- L57 · Text: counting and slicing: Count and cut text the way people see it.
- L58 · Text: finding and comparing: Find things in text, and compare text the way people mean.
- L59 · Text: splitting and rebuilding: Cut text apart, tidy it, and put it back together.
- L60 · Patterns in text: Find, capture and replace text by pattern, within limits Rava checks.
- L61 · Numbers to text and back: Read numbers from text and write them as text.
- L62 · Bytes: Handle raw data and convert between bytes and text.
- L63 · Hex, base64 and binary numbers: Turn bytes into text that survives copying, and read and write numbers in binary formats.
- L64 · Text for people: Write text that carries a language, paragraphs and provenance.

## Effects and authority

What a program may touch: effects, grants, input, files, streams, state, clocks and randomness.

- L65 · Effects: what a function may do: Know which functions only calculate and which touch the world.
- L66 · Grants: what a program is allowed: Give a program exactly the authority it needs, and nothing more.
- L67 · Input to a program: Receive arguments and environment values, and report a result to the shell.
- L68 · Talking to the terminal: Print text and lists, write errors to standard error, and present untrusted lines safely.
- L69 · Reading files: Read a file from a folder you were granted, and cope when it is missing.
- L70 · Writing files: Save results safely, and know what happened.
- L71 · Folders: walking, noticing changes, temporary space: Walk a folder tree, notice what changed between two looks, and work in a temporary folder that is removed when you finish.
- L72 · Streams and ownership: Read a file piece by piece, and see how Rava makes sure it is closed.
- L73 · Giving less authority: Hand a helper a narrower grant: one file instead of a folder, fewer actions, a smaller byte total.
- L74 · Mutable state: Keep a value that changes, with the authority to do so.
- L75 · Clocks and randomness: Use the real time and random numbers without losing reproducibility.

## Many things at once

Tasks, deadlines, scoped workers and channels.

- L76 · Tasks: Run several pieces of work together and keep every result.
- L77 · Deadlines and waiting: Say how long you are willing to wait.
- L78 · Scoped workers and channels: Let workers talk to each other through bounded channels.

## Documents and media

JSON, data trees, HTML, Markdown, interface fragments, saved reports and audio.

- L79 · JSON: Write, read and render JSON as checked values.
- L80 · Data trees and decoding: Pick values out of data you do not know the shape of, and decode it into types.
- L81 · CSV and TOML: Read and write spreadsheet rows and configuration files, with failures that point at the exact place.
- L82 · HTML and Markdown: Build documents from typed pieces, safely.
- L83 · Interface fragments with JSX: Compose interface pieces as ordinary functions.
- L84 · Web addresses: Parse, inspect, build and resolve URLs without cutting strings by hand.
- L85 · Headers and cookies: Represent HTTP header names, header values and cookies as checked values.
- L86 · A saved report: Put it all together: build a document and write it to a file.
- L87 · Sound: Read audio safely and handle confidence values.

## Services

Provider services, email and reliable multi-step workflows.

- L88 · Provider services: Call a speech or text service through a checked, authorised boundary.
- L89 · Email: Build a checked message and send it through a provider.
- L90 · Reliable workflows: Compose several fallible steps so that completed work is never lost.

## Programs made of modules

Domains, hiding and exposing, manifests, packages, locks, documentation and tests.

- L91 · Modules and domains: Split a program into files, and keep names from clashing.
- L92 · Hiding and exposing: Decide what other code may see of your types.
- L93 · Manifests, packages and locks: Describe a package completely, and make its build reproducible.
- L94 · Documenting and testing your code: Write documentation that is checked, and tests that run in isolation.

## The tools in depth

Diagnostics, explanations, the two engines, native builds and the editor.

- L95 · Reading diagnostics: Read every message the compiler can give you, quickly.
- L96 · Explaining a program: Ask the compiler what your program means.
- L97 · Two engines and native programs: Understand how a program is run, built and limited.
- L98 · The editor in depth: Use everything the language server offers.

## Security

Digests, secrets and keys, authentication, signatures, sealed data and passwords.

- L99 · Integrity and identifiers: Fingerprint data and make identifiers.
- L100 · Secrets and keys: Hold secrets so they cannot leak by accident.
- L101 · Authenticating, signing and sealing: Prove who made data, that it is unchanged, and keep it private.

## The summit

Native code at the edge, how Rava works inside, what is not here yet, and capstone projects.

- L102 · Native code at the edge: Understand how Rava calls code written in another language, and what protects you.
- L103 · How Rava works inside: See the whole design from the top: the core, the typing rules and the promises.
- L104 · What is not here yet: Know the edges of the language today, and where the roadmap is heading.
- L105 · Capstone projects: Build complete programs that use the whole language.

## Put the pieces together

[Build and call a café API](/learn/cafe/) combines checked markup, JSON, routes, outcomes
and separate server/client grants.
