import type { ReactNode } from "react"
import { DesktopDocsNav, MobileDocsNav } from "@/components/docs/DocsNav"

export default function DocsLayout({ children }: { children: ReactNode }) {
  return (
    <>
      <MobileDocsNav />
      <div className="mx-auto flex w-full max-w-[1540px] items-start">
        <DesktopDocsNav />
        <div className="min-w-0 flex-1">{children}</div>
      </div>
    </>
  )
}
