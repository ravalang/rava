import { CodeFrame, type DisplaySection } from "@/components/docs/CodeFrame"
import { highlightedSection } from "@/components/docs/CodeBlock"
import { getDocsVersion } from "@/lib/docs-data"
import { loadProgram, type ProgramFile } from "@/lib/programs"

async function fileSection(file: ProgramFile): Promise<DisplaySection> {
  if (file.name.endsWith(".toml")) {
    return highlightedSection("Config", file.text, "toml", { meta: file.name })
  }
  if (!file.name.endsWith(".rava")) {
    return highlightedSection("Text", file.text, "text", { meta: file.name, lineNumbers: true, focus: file.focus })
  }
  return highlightedSection("Code", file.text, "rava", {
    meta: file.name,
    lineNumbers: true,
    focus: file.focus,
  })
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

  return (
    <div className="program-block">
      <CodeFrame sections={sections} />
    </div>
  )
}
