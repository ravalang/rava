import Link from "next/link"
import {
  ArrowRight,
  Braces,
  CircleDot,
  Cpu,
  FileCode2,
  Layers3,
  LockKeyhole,
  Sparkles,
} from "lucide-react"
import { CodeBlock } from "@/components/docs/CodeBlock"
import { RavaMark } from "@/components/site/RavaMark"
import { CURRENT_DOCS_VERSION, docsHref } from "@/lib/docs-data"

const heroCode = `def volume total(quantity of Int, at unit_price of Int) ret Int =
  return quantity times unit_price

def main() ret Int =
  return call volume total(quantity: 6, at: 7)`

const foundationCode = `def ticket fee(for age of Int, has vip_pass of Bool) ret Int =
  let is_infant be age < 3
  let is_child be age < 12
  let is_senior be age >= 65
  let base_fee be when is_infant then 0 otherwise (when is_child then 8 otherwise (when is_senior then 10 otherwise 25))
  let final_fee be when vip_pass then (when base_fee >= 10 then base_fee - 5 otherwise base_fee) otherwise base_fee
  return final_fee

def main() ret Int =
  let guest_a be call ticket fee(for: 70, has: true)
  let guest_b be call ticket fee(for: 25, has: false)
  return guest_a + guest_b`

const principles = [
  {
    icon: Braces,
    title: "Explicit by design",
    description: "Calls name argument roles. Conditions are typed. Effects are declared. Source stays readable without giving up precision.",
  },
  {
    icon: CircleDot,
    title: "Exact where it matters",
    description: "Integers are arbitrary precision and Number values are exact rationals. Approximation enters only when a program asks for it.",
  },
  {
    icon: LockKeyhole,
    title: "Authority is visible",
    description: "Effects describe behavior while capability handles grant access to files, network, clocks, state, and services.",
  },
  {
    icon: Cpu,
    title: "Native execution",
    description: "Rava compiles ahead of time to native executables and ships with a compiler, language server, formatter, and semantic tooling.",
  },
]

const paths = [
  {
    icon: Sparkles,
    eyebrow: "Learn",
    title: "Build a mental model from complete programs",
    description: "Start small, run every example, and learn how Rava connects names, values, decisions, records, and pipelines.",
    href: docsHref("learn/first-program"),
  },
  {
    icon: Layers3,
    eyebrow: "Language",
    title: "Explore the full programming model",
    description: "Move through functions, outcomes, collections, modules, resources, documents, services, and concurrency.",
    href: docsHref("language/functional-core"),
  },
  {
    icon: FileCode2,
    eyebrow: "Reference",
    title: "Go directly to the contract",
    description: "Use the specification, grammar, library contracts, conformance rules, and language decisions when exact behavior matters.",
    href: docsHref("reference/specification"),
  },
]

import { NarrativeDemo } from "@/components/docs/NarrativeDemo"

export default function Home() {
  const version = CURRENT_DOCS_VERSION

  return (
    <main className="home-shell">
      <section className="home-hero">
        <div className="home-hero-glow" aria-hidden="true" />

        <div className="home-hero-inner">
          <div className="home-hero-copy">
            <div className="home-kicker">
              <span className="home-kicker-dot" />
              Rava {version.languageVersion}
              <span className="home-kicker-separator">·</span>
              native AOT
            </div>

            <h1>Code that keeps the meaning connected.</h1>

            <p className="home-hero-lead">
              Rava is a statically typed, general-purpose programming language for expressing data,
              decisions, operations, and effects as one coherent program.
            </p>

            <div className="home-hero-actions">
              <Link href={docsHref("getting-started/introduction")} className="button-primary">
                Start with Rava
                <ArrowRight className="size-4" />
              </Link>
              <Link href={docsHref("reference/specification")} className="button-secondary">
                Language reference
              </Link>
            </div>

            <div className="home-version-line">
              <span>Docs {version.label}</span>
              <span>{version.platforms.join(" · ")}</span>
            </div>
          </div>

          <div className="home-hero-visual">
            <CodeBlock
              code={heroCode}
              language="rava"
              filename="volume.rava"
              command="rava run volume.rava"
              output="42"
              className="home-code"
            />
          </div>
        </div>
      </section>

      <section className="home-principles">
        <div className="home-principles-intro">
          <div className="home-section-heading">
            <span>Language foundation</span>
            <h2>Narrative source. Precise semantics.</h2>
            <p>
              Rava makes programs easier to read by making relationships visible in the language,
              then keeps those relationships checked by the compiler.
            </p>
          </div>

          <CodeBlock
            code={foundationCode}
            language="rava"
            filename="decisions.rava"
            className="home-foundation-code"
          />
        </div>

        <div className="principle-grid">
          {principles.map(({ icon: Icon, title, description }) => (
            <article key={title} className="principle-item">
              <div className="principle-icon"><Icon className="size-[18px]" /></div>
              <h3>{title}</h3>
              <p>{description}</p>
            </article>
          ))}
        </div>
      </section>

      <section className="home-paths">
        <div className="home-paths-inner">
          <div className="home-section-heading home-section-heading-light">
            <span>Documentation</span>
            <h2>Choose how deep you need to go.</h2>
            <p>
              Learn from working source, explore the programming model, or use the reference as the
              exact contract for Rava {version.languageVersion}.
            </p>
          </div>

          <div className="home-path-grid">
            {paths.map(({ icon: Icon, eyebrow, title, description, href }) => (
              <Link key={title} href={href} className="home-path-card">
                <div className="home-path-top">
                  <Icon className="size-5" />
                  <span>{eyebrow}</span>
                </div>
                <h3>{title}</h3>
                <p>{description}</p>
                <span className="home-path-link">
                  Open documentation
                  <ArrowRight className="size-4" />
                </span>
              </Link>
            ))}
          </div>
        </div>
      </section>

      <section className="home-tooling">
        <div className="home-tooling-copy">
          <span className="home-tooling-kicker">Tooling built around the language</span>
          <h2>Check it. Explain it. Format it. Build it.</h2>
          <p>
            The Rava toolchain keeps language semantics and developer tooling connected. The same
            source model drives diagnostics, formatting, semantic explanation, editor support, and
            native builds.
          </p>
          <Link href={docsHref("getting-started/cli")} className="text-link">
            Explore the CLI
            <ArrowRight className="size-4" />
          </Link>
        </div>

        <div className="home-command-list" aria-label="Core Rava commands">
          {[
            ["rava check", "Validate a program without running it"],
            ["rava run", "Compile and run a program"],
            ["rava explain", "Inspect checked language meaning"],
            ["rava format", "Apply the shared source formatter"],
            ["rava build", "Produce a native executable"],
          ].map(([command, description]) => (
            <div key={command} className="home-command-row">
              <code>{command}</code>
              <span>{description}</span>
            </div>
          ))}
        </div>
      </section>

      <footer className="home-footer">
        <div className="home-footer-brand">
          <RavaMark className="size-7" />
          <span>Rava</span>
        </div>
        <div className="home-footer-meta">
          <span>Language {version.languageVersion}</span>
          <span>Docs {version.label}</span>
        </div>
      </footer>
    </main>
  )
}
