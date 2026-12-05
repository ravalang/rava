"use client"

import * as React from "react"
import type { TocItem } from "@/lib/docs-content"
import { cn } from "@/lib/utils"

function headingOffset() {
  const header = document.querySelector<HTMLElement>("header")
  return (header?.getBoundingClientRect().height ?? 64) + 54
}

export function TableOfContents({ items }: { items: TocItem[] }) {
  const [activeId, setActiveId] = React.useState(items[0]?.id ?? "")
  const navRef = React.useRef<HTMLElement>(null)

  React.useEffect(() => {
    if (items.length === 0) return

    let raf = 0

    const update = () => {
      raf = 0
      const offset = headingOffset()
      let next = items[0]?.id ?? ""

      for (const item of items) {
        const heading = document.getElementById(item.id)
        if (!heading) continue

        if (heading.getBoundingClientRect().top <= offset) {
          next = item.id
        } else {
          break
        }
      }

      const bottomGap = document.documentElement.scrollHeight - window.innerHeight - window.scrollY
      if (bottomGap < 3 && items.length > 0) {
        next = items[items.length - 1].id
      }

      setActiveId((current) => current === next ? current : next)
    }

    const schedule = () => {
      if (raf) return
      raf = window.requestAnimationFrame(update)
    }

    update()
    window.addEventListener("scroll", schedule, { passive: true })
    window.addEventListener("resize", schedule)

    const resizeObserver = new ResizeObserver(schedule)
    const article = document.querySelector("article")
    if (article) resizeObserver.observe(article)

    return () => {
      window.removeEventListener("scroll", schedule)
      window.removeEventListener("resize", schedule)
      resizeObserver.disconnect()
      if (raf) window.cancelAnimationFrame(raf)
    }
  }, [items])

  React.useEffect(() => {
    if (!activeId || !navRef.current) return
    const selector = "[data-toc-id='" + CSS.escape(activeId) + "']"
    const active = navRef.current.querySelector<HTMLElement>(selector)
    active?.scrollIntoView({ block: "nearest" })
  }, [activeId])

  if (items.length === 0) return null

  return (
    <aside className="docs-toc docs-no-print" aria-label="On this page">
      <p className="docs-toc-title">On this page</p>
      <nav ref={navRef} className="docs-toc-nav">
        {items.map((item) => (
          <a
            key={item.id}
            data-toc-id={item.id}
            href={"#" + item.id}
            aria-current={activeId === item.id ? "location" : undefined}
            className={cn(
              "docs-toc-link",
              item.level === 3 && "docs-toc-link-nested",
              activeId === item.id && "docs-toc-link-active",
            )}
          >
            {item.title}
          </a>
        ))}
      </nav>
    </aside>
  )
}
