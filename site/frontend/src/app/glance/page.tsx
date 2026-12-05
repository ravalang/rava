import type { Metadata } from "next"
import { SceneView } from "@/components/scenes/SceneView"
import { SiteFooter } from "@/components/site/SiteFooter"
import { SCENES, SCENE_RELEASE, SCENE_THEMES } from "@/lib/scenes"

export const metadata: Metadata = {
  title: "Rava at a glance",
  description: "Fifteen short Rava programs, each with what it means and what Rava answers.",
}

export default async function GlancePage() {
  return (
    <main className="glance-shell">
      <header className="glance-header">
        <h1>Rava at a glance</h1>
        <p>
          Fifteen short programs show what you mean, what you write and what Rava says, and each
          one ran on Rava {SCENE_RELEASE} with the answer shown.
        </p>
        <nav className="glance-themes" aria-label="Themes">
          {SCENE_THEMES.map((theme) => (
            <a key={theme.id} href={`#${theme.id}`}>
              {theme.title}
            </a>
          ))}
        </nav>
      </header>

      {SCENE_THEMES.map((theme) => (
        <section key={theme.id} id={theme.id} className="glance-theme" aria-labelledby={`${theme.id}-heading`}>
          <h2 id={`${theme.id}-heading`}>{theme.title}</h2>
          <div className="scene-list">
            {SCENES.filter((scene) => scene.theme.id === theme.id).map((scene) => (
              <SceneView key={scene.id} scene={scene} showTheme={false} />
            ))}
          </div>
        </section>
      ))}

      <SiteFooter />
    </main>
  )
}
