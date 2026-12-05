// Checks the ```program blocks in the documentation (see src/lib/programs.ts).
// Every block names files that exist under its version's programs/ folder, and every focused line
// range lies inside its file. With a `rava`
// compiler of the same release, each command runs again inside its folder and its answer must
// equal the captured file. Rava prints the full path of a file it reads through a manifest, so
// the folder's own path is removed before answers are compared or captured.
// `--capture` writes the answers instead of comparing them.
import { existsSync, readFileSync, readdirSync, statSync, writeFileSync } from "node:fs"
import { join, relative, resolve } from "node:path"
import { spawnSync } from "node:child_process"

const root = process.cwd()
const capture = process.argv.includes("--capture")
// `--only tour/values.md` checks one page (or every page under a folder) and the program folders it uses.
const onlyAt = process.argv.indexOf("--only")
const only = onlyAt >= 0 ? process.argv[onlyAt + 1] : undefined
const versionsRoot = resolve(root, "content/versions")

function fail(message) {
  console.error("check:programs: " + message)
  process.exitCode = 1
}

function filesUnder(dir) {
  if (!existsSync(dir)) return []
  const result = []
  for (const name of readdirSync(dir)) {
    const path = join(dir, name)
    if (statSync(path).isDirectory()) result.push(...filesUnder(path))
    else result.push(path)
  }
  return result
}

function blocksIn(markdown) {
  const blocks = []
  let current
  for (const line of markdown.split("\n")) {
    if (current) {
      if (line.trim() === "```") {
        blocks.push(current.join("\n"))
        current = undefined
      } else {
        current.push(line)
      }
    } else if (line.trim() === "```program") {
      current = []
    }
  }
  if (current) fail("a program block is never closed")
  return blocks
}

// `show: FILE` or `show: FILE lines A-B`, where the display opens on lines A to B.
function parse(text) {
  const spec = { folder: "", show: [], ranges: [] }
  for (const line of text.split("\n")) {
    const match = /^\s*(in|show|run|answer):\s*(.+?)\s*$/.exec(line)
    if (!match) {
      if (line.trim()) fail("unreadable program line: " + line)
      continue
    }
    const [, key, value] = match
    if (key === "in") spec.folder = value
    else if (key === "show") {
      const shown = /^(\S+)(?:\s+lines\s+(\d+)-(\d+))?$/.exec(value)
      if (!shown) {
        fail("unreadable show line: " + value)
        continue
      }
      spec.show.push(shown[1])
      if (shown[2]) spec.ranges.push([shown[1], Number(shown[2]), Number(shown[3])])
    } else spec[key] = value
  }
  return spec
}

const compiler = process.env.RAVA || "rava"
const identity = (() => {
  const result = spawnSync(compiler, ["--version"], { encoding: "utf8" })
  return result.error || result.status !== 0 ? undefined : (result.stdout + result.stderr).trim()
})()
if (!identity) {
  if (capture) fail("--capture needs a rava compiler")
  console.log("SKIP no rava compiler; the captured answers were not rerun")
}

let blocks = 0
let ran = 0
for (const version of readdirSync(versionsRoot)) {
  const versionRoot = join(versionsRoot, version)
  if (!statSync(versionRoot).isDirectory()) continue
  const programsRoot = join(versionRoot, "programs")
  const mentioned = new Map()
  const tops = new Set()

  const pages = filesUnder(versionRoot).filter((path) => path.endsWith(".md"))
  for (const page of pages.filter((path) => !only || relative(versionRoot, path).startsWith(only))) {
    for (const text of blocksIn(readFileSync(page, "utf8"))) {
      blocks++
      const spec = parse(text)
      const where = relative(root, page)
      const folder = join(programsRoot, spec.folder)
      if (!spec.folder || !existsSync(folder)) {
        fail(where + " names a missing program folder " + spec.folder)
        continue
      }
      tops.add(join(programsRoot, spec.folder.split("/")[0]))
      const names = mentioned.get(folder) ?? new Set()
      mentioned.set(folder, names)
      for (const [name, from, through] of spec.ranges) {
        const path = join(folder, name)
        const count = existsSync(path) ? readFileSync(path, "utf8").replace(/\n$/, "").split("\n").length : 0
        if (from < 1 || through < from || through > count) {
          fail(where + " opens " + spec.folder + "/" + name + " on lines " + from + "-" + through + ", outside the file")
        }
      }
      for (const name of [...spec.show, spec.answer].filter(Boolean)) {
        names.add(name)
        if (!capture || name !== spec.answer) {
          if (!existsSync(join(folder, name))) fail(where + " names a missing file " + spec.folder + "/" + name)
        }
      }
      if (Boolean(spec.run) !== Boolean(spec.answer)) fail(where + " has a command without an answer, or the reverse")
      if (!spec.run) continue
      for (const word of spec.run.split(" ")) names.add(word)

      if (!identity) continue
      if (!identity.startsWith("rava " + version + " ")) {
        fail("the compiler is " + identity + ", but " + where + " belongs to " + version)
        continue
      }
      const [command, ...args] = spec.run.split(" ")
      if (command !== "rava") {
        fail(where + " runs " + command + " instead of rava")
        continue
      }
      const result = spawnSync(compiler, args, {
        cwd: folder,
        encoding: "utf8",
        env: { ...process.env, NO_COLOR: "1" },
        timeout: 120000,
      })
      // Trailing blank lines are dropped, so every answer ends with exactly one newline.
      const answer = (result.stdout + result.stderr).replaceAll(folder + "/", "").replace(/\n+$/, "") + "\n"
      const answerPath = join(folder, spec.answer)
      if (capture) writeFileSync(answerPath, answer)
      else if (readFileSync(answerPath, "utf8") !== answer) {
        fail(where + ": `" + spec.run + "` in " + spec.folder + " no longer answers what " + spec.answer + " shows")
      }
      ran++
    }
  }

  // Every file under programs/ is shown, run, a module of a manifest in its folder, or inside a
  // folder that a launch policy used by a command grants (`root = "reports"`).
  const checked = only ? [...tops].flatMap((top) => filesUnder(top)) : filesUnder(programsRoot)
  for (const path of checked) {
    const owner = [...mentioned.keys()]
      .filter((folder) => path.startsWith(folder + "/"))
      .sort((a, b) => b.length - a.length)[0]
    if (!owner) {
      fail("programs file belongs to no page: " + relative(root, path))
      continue
    }
    const name = relative(owner, path)
    const names = mentioned.get(owner)
    if (names.has(name)) continue
    const tomls = readdirSync(owner).filter((file) => file.endsWith(".toml") && names.has(file))
    const texts = tomls.map((file) => readFileSync(join(owner, file), "utf8"))
    const mapped = texts.some((text) => text.includes('"' + name + '"'))
    const granted = texts.some((text) =>
      [...text.matchAll(/^root\s*=\s*"([^"]+)"/gm)].some((match) => name.startsWith(match[1].replace(/^\.\//, "") + "/")))
    if (!mapped && !granted) fail("programs file belongs to no page: " + relative(root, path))
  }
  for (const path of checked.filter((file) => file.endsWith(".txt"))) {
    if (/\/Users\/|\/private\/|\/tmp\/|\/home\//.test(readFileSync(path, "utf8"))) {
      fail(relative(root, path) + " contains a machine path")
    }
  }
}

if (process.exitCode) process.exit(process.exitCode)
console.log("check:programs: " + blocks + " program blocks" + (identity ? ", " + ran + " commands rerun on " + identity : ""))
