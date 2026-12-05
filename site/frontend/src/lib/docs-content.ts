import "server-only"

import { readFile } from "node:fs/promises"
import path from "node:path"
import { getDocsVersion, type DocEntry } from "@/lib/docs-data"

const contentRoot = path.join(process.cwd(), "content", "versions")

export type TocItem = {
  id: string
  title: string
  level: 2 | 3
}

export function slugifyHeading(value: string) {
  return value
    .toLowerCase()
    .replace(/\[(.*?)\]\([^)]*\)/g, "$1")
    .replace(/[`*_~]/g, "")
    .replace(/&amp;/g, "and")
    .replace(/[^\p{L}\p{N}\s-]/gu, "")
    .trim()
    .replace(/\s+/g, "-")
    .replace(/-+/g, "-")
}

function plainHeading(value: string) {
  return value
    .replace(/\[(.*?)\]\([^)]*\)/g, "$1")
    .replace(/[`*_~]/g, "")
    .trim()
}

export function extractTableOfContents(markdown: string): TocItem[] {
  const items: TocItem[] = []
  const seen = new Map<string, number>()

  for (const line of markdown.split("\n")) {
    const match = /^(##|###)\s+(.+?)\s*$/.exec(line)
    if (!match) continue

    const title = plainHeading(match[2])
    const base = slugifyHeading(title) || "section"
    const count = seen.get(base) ?? 0
    seen.set(base, count + 1)

    items.push({
      id: count === 0 ? base : `${base}-${count}`,
      title,
      level: match[1].length as 2 | 3,
    })
  }

  return items
}

export async function getDocMarkdown(entry: DocEntry) {
  const version = getDocsVersion(entry.version)
  if (!version) throw new Error(`Unknown documentation version: ${entry.version}`)

  const versionRoot = path.join(contentRoot, version.id)
  const absolutePath = path.join(versionRoot, entry.source)
  const boundary = versionRoot + path.sep

  if (!absolutePath.startsWith(boundary)) {
    throw new Error("Documentation source escapes its version directory: " + entry.source)
  }

  const raw = await readFile(absolutePath, "utf8")

  if (entry.source.endsWith(".lark")) {
    return `# Rava ${version.languageVersion} grammar

This is the surface grammar for Rava ${version.languageVersion}. Use it together with the [language specification](/docs/${version.id}/reference/specification), which defines typing, evaluation, and the rest of the semantic contract.

\`\`\`lark
${raw.trimEnd()}
\`\`\`
`
  }

  return raw
}
