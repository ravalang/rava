import { CodeFrame, type DisplaySection } from "@/components/docs/CodeFrame"
import { highlightedSection } from "@/components/docs/CodeBlock"
import { getDocsVersion } from "@/lib/docs-data"
import { loadProgram, type ProgramFile } from "@/lib/programs"

async function fileSection(file: ProgramFile): Promise<DisplaySection> {
  if (file.name.endsWith(".toml")) {
    return highlightedSection("Config", file.text, "toml", { meta: file.name })
  }
  return highlightedSection("Code", file.text, "rava", { meta: file.name, lineNumbers: true })
}

export async function ProgramBlock({ spec, version }: { spec: string; version: string }) {
  const docsVersion = getDocsVersion(version)
  if (!docsVersion) throw new Error(`Unknown documentation version ${version}`)
  const program = loadProgram(docsVersion.contentRoot, spec)

  const sections: DisplaySection[] = await Promise.all(program.show.map(fileSection))
  if (program.run) {
    sections.push(await highlightedSection("Terminal", program.run, "bash", { prompt: true }))
  }
  if (program.answer !== undefined) {
    sections.push({ label: "Result", code: program.answer, wrappable: true })
  }

  const more = await Promise.all(program.more.map(fileSection))

  return (
    <div className="program-block">
      {sections.length > 0 ? <CodeFrame sections={sections} /> : null}
      {more.length > 0 ? (
        <details className="scene-whole">
          <summary>Show the whole program</summary>
          <CodeFrame sections={more} />
        </details>
      ) : null}
    </div>
  )
}
