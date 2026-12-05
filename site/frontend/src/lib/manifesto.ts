import "server-only"

import { readFileSync } from "node:fs"
import path from "node:path"

export type Manifesto = {
  title: string
  sentence: string
  paragraphs: string[]
}

function loadManifesto(): Manifesto {
  const text = readFileSync(path.join(process.cwd(), "content", "why.md"), "utf8")
  const blocks = text.trim().split(/\n\n+/)
  const title = blocks[0].replace(/^#\s+/, "")
  const sentence = blocks[1].replace(/^\*(.*)\*$/, "$1")
  return { title, sentence, paragraphs: blocks.slice(2) }
}

export const MANIFESTO = loadManifesto()
