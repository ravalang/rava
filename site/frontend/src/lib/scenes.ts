import "server-only"

import { readFileSync } from "node:fs"
import path from "node:path"
import data from "../../content/scenes/scenes.json"

export type SceneTheme = { id: string; title: string }

type ScenePartSource = {
  file: string
  from: string
  through: string
  command: string
  output: string
}

type SceneSource = {
  id: string
  theme: string
  meaning: string
  note: string
  parts: ScenePartSource[]
}

export type ScenePart = {
  name: string
  /** The whole program, shown in one display that opens on the focused lines. */
  code: string
  focus: { from: number; through: number }
  command: string
  answer: string
}

export type Scene = {
  id: string
  theme: SceneTheme
  meaning: string
  note: string
  parts: ScenePart[]
}

const root = process.cwd()

export const SCENE_RELEASE: string = data.release
export const SCENE_THEMES: SceneTheme[] = data.themes

function readText(file: string) {
  return readFileSync(path.join(root, file), "utf8")
}

function loadPart(sceneId: string, part: ScenePartSource): ScenePart {
  const whole = readText(part.file).replace(/\n$/, "")
  const lines = whole.split("\n")
  const start = lines.findIndex((line) => line.trim().startsWith(part.from))
  const end = lines.findIndex((line, index) => index >= start && line.trim().startsWith(part.through))
  if (start < 0 || end < 0) {
    throw new Error(`Scene ${sceneId} shows lines that are not in ${part.file}`)
  }

  return {
    name: path.basename(part.file),
    code: whole,
    focus: { from: start + 1, through: end + 1 },
    command: part.command,
    answer: readText(part.output).replace(/\n$/, ""),
  }
}

function loadScene(source: SceneSource): Scene {
  const theme = SCENE_THEMES.find((candidate) => candidate.id === source.theme)
  if (!theme) throw new Error(`Scene ${source.id} names an unknown theme`)

  return {
    id: source.id,
    theme,
    meaning: source.meaning,
    note: source.note,
    parts: source.parts.map((part) => loadPart(source.id, part)),
  }
}

export const SCENES: Scene[] = (data.scenes as SceneSource[]).map(loadScene)

export function getScene(id: string) {
  const scene = SCENES.find((candidate) => candidate.id === id)
  if (!scene) throw new Error(`Unknown scene ${id}`)
  return scene
}

export const HOME_SCENES: Scene[] = data.home.map(getScene)
