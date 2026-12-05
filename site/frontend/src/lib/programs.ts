import "server-only"

import { readFileSync } from "node:fs"
import path from "node:path"

// A ```program block in a lesson names real files and the command that ran them:
//
//   in: think-01                        folder under the version's programs/
//   show: expenses.rava                 a file, shown whole from its first line (repeatable)
//   show: forgotten-field.rava lines 14-20
//                                       a file shown whole, opening on lines 14 to 20
//   run: rava run expenses.rava         the command, run inside the folder
//   answer: expenses.run.txt            Rava's captured answer to that command
//
// scripts/check-programs.mjs reruns every command and compares the answers.

export type ProgramFocus = { from: number; through: number }

export type ProgramShow = { name: string; focus?: ProgramFocus }

export type ProgramSpec = {
  folder: string
  show: ProgramShow[]
  run?: string
  answer?: string
}

export type ProgramFile = { name: string; text: string; focus?: ProgramFocus }

export type Program = {
  show: ProgramFile[]
  run?: string
  answer?: string
}

function parseShow(value: string): ProgramShow {
  const match = /^(\S+)(?:\s+lines\s+(\d+)-(\d+))?$/.exec(value)
  if (!match) throw new Error(`Unreadable show line: ${value}`)
  const [, name, from, through] = match
  if (!from) return { name }
  const focus = { from: Number(from), through: Number(through) }
  if (focus.from < 1 || focus.through < focus.from) throw new Error(`Unreadable line range: ${value}`)
  return { name, focus }
}

export function parseProgramSpec(text: string): ProgramSpec {
  const spec: ProgramSpec = { folder: "", show: [] }
  for (const line of text.split("\n")) {
    const match = /^\s*(in|show|run|answer):\s*(.+?)\s*$/.exec(line)
    if (!match) {
      if (line.trim()) throw new Error(`Unreadable program line: ${line}`)
      continue
    }
    const [, key, value] = match
    if (key === "in") spec.folder = value
    else if (key === "show") spec.show.push(parseShow(value))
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
    show: spec.show.map(({ name, focus }) => {
      const text = read(name)
      if (focus && focus.through > text.split("\n").length) {
        throw new Error(`${spec.folder}/${name} has no line ${focus.through}`)
      }
      return { name, text, focus }
    }),
    run: spec.run,
    answer: spec.answer ? read(spec.answer) : undefined,
  }
}
