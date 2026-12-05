import "server-only"

import { readFileSync } from "node:fs"
import path from "node:path"

// A ```program block in a lesson names real files and the command that ran them:
//
//   in: think-01                      folder under the version's programs/
//   show: expenses.rava               a file shown in full (repeatable)
//   more: forgotten-field.rava        a file shown behind "Show the whole program" (repeatable)
//   run: rava run expenses.rava       the command, run inside the folder
//   answer: expenses.run.txt          Rava's captured answer to that command
//
// scripts/check-programs.mjs reruns every command and compares the answers.

export type ProgramSpec = {
  folder: string
  show: string[]
  more: string[]
  run?: string
  answer?: string
}

export type ProgramFile = { name: string; text: string }

export type Program = {
  show: ProgramFile[]
  more: ProgramFile[]
  run?: string
  answer?: string
}

export function parseProgramSpec(text: string): ProgramSpec {
  const spec: ProgramSpec = { folder: "", show: [], more: [] }
  for (const line of text.split("\n")) {
    const match = /^\s*(in|show|more|run|answer):\s*(.+?)\s*$/.exec(line)
    if (!match) {
      if (line.trim()) throw new Error(`Unreadable program line: ${line}`)
      continue
    }
    const [, key, value] = match
    if (key === "in") spec.folder = value
    else if (key === "show") spec.show.push(value)
    else if (key === "more") spec.more.push(value)
    else if (key === "run") spec.run = value
    else spec.answer = value
  }
  if (!spec.folder) throw new Error("A program block needs `in:`")
  if (Boolean(spec.run) !== Boolean(spec.answer)) {
    throw new Error("A program block needs both `run:` and `answer:`, or neither")
  }
  return spec
}

export function loadProgram(contentRoot: string, text: string): Program {
  const spec = parseProgramSpec(text)
  const folder = path.join(process.cwd(), contentRoot, "programs", spec.folder)
  const read = (name: string) => readFileSync(path.join(folder, name), "utf8").replace(/\n$/, "")
  return {
    show: spec.show.map((name) => ({ name, text: read(name) })),
    more: spec.more.map((name) => ({ name, text: read(name) })),
    run: spec.run,
    answer: spec.answer ? read(spec.answer) : undefined,
  }
}
