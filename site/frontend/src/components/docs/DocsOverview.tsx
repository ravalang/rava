import Link from "next/link"
import { ArrowRight, BookOpen, Braces, TerminalSquare } from "lucide-react"
import { docsHref, getDocGroups, getDocsVersion } from "@/lib/docs-data"

export function DocsOverview({ versionId }: { versionId: string }) {
  const version = getDocsVersion(versionId)
  if (!version) return null

  const groups = getDocGroups(versionId)

  return (
    <main className="docs-overview">
      <section className="docs-overview-hero">
        <div className="docs-overview-kicker">Rava {version.languageVersion} · docs {version.label}</div>
        <h1>Documentation</h1>
        <p>
          Start with complete programs, then move into the language model, native tooling, services,
          and the normative reference when you need exact rules.
        </p>
      </section>

      <section className="docs-overview-paths" aria-label="Recommended paths">
        <Link href={docsHref("getting-started/introduction", versionId)} className="docs-path-card">
          <BookOpen className="size-5" />
          <div>
            <span className="docs-path-kicker">Start here</span>
            <h2>Understand the language</h2>
            <p>See how Rava expresses values, calls, decisions, effects, and native programs.</p>
          </div>
          <ArrowRight className="docs-path-arrow" />
        </Link>

        <Link href={docsHref("learn/first-program", versionId)} className="docs-path-card">
          <Braces className="size-5" />
          <div>
            <span className="docs-path-kicker">Learn Rava</span>
            <h2>Work through real programs</h2>
            <p>Read small complete files that are checked and run by the Rava compiler.</p>
          </div>
          <ArrowRight className="docs-path-arrow" />
        </Link>

        <Link href={docsHref("getting-started/cli", versionId)} className="docs-path-card">
          <TerminalSquare className="size-5" />
          <div>
            <span className="docs-path-kicker">Tooling</span>
            <h2>Use the compiler</h2>
            <p>Check, run, build, format, inspect, and work with packages from the command line.</p>
          </div>
          <ArrowRight className="docs-path-arrow" />
        </Link>
      </section>

      <div className="docs-overview-groups">
        {groups.map((group) => (
          <section key={group.id} className="docs-overview-group">
            <div className="docs-overview-group-heading">
              <h2>{group.title}</h2>
              <span>{group.entries.length} pages</span>
            </div>
            <div className="docs-overview-list">
              {group.entries.map((entry) => (
                <Link key={entry.slug} href={docsHref(entry.slug, versionId)} className="docs-overview-row">
                  <div>
                    <h3>{entry.title}</h3>
                    <p>{entry.description}</p>
                  </div>
                  <ArrowRight className="size-4" />
                </Link>
              ))}
            </div>
          </section>
        ))}
      </div>
    </main>
  )
}
