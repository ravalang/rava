# Rava

Rava is a general-purpose, statically typed language in which programs express their data,
decisions and effects as a connected narrative. Programs compile ahead of time to native
executables, and a reference engine runs the same programs for checking. The compiler, the runtime
and the tools are written in Rust.

Rava is experimental. It is maintained by ravalang, and no support or response time is promised.

## What you can do today

- **Read the language.** The [specification](/spec/latest/) defines Rava 0.0.2, and 0.0.1 as the
  same language without the 0.0.2 additions, through numbered rules.
- **Look up the library.** The [library reference](/docs/latest/library/) documents every function
  of the 24 bundled modules, with checked examples.
- **Follow the guides.** The [documentation](/docs/latest/) shows working programs and commands.
- **Learn from the beginning.** The [tutorial](/learn/) starts with what a program is.
- **Install it.** The [installer](/install/) puts the current release candidate on a Mac with
  Apple silicon.

## How the pages are made

Every program on this site was compiled by the release named under it, and when it has a result,
it was run and the output shown is the output it produced. A change to the language that breaks an
example breaks the build of these pages.
