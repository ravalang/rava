import Link from "next/link"
import { ArrowRight, Download, FileCode2, LayoutGrid } from "lucide-react"
import { docsHref, getDocGroups, getDocsVersion } from "@/lib/docs-data"

export function DocsOverview({ versionId }: { versionId: string }) {
  const version = getDocsVersion(versionId)
  if (!version) return null

  const groups = getDocGroups(versionId)

  return (
    <main className="docs-overview">
      <section className="docs-overview-hero">
        <div className="docs-overview-kicker">Rava {version.languageVersion} · release {version.label}</div>
        <h1>Documentation</h1>
        <p>
          For this release the documentation covers installing Rava, the first pages of Think in
          Rava and of the tour, and the reference, which holds the exact rules of the language.
        </p>
        <p>
          More chapters and pages follow, and until then Rava at a glance is the quickest way to
          see how the language reads.
        </p>
      </section>

      <section className="docs-overview-paths" aria-label="Where to start">
        <Link href={docsHref("getting-started/install", versionId)} className="docs-path-card">
          <Download className="size-5" />
          <div>
            <span className="docs-path-kicker">Start here</span>
            <h2>Install Rava</h2>
            <p>Download the release or build it from source, then run a first program.</p>
          </div>
          <ArrowRight className="docs-path-arrow" />
        </Link>

        <Link href="/glance" className="docs-path-card">
          <LayoutGrid className="size-5" />
          <div>
            <span className="docs-path-kicker">Examples</span>
            <h2>Rava at a glance</h2>
            <p>Fifteen short programs, each with what it means and what Rava answers.</p>
          </div>
          <ArrowRight className="docs-path-arrow" />
        </Link>

        <Link href={docsHref("reference/specification", versionId)} className="docs-path-card">
          <FileCode2 className="size-5" />
          <div>
            <span className="docs-path-kicker">Reference</span>
            <h2>The exact rules</h2>
            <p>The specification, the standard library and the grammar.</p>
          </div>
          <ArrowRight className="docs-path-arrow" />
        </Link>
      </section>

      <div className="docs-overview-groups">
        {groups.map((group) => (
          <section key={group.id} className="docs-overview-group">
            <div className="docs-overview-group-heading">
              <h2>{group.title}</h2>
              <span>
                {group.entries.length} {group.entries.length === 1 ? "page" : "pages"}
              </span>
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
