"use client"

import { Moon, Sun } from "lucide-react"

export function ThemeToggle() {
  function toggle() {
    const root = document.documentElement
    const nextDark = !root.classList.contains("dark")
    root.classList.toggle("dark", nextDark)
    localStorage.setItem("rava-docs-theme", nextDark ? "dark" : "light")
  }

  return (
    <button
      type="button"
      onClick={toggle}
      className="inline-flex size-9 items-center justify-center rounded-lg border border-transparent text-[var(--muted)] transition hover:border-[var(--border)] hover:bg-[var(--surface-subtle)] hover:text-[var(--foreground)]"
      aria-label="Toggle color theme"
      title="Toggle color theme"
    >
      <Moon className="size-[17px] dark:hidden" aria-hidden="true" />
      <Sun className="hidden size-[17px] dark:block" aria-hidden="true" />
    </button>
  )
}
