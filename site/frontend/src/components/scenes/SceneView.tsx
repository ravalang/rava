import { CodeBlock } from "@/components/docs/CodeBlock"
import { InlineText } from "@/components/site/InlineText"
import type { Scene } from "@/lib/scenes"
import { cn } from "@/lib/utils"

export async function SceneParts({
  scene,
  className,
  frameClassName = "scene-frame",
}: {
  scene: Scene
  className?: string
  frameClassName?: string
}) {
  return (
    <div className={cn("scene-parts", className)}>
      {scene.parts.map((part) => (
        <div key={part.name} className="scene-part">
          <CodeBlock
            code={part.excerpt}
            language="rava"
            filename={part.name}
            firstLine={part.firstLine}
            command={part.command}
            output={part.answer}
            className={frameClassName}
          />
          <details className="scene-whole">
            <summary>Show the whole program</summary>
            <CodeBlock code={part.whole} language="rava" filename={part.name} className={frameClassName} />
          </details>
        </div>
      ))}
    </div>
  )
}

export async function SceneView({
  scene,
  showTheme = true,
  headingLevel = 3,
}: {
  scene: Scene
  showTheme?: boolean
  headingLevel?: 2 | 3
}) {
  const Heading = headingLevel === 2 ? "h2" : "h3"

  return (
    <article className="scene" id={scene.id}>
      <div className="scene-copy">
        {showTheme ? <span className="scene-theme">{scene.theme.title}</span> : null}
        <Heading className="scene-meaning">{scene.meaning}</Heading>
        <p className="scene-note">
          <InlineText text={scene.note} />
        </p>
      </div>
      <SceneParts scene={scene} />
    </article>
  )
}
