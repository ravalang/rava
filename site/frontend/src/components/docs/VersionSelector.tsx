"use client"

import * as React from "react"
import { usePathname, useRouter } from "next/navigation"
import {
  CURRENT_DOCS_VERSION,
  DOCS_VERSIONS,
  getDocBySlug,
  getDocsVersion,
} from "@/lib/docs-data"
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
} from "@/components/ui/select"
import { cn } from "@/lib/utils"

function selectedVersionFromPath(pathname: string) {
  const candidate = pathname.split("/")[2]
  return getDocsVersion(candidate)?.id ?? CURRENT_DOCS_VERSION.id
}

export function VersionSelector({ className }: { className?: string }) {
  const pathname = usePathname()
  const router = useRouter()
  const selected = selectedVersionFromPath(pathname)
  const navigationScrollRef = React.useRef<number | null>(null)
  const selectScrollRef = React.useRef<number | null>(null)

  function restoreScrollPosition(scrollY: number) {
    const restore = () => {
      if (Math.abs(window.scrollY - scrollY) > 0.5) {
        window.scrollTo({ top: scrollY, behavior: "auto" })
      }
    }

    restore()
    window.requestAnimationFrame(() => {
      restore()
      window.requestAnimationFrame(restore)
    })
  }

  React.useEffect(() => {
    if (navigationScrollRef.current === null) return

    const scrollY = navigationScrollRef.current
    navigationScrollRef.current = null

    const first = window.requestAnimationFrame(() => {
      window.requestAnimationFrame(() => {
        window.scrollTo({ top: scrollY, behavior: "auto" })
      })
    })

    return () => window.cancelAnimationFrame(first)
  }, [pathname])

  function captureSelectScroll() {
    selectScrollRef.current = window.scrollY
  }

  function preserveSelectScroll() {
    const scrollY = selectScrollRef.current ?? window.scrollY
    selectScrollRef.current = scrollY
    restoreScrollPosition(scrollY)
  }

  function changeVersion(nextVersion: string) {
    if (nextVersion === selected) return

    const parts = pathname.split("/").filter(Boolean)
    const currentVersionIndex = parts[0] === "docs" && getDocsVersion(parts[1]) ? 1 : -1
    const slug = currentVersionIndex === 1 ? parts.slice(2).join("/") : ""
    const href = slug && getDocBySlug(nextVersion, slug)
      ? "/docs/" + nextVersion + "/" + slug
      : "/docs/" + nextVersion

    navigationScrollRef.current = selectScrollRef.current ?? window.scrollY
    router.push(href, { scroll: false })
  }

  return (
    <Select
      value={selected}
      onValueChange={changeVersion}
      onOpenChange={preserveSelectScroll}
    >
      <SelectTrigger
        className={cn("version-select-trigger", className)}
        aria-label="Documentation version"
        onPointerDownCapture={captureSelectScroll}
        onKeyDownCapture={captureSelectScroll}
      >
        <span className="truncate">{selected}</span>
      </SelectTrigger>
      <SelectContent align="end">
        {DOCS_VERSIONS.map((version) => (
          <SelectItem key={version.id} value={version.id}>
            <span className="inline-flex items-center gap-2">
              <span>{version.label}</span>
              {version.status === "current" ? (
                <span className="version-current-badge">Current</span>
              ) : null}
            </span>
          </SelectItem>
        ))}
      </SelectContent>
    </Select>
  )
}
