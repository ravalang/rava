"use client"

import * as React from "react"
import * as Dialog from "@radix-ui/react-dialog"
import Link from "next/link"
import { usePathname } from "next/navigation"
import { BookOpen, Menu, X } from "lucide-react"
import {
  CURRENT_DOCS_VERSION,
  docsHref,
  getDocGroups,
  getDocsVersion,
} from "@/lib/docs-data"
import { cn } from "@/lib/utils"

function useSelectedVersion() {
  const pathname = usePathname()
  const candidate = pathname.split("/")[2]
  return getDocsVersion(candidate) ?? CURRENT_DOCS_VERSION
}

function NavigationLinks({ onNavigate }: { onNavigate?: () => void }) {
  const pathname = usePathname()
  const version = useSelectedVersion()
  const groups = getDocGroups(version.id)

  return (
    <nav aria-label="Documentation" className="space-y-7">
      {groups.map((group) => (
        <section key={group.id}>
          <h2 className="docs-nav-heading">{group.title}</h2>
          <div className="space-y-0.5">
            {group.entries.map((entry) => {
              const href = docsHref(entry.slug, version.id)
              const active = pathname === href
              return (
                <Link
                  key={entry.slug}
                  href={href}
                  onClick={onNavigate}
                  aria-current={active ? "page" : undefined}
                  className={cn("docs-nav-link", active && "docs-nav-link-active")}
                >
                  {entry.navTitle}
                </Link>
              )
            })}
          </div>
        </section>
      ))}
    </nav>
  )
}

export function DesktopDocsNav() {
  const version = useSelectedVersion()

  return (
    <aside className="docs-scroll docs-sidebar">
      <Link href={`/docs/${version.id}`} className="docs-home-link">
        <BookOpen className="size-4" />
        Documentation
      </Link>
      <NavigationLinks />
      <div className="docs-version-note">
        <span>Rava {version.languageVersion}</span>
        <span>Release {version.label}</span>
      </div>
    </aside>
  )
}

export function MobileDocsNav() {
  const [open, setOpen] = React.useState(false)
  const version = useSelectedVersion()

  return (
    <div className="docs-mobile-bar">
      <Dialog.Root open={open} onOpenChange={setOpen}>
        <Dialog.Trigger asChild>
          <button type="button" className="docs-mobile-trigger">
            <Menu className="size-4" />
            Browse docs
          </button>
        </Dialog.Trigger>
        <Dialog.Portal>
          <Dialog.Overlay className="fixed inset-0 z-[80] bg-[var(--overlay)] backdrop-blur-sm" />
          <Dialog.Content className="docs-scroll docs-mobile-panel">
            <div className="mb-7 flex items-center justify-between">
              <div>
                <Dialog.Title className="text-sm font-semibold">Rava documentation</Dialog.Title>
                <p className="mt-1 text-xs text-[var(--muted)]">{version.label}</p>
              </div>
              <Dialog.Close className="docs-icon-button" aria-label="Close navigation">
                <X className="size-4" />
              </Dialog.Close>
            </div>
            <Link
              href={`/docs/${version.id}`}
              onClick={() => setOpen(false)}
              className="docs-home-link mb-7"
            >
              <BookOpen className="size-4" />
              Documentation
            </Link>
            <NavigationLinks onNavigate={() => setOpen(false)} />
          </Dialog.Content>
        </Dialog.Portal>
      </Dialog.Root>
    </div>
  )
}
