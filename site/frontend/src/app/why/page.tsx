import type { Metadata } from "next"
import Link from "next/link"
import { ArrowRight } from "lucide-react"
import { SceneParts } from "@/components/scenes/SceneView"
import { InlineText } from "@/components/site/InlineText"
import { SiteFooter } from "@/components/site/SiteFooter"
import { docsHref } from "@/lib/docs-data"
import { MANIFESTO } from "@/lib/manifesto"
import { getScene } from "@/lib/scenes"

export const metadata: Metadata = {
  title: "Why Rava",
  description: MANIFESTO.sentence,
}

// The scenes that show what each paragraph claims, in paragraph order.
const proofs: string[][] = [
  ["every-member"],
  ["transfer", "valid-team"],
  ["forgotten-case", "exact"],
  ["hidden-read", "meeting-tool", "greeting-page"],
  ["loan"],
  [],
]

export default async function WhyPage() {
  return (
    <main className="why-shell">
      <article className="why-article">
        <header className="why-header">
          <h1>{MANIFESTO.title}</h1>
          <p className="why-sentence">
            <em>{MANIFESTO.sentence}</em>
          </p>
        </header>

        {MANIFESTO.paragraphs.map((paragraph, index) => (
          <section key={index} className="why-section">
            <p className="why-paragraph">
              <InlineText text={paragraph} />
            </p>
            {(proofs[index] ?? []).map((id) => {
              const scene = getScene(id)
              return (
                <figure key={id} className="why-proof">
                  <figcaption>
                    <em>{scene.meaning}</em> <InlineText text={scene.note} />
                  </figcaption>
                  <SceneParts scene={scene} />
                </figure>
              )
            })}
          </section>
        ))}

        <nav className="why-next" aria-label="Next steps">
          <Link href="/glance" className="text-link">
            See all fifteen programs
            <ArrowRight className="size-4" />
          </Link>
          <Link href={docsHref("getting-started/install")} className="text-link">
            Install Rava
            <ArrowRight className="size-4" />
          </Link>
        </nav>
      </article>
      <SiteFooter />
    </main>
  )
}
