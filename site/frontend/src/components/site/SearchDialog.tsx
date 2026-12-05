"use client"

import * as React from "react"
import * as Dialog from "@radix-ui/react-dialog"
import { usePathname, useRouter } from "next/navigation"
import { ArrowRight, Search, X } from "lucide-react"
import {
  CURRENT_DOCS_VERSION,
  SEARCH_DOCUMENTS,
  docsHref,
  getDocsVersion,
} from "@/lib/docs-data"

function scoreDocument(query: string, document: (typeof SEARCH_DOCUMENTS)[number]) {
  const q = query.toLowerCase().trim()
  if (!q) return 1

  const title = document.title.toLowerCase()
  const description = document.description.toLowerCase()
  const keywords = document.keywords.join(" ").toLowerCase()

  let score = 0
  if (title === q) score += 100
  if (title.startsWith(q)) score += 40
  if (title.includes(q)) score += 24
  if (description.includes(q)) score += 8
  if (keywords.includes(q)) score += 12

  for (const token of q.split(/\s+/).filter(Boolean)) {
    if (title.includes(token)) score += 5
    if (description.includes(token)) score += 2
    if (keywords.includes(token)) score += 3
  }

  return score
}

export function SearchDialog() {
  const pathname = usePathname()
  const router = useRouter()
  const [open, setOpen] = React.useState(false)
  const [query, setQuery] = React.useState("")
  const inputRef = React.useRef<HTMLInputElement>(null)

  const candidateVersion = pathname.split("/")[2]
  const version = getDocsVersion(candidateVersion) ?? CURRENT_DOCS_VERSION

  const changeOpen = React.useCallback((next: boolean) => {
    setOpen(next)
    if (!next) setQuery("")
  }, [])

  React.useEffect(() => {
    const handleKeyDown = (event: KeyboardEvent) => {
      if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "k") {
        event.preventDefault()
        changeOpen(!open)
      }
    }

    window.addEventListener("keydown", handleKeyDown)
    return () => window.removeEventListener("keydown", handleKeyDown)
  }, [changeOpen, open])

  const results = React.useMemo(
    () =>
      SEARCH_DOCUMENTS
        .filter((document) => document.version === version.id)
        .map((document) => ({ document, score: scoreDocument(query, document) }))
        .filter(({ score }) => score > 0)
        .sort((a, b) => b.score - a.score || a.document.title.localeCompare(b.document.title))
        .slice(0, 10),
    [query, version.id],
  )

  function select(slug: string) {
    changeOpen(false)
    router.push(docsHref(slug, version.id))
  }

  return (
    <Dialog.Root open={open} onOpenChange={changeOpen}>
      <Dialog.Trigger asChild>
        <button type="button" className="search-trigger" aria-label="Search documentation">
          <Search className="size-4" aria-hidden="true" />
          <span className="hidden flex-1 text-left sm:inline">Search docs</span>
          <kbd className="search-shortcut">⌘K</kbd>
        </button>
      </Dialog.Trigger>

      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-[90] bg-[var(--overlay)] backdrop-blur-sm" />
        <Dialog.Content
          onOpenAutoFocus={(event) => {
            event.preventDefault()
            inputRef.current?.focus()
          }}
          className="search-dialog"
        >
          <Dialog.Title className="sr-only">Search Rava documentation</Dialog.Title>
          <Dialog.Description className="sr-only">
            Search the documentation for Rava {version.label}.
          </Dialog.Description>

          <div className="search-input-row">
            <Search className="size-[18px] shrink-0 text-[var(--muted)]" aria-hidden="true" />
            <input
              ref={inputRef}
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              placeholder="Search language, library, tooling…"
              aria-label="Search documentation"
            />
            <Dialog.Close className="docs-icon-button" aria-label="Close search">
              <X className="size-4" aria-hidden="true" />
            </Dialog.Close>
          </div>

          <div className="docs-scroll search-results">
            {results.length > 0 ? (
              <div className="space-y-1">
                {results.map(({ document }) => (
                  <button
                    key={`${document.version}:${document.slug}`}
                    type="button"
                    onClick={() => select(document.slug)}
                    className="search-result"
                  >
                    <span className="search-result-kind">
                      {document.tone === "reference" ? "R" : document.tone === "tooling" ? "T" : "G"}
                    </span>
                    <span className="min-w-0 flex-1">
                      <span className="block text-sm font-semibold text-[var(--foreground)]">{document.title}</span>
                      <span className="mt-0.5 line-clamp-2 block text-xs leading-5 text-[var(--muted)]">{document.description}</span>
                    </span>
                    <ArrowRight className="mt-1 size-4 shrink-0 text-[var(--muted)] opacity-0 transition group-hover:opacity-100" aria-hidden="true" />
                  </button>
                ))}
              </div>
            ) : (
              <div className="px-4 py-14 text-center">
                <p className="text-sm font-medium text-[var(--foreground)]">No matching documentation</p>
                <p className="mt-1 text-xs text-[var(--muted)]">Try install, specification, library or grammar.</p>
              </div>
            )}
          </div>

          <div className="search-footer">
            <span>Rava {version.languageVersion} · release {version.label}</span>
            <span>Esc to close</span>
          </div>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  )
}
