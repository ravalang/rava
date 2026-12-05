import { RavaMark } from "@/components/site/RavaMark"
import { CURRENT_DOCS_VERSION } from "@/lib/docs-data"

export function SiteFooter() {
  const version = CURRENT_DOCS_VERSION

  return (
    <footer className="home-footer">
      <div className="home-footer-brand">
        <RavaMark className="size-7" />
        <span>Rava</span>
      </div>
      <div className="home-footer-meta">
        <span>Language {version.languageVersion}</span>
        <span>Release {version.label}</span>
        <a href="https://github.com/ravalang/rava">Source on GitHub</a>
      </div>
    </footer>
  )
}
