import Link from "next/link"
import { ArrowLeft, ArrowRight } from "lucide-react"
import { docsHref, type DocEntry } from "@/lib/docs-data"

export function DocPagination({
  previous,
  next,
}: {
  previous?: DocEntry
  next?: DocEntry
}) {
  if (!previous && !next) return null

  return (
    <nav className="docs-pagination" aria-label="Documentation pagination">
      {previous ? (
        <Link href={docsHref(previous.slug, previous.version)} className="docs-pagination-link">
          <span className="docs-pagination-kicker">
            <ArrowLeft className="size-3.5 transition-transform group-hover:-translate-x-0.5" />
            Previous
          </span>
          <span className="docs-pagination-title">{previous.title}</span>
        </Link>
      ) : (
        <span />
      )}

      {next ? (
        <Link href={docsHref(next.slug, next.version)} className="docs-pagination-link text-right">
          <span className="docs-pagination-kicker justify-end">
            Next
            <ArrowRight className="size-3.5 transition-transform group-hover:translate-x-0.5" />
          </span>
          <span className="docs-pagination-title">{next.title}</span>
        </Link>
      ) : null}
    </nav>
  )
}
