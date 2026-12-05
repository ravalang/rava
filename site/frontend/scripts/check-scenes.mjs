// Checks the scenes shown on the home page, /glance and /why.
// Every scene part names a real program, the lines it shows, the command that runs it and the
// captured answer. With a `rava` compiler available, each command runs again and its answer must
// equal the captured file. `--capture` writes the answers instead of comparing them.
import { existsSync, readFileSync, readdirSync, writeFileSync } from "node:fs"
import { basename, dirname, relative, resolve } from "node:path"
import { spawnSync } from "node:child_process"

const root = process.cwd()
const capture = process.argv.includes("--capture")
const data = JSON.parse(readFileSync(resolve(root, "content/scenes/scenes.json"), "utf8"))

function fail(message) {
  console.error("check:scenes: " + message)
  process.exitCode = 1
}

function focusedLines(source, from, through) {
  const lines = source.replace(/\n$/, "").split("\n")
  const start = lines.findIndex((line) => line.trim().startsWith(from))
  if (start < 0) return undefined
  const end = lines.findIndex((line, index) => index >= start && line.trim().startsWith(through))
  if (end < 0) return undefined
  return { firstLine: start + 1, lines: lines.slice(start, end + 1) }
}

const themes = new Set(data.themes.map((theme) => theme.id))
const ids = new Set()
const usedFiles = new Set()

for (const scene of data.scenes) {
  if (ids.has(scene.id)) fail("duplicate scene " + scene.id)
  ids.add(scene.id)
  if (!themes.has(scene.theme)) fail(scene.id + " names an unknown theme " + scene.theme)
  for (const part of scene.parts) {
    const file = resolve(root, part.file)
    const output = resolve(root, part.output)
    usedFiles.add(file)
    usedFiles.add(output)
    if (!existsSync(file)) {
      fail(scene.id + " names a missing program " + part.file)
      continue
    }
    if (!part.command.endsWith(" " + basename(part.file))) {
      fail(scene.id + " runs a command that does not name " + basename(part.file))
    }
    if (!focusedLines(readFileSync(file, "utf8"), part.from, part.through)) {
      fail(scene.id + " shows lines that are not in " + part.file)
    }
    if (!capture && !existsSync(output)) fail(scene.id + " has no captured answer " + part.output)
    if (existsSync(output) && /\/Users\/|\/private\/|\/tmp\/|\/home\//.test(readFileSync(output, "utf8"))) {
      fail(part.output + " contains a machine path")
    }
  }
}

if (data.scenes.length !== 15) fail("the gallery has " + data.scenes.length + " scenes, not 15")
if (data.home.length !== 8) fail("the home page shows " + data.home.length + " scenes, not 8")
for (const id of data.home) if (!ids.has(id)) fail("the home page names an unknown scene " + id)

const sceneDir = resolve(root, "content/scenes")
for (const name of readdirSync(sceneDir)) {
  if (name === "scenes.json") continue
  if (!usedFiles.has(resolve(sceneDir, name))) fail("content/scenes/" + name + " belongs to no scene")
}

const compiler = process.env.RAVA || "rava"
const version = spawnSync(compiler, ["--version"], { encoding: "utf8" })
if (version.error || version.status !== 0) {
  if (capture) fail("--capture needs a rava compiler")
  console.log("SKIP no rava compiler; the captured answers were not rerun")
} else {
  const identity = (version.stdout + version.stderr).trim()
  if (!identity.startsWith("rava " + data.release + " ")) {
    fail("the compiler is " + identity + ", but the scenes are captured from " + data.release)
  } else {
    let ran = 0
    for (const scene of data.scenes) {
      for (const part of scene.parts) {
        const file = resolve(root, part.file)
        if (!existsSync(file)) continue
        const [command, ...args] = part.command.split(" ")
        if (command !== "rava") {
          fail(scene.id + " runs " + command + " instead of rava")
          continue
        }
        const result = spawnSync(compiler, args, {
          cwd: dirname(file),
          encoding: "utf8",
          env: { ...process.env, NO_COLOR: "1" },
          timeout: 60000,
        })
        const answer = result.stdout + result.stderr
        const output = resolve(root, part.output)
        if (capture) {
          writeFileSync(output, answer)
        } else if (readFileSync(output, "utf8") !== answer) {
          fail(scene.id + ": `" + part.command + "` no longer answers what " + relative(root, output) + " shows")
        }
        ran++
      }
    }
    console.log((capture ? "captured " : "OK reran ") + ran + " scene commands on " + identity)
  }
}

if (process.exitCode) process.exit(process.exitCode)
console.log("check:scenes: all " + data.scenes.length + " scenes are real programs with current answers")
