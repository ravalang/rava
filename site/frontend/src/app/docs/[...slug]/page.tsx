import type { Metadata } from "next"
import Link from "next/link"
import { notFound, permanentRedirect } from "next/navigation"
import { DocPagination } from "@/components/docs/DocPagination"
import { DocsOverview } from "@/components/docs/DocsOverview"
import { MarkdownDocument } from "@/components/docs/MarkdownDocument"
import { TableOfContents } from "@/components/docs/TableOfContents"
import { extractTableOfContents, getDocMarkdown } from "@/lib/docs-content"
import {
  CURRENT_DOCS_VERSION,
  DOCS_VERSIONS,
  docsHref,
  getAdjacentDocs,
  getDocBySlug,
  getDocGroups,
  getDocsForVersion,
  getDocsVersion,
  type DocEntry,
  type DocsVersion,
} from "@/lib/docs-data"

type DocsPageProps = {
  params: Promise<{ slug: string[] }>
}

type ResolvedRequest =
  | { kind: "redirect"; redirectTo: string }
  | { kind: "missing" }
  | { kind: "overview"; version: DocsVersion }
  | { kind: "entry"; version: DocsVersion; entry: DocEntry }

const toneLabels = {
  guide: "Guide",
  reference: "Reference",
  tooling: "Tooling",
} as const

function resolveRequest(segments: string[]): ResolvedRequest {
  const version = getDocsVersion(segments[0])

  if (!version) {
    const legacySlug = segments.join("/")
    const currentEntry = getDocBySlug(CURRENT_DOCS_VERSION.id, legacySlug)

    return currentEntry
      ? { kind: "redirect", redirectTo: docsHref(currentEntry.slug, CURRENT_DOCS_VERSION.id) }
      : { kind: "missing" }
  }

  if (segments.length === 1) return { kind: "overview", version }

  const docSlug = segments.slice(1).join("/")
  const entry = getDocBySlug(version.id, docSlug)

  return entry
    ? { kind: "entry", version, entry }
    : { kind: "missing" }
}

export function generateStaticParams() {
  return DOCS_VERSIONS.flatMap((version) => [
    { slug: [version.id] },
    ...getDocsForVersion(version.id).map((entry) => ({
      slug: [version.id, ...entry.slug.split("/")],
    })),
  ])
}

export async function generateMetadata({ params }: DocsPageProps): Promise<Metadata> {
  const { slug } = await params
  const resolved = resolveRequest(slug)

  if (resolved.kind === "missing" || resolved.kind === "redirect") {
    return { title: "Documentation", robots: { index: false, follow: false } }
  }

  if (resolved.kind === "overview") {
    return {
      title: `Documentation ${resolved.version.label}`,
      description: `How to install Rava ${resolved.version.label}, and the reference for Rava ${resolved.version.languageVersion}.`,
    }
  }

  return {
    title: resolved.entry.title,
    description: resolved.entry.description,
  }
}

export default async function DocumentationPage({ params }: DocsPageProps) {
  const { slug } = await params
  const resolved = resolveRequest(slug)

  if (resolved.kind === "redirect") permanentRedirect(resolved.redirectTo)
  if (resolved.kind === "missing") notFound()
  if (resolved.kind === "overview") return <DocsOverview versionId={resolved.version.id} />

  const { version, entry } = resolved
  const markdown = await getDocMarkdown(entry)
  const body = markdown.replace(/^#\s+[^\n]+\n+/, "")
  const toc = extractTableOfContents(markdown)
  const group = getDocGroups(version.id).find((candidate) => candidate.id === entry.group)
  const { previous, next } = getAdjacentDocs(version.id, entry.slug)

  return (
    <main className="docs-page">
      <article className="min-w-0 flex-1">
        <div className={toc.length > 0 ? "docs-article" : "docs-article docs-article-wide"}>
          <nav className="docs-breadcrumb" aria-label="Breadcrumb">
            <Link href={`/docs/${version.id}`}>Docs</Link>
            <span aria-hidden="true">/</span>
            <span>{group?.title ?? "Documentation"}</span>
          </nav>

          <header className="docs-document-header">
            <div className="docs-document-meta">
              <span className="docs-tone">{toneLabels[entry.tone]}</span>
              <span>Rava {version.languageVersion}</span>
              <span>Release {version.label}</span>
            </div>
            <h1>{entry.title}</h1>
            <p>{entry.description}</p>
          </header>

          <MarkdownDocument markdown={body} version={version.id} />
          <DocPagination previous={previous} next={next} />
          <p className="docs-llms">
            For language models: <a href="/llms.txt">llms.txt</a>, and{" "}
            <a href={`/docs/${version.id}/${entry.slug}.md`}>this page in Markdown</a>.
          </p>
        </div>
      </article>

      <TableOfContents items={toc} />
    </main>
  )
}
