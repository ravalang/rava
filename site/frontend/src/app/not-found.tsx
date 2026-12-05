import Link from "next/link"
import { ArrowLeft } from "lucide-react"

export default function NotFound() {
  return (
    <main className="mx-auto flex min-h-[calc(100vh-var(--header-height))] max-w-3xl flex-col justify-center px-5 py-20 sm:px-8">
      <span className="font-mono text-[11px] font-semibold uppercase tracking-[0.14em] text-[var(--brand)]">
        404 · Rava documentation
      </span>
      <h1 className="mt-4 text-4xl font-semibold tracking-[-0.045em] sm:text-5xl">
        This documentation page does not exist.
      </h1>
      <p className="mt-4 max-w-xl text-[15px] leading-7 text-[var(--muted-strong)]">
        The route is not part of the published Rava documentation index.
      </p>
      <Link
        href="/docs"
        className="mt-8 inline-flex h-10 w-fit items-center gap-2 rounded-lg border border-[var(--border-strong)] bg-[var(--surface)] px-3.5 text-sm font-semibold shadow-sm transition hover:bg-[var(--surface-subtle)]"
      >
        <ArrowLeft className="size-4" aria-hidden="true" />
        Documentation home
      </Link>
    </main>
  )
}
