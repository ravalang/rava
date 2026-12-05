import Link from "next/link"
import { VersionSelector } from "@/components/docs/VersionSelector"
import { RavaMark } from "@/components/site/RavaMark"
import { SearchDialog } from "@/components/site/SearchDialog"
import { ThemeToggle } from "@/components/site/ThemeToggle"
import { docsHref } from "@/lib/docs-data"

export function SiteHeader() {
  return (
    <header className="site-header">
      <div className="site-header-inner">
        <Link href="/" className="site-brand" aria-label="Rava home">
          <RavaMark className="size-8" priority />
          <span className="site-brand-word">Rava</span>
        </Link>

        <nav className="site-nav" aria-label="Primary navigation">
          <Link href="/why">Why Rava</Link>
          <Link href="/glance">At a glance</Link>
          <Link href={docsHref("getting-started/install")}>Install</Link>
          <Link href={docsHref("reference/specification")}>Reference</Link>
        </nav>

        <div className="site-header-actions">
          <VersionSelector className="hidden md:flex" />
          <SearchDialog />
          <ThemeToggle />
        </div>
      </div>
    </header>
  )
}
