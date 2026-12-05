import {
  existsSync,
  mkdtempSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from "node:fs"
import { createHash } from "node:crypto"
import { join, resolve, relative } from "node:path"
import { tmpdir } from "node:os"
import { spawnSync } from "node:child_process"

const root = process.cwd()
const docsDataPath = resolve(root, "src/lib/docs-data.ts")
const docsData = readFileSync(docsDataPath, "utf8")

function fail(message) {
  console.error("verify:docs: " + message)
  process.exitCode = 1
}

function pass(message) {
  console.log("OK " + message)
}

function sha256(path) {
  return createHash("sha256").update(readFileSync(path)).digest("hex")
}

function filesUnder(dir) {
  if (!existsSync(dir)) return []
  const result = []
  for (const name of readdirSync(dir)) {
    const path = join(dir, name)
    const stat = statSync(path)
    if (stat.isDirectory()) result.push(...filesUnder(path))
    else result.push(path)
  }
  return result
}

function normalizeSpecForPublic(text) {
  return text.replaceAll(" \u2014 ", ": ").replaceAll("\u2014", ":")
}

function extractVersionMetadata() {
  const start = docsData.indexOf("export const DOCS_VERSIONS")
  const end = docsData.indexOf("] as const", start)
  if (start < 0 || end < 0) return []

  const block = docsData.slice(start, end + 10)
  return [...block.matchAll(
    /id:\s*"([^"]+)"[\s\S]*?languageVersion:\s*"([^"]+)"[\s\S]*?status:\s*"([^"]+)"[\s\S]*?contentRoot:\s*"([^"]+)"/g,
  )].map((match) => ({
    id: match[1],
    languageVersion: match[2],
    status: match[3],
    contentRoot: match[4],
  }))
}

function extractEntries() {
  const start = docsData.indexOf("const rawGroups")
  const end = docsData.indexOf("] as const", start)
  if (start < 0 || end < 0) return []

  const block = docsData.slice(start, end + 10)
  return [...block.matchAll(
    /slug:\s*"([^"]+)"[\s\S]*?source:\s*"([^"]+)"/g,
  )].map((match) => ({ slug: match[1], source: match[2] }))
}

const versions = extractVersionMetadata()
const entries = extractEntries()

if (versions.length === 0) fail("no documentation versions are registered")
if (versions.filter((version) => version.status === "current").length !== 1) {
  fail("exactly one documentation version must be current")
} else {
  pass("exactly one documentation version is current")
}

if (entries.length === 0) {
  fail("the documentation registry has no pages")
} else {
  const duplicateSlugs = entries
    .map((entry) => entry.slug)
    .filter((slug, index, all) => all.indexOf(slug) !== index)
  if (duplicateSlugs.length > 0) {
    fail("duplicate documentation slugs: " + [...new Set(duplicateSlugs)].join(", "))
  } else {
    pass(entries.length + " documentation slugs are unique")
  }
}

for (const version of versions) {
  const versionRoot = resolve(root, version.contentRoot)
  if (!existsSync(versionRoot)) {
    fail("missing version content root: " + version.contentRoot)
    continue
  }

  for (const entry of entries) {
    const path = resolve(versionRoot, entry.source)
    if (!path.startsWith(versionRoot + "/")) {
      fail("documentation source escapes version root: " + entry.source)
      continue
    }
    if (!existsSync(path)) fail("missing " + version.id + " source: " + entry.source)
  }
}
if (!process.exitCode) pass("every versioned documentation page has a source file")

const canonicalRoutes = new Set(["/docs"])
for (const version of versions) {
  canonicalRoutes.add("/docs/" + version.id)
  for (const entry of entries) {
    canonicalRoutes.add("/docs/" + version.id + "/" + entry.slug)
  }
}

for (const version of versions) {
  const versionRoot = resolve(root, version.contentRoot)
  for (const path of filesUnder(versionRoot).filter((path) => path.endsWith(".md"))) {
    const text = readFileSync(path, "utf8")
    for (const match of text.matchAll(/\]\((\/docs(?:\/[^)#\s]+)?)(?:#[^)]+)?\)/g)) {
      let href = match[1]
      if (href === "/docs") continue

      const rest = href.slice("/docs/".length)
      const first = rest.split("/")[0]
      const alreadyVersioned = versions.some((candidate) => candidate.id === first)
      if (!alreadyVersioned) href = "/docs/" + version.id + "/" + rest

      if (!canonicalRoutes.has(href)) {
        fail(relative(root, path) + " links to an unregistered route " + match[1])
      }
    }
  }
}
if (!process.exitCode) pass("documentation links resolve against their selected version")

const ownedTextExtensions = new Set([
  ".css", ".json", ".lark", ".md", ".mjs", ".toml", ".ts", ".tsx", ".txt",
])
const ignoredRoots = new Set([".git", ".next", "node_modules"])

function projectTextFiles(dir = root) {
  const result = []
  for (const name of readdirSync(dir)) {
    if (dir === root && ignoredRoots.has(name)) continue
    const path = join(dir, name)
    const stat = statSync(path)
    if (stat.isDirectory()) result.push(...projectTextFiles(path))
    else {
      const dot = name.lastIndexOf(".")
      const ext = dot >= 0 ? name.slice(dot) : ""
      if (ownedTextExtensions.has(ext)) result.push(path)
    }
  }
  return result
}

const emDash = "\u2014"
for (const path of projectTextFiles()) {
  const text = readFileSync(path, "utf8")
  if (text.includes(emDash)) fail("em dash is prohibited: " + relative(root, path))
}
if (!process.exitCode) pass("project-owned text contains no em dash character")

const publicPaths = [
  ...filesUnder(resolve(root, "content/versions")),
  ...filesUnder(resolve(root, "src/app")).filter((path) => /\.(?:ts|tsx)$/.test(path)),
  ...filesUnder(resolve(root, "src/components")).filter((path) => /\.(?:ts|tsx)$/.test(path)),
  resolve(root, "src/lib/docs-data.ts"),
].filter((path) => existsSync(path) && !/\.(?:ico|png|webp)$/.test(path))

const publicLeakPatterns = [
  ["internal planning reference", /\broadmap\b/i],
  ["implementation milestone", /\bM0[0-9](?:-[0-9A-Za-z./-]+)?\b/],
  ["local user path", /\/Users\//],
  ["session material", /learn-rava\/sessions|conversation\.raw|handoff/i],
  ["verification repository path", /verification\/qa/i],
  ["internal numbered design record", /\bdesign\s*[0-9]+\b/i],
  ["local source identity", /source commit|source snapshot|target\/m0[0-9]/i],
]

for (const path of publicPaths) {
  const text = readFileSync(path, "utf8")
  for (const [label, pattern] of publicLeakPatterns) {
    if (pattern.test(text)) fail(label + " appears in public source " + relative(root, path))
  }
}
if (!process.exitCode) pass("public documentation contains no internal project history")

const requiredBrandFiles = [
  "public/rava-mark.png",
  "src/app/icon.png",
  "src/app/apple-icon.png",
  "src/app/favicon.ico",
]
for (const path of requiredBrandFiles) {
  if (!existsSync(resolve(root, path))) fail("missing Rava brand asset: " + path)
}
if (!process.exitCode) pass("Rava mark and app icon assets are present")

const sourceFiles = filesUnder(resolve(root, "src")).filter((path) => /\.(?:ts|tsx)$/.test(path))
for (const path of sourceFiles) {
  if (/<select(?:\s|>)/.test(readFileSync(path, "utf8"))) {
    fail("native select element found in " + relative(root, path))
  }
}
const versionSelector = readFileSync(resolve(root, "src/components/docs/VersionSelector.tsx"), "utf8")
if (!versionSelector.includes('from "@/components/ui/select"')) {
  fail("documentation version selector must use the shared Radix Select component")
} else if (!process.exitCode) {
  pass("select controls use the shared Radix component")
}

const highlighterSource = readFileSync(resolve(root, "src/lib/shiki-highlight.ts"), "utf8")
const grammarSource = readFileSync(resolve(root, "src/lib/rava-highlight.mjs"), "utf8")
if (
  !highlighterSource.includes("createHighlighter") ||
  !highlighterSource.includes("codeToTokensWithThemes") ||
  !highlighterSource.includes("highlightRava(code)") ||
  !grammarSource.includes("editors/zed-rava/languages/rava/highlights.scm") ||
  existsSync(resolve(root, "src/lib/rava-textmate.ts"))
) {
  fail("Rava highlighting must use the shared Zed grammar; Shiki handles other languages")
} else if (!process.exitCode) {
  pass("Rava uses the shared Zed grammar; other languages retain Shiki")
}

const sibling = resolve(root, "../rava-m08")
if (existsSync(sibling)) {
  const currentVersion = versions.find((version) => version.status === "current")
  if (!currentVersion) {
    fail("current documentation version unavailable for source checks")
  } else {
    const versionRoot = resolve(root, currentVersion.contentRoot)
    const exactPairs = [
      ["docs/spec/v0.1/grammar.lark", "reference/grammar.lark"],
      ["docs/spec/v0.1/CONFORMANCE.md", "reference/conformance.md"],
    ]
    for (const [upstream, local] of exactPairs) {
      const upstreamPath = resolve(sibling, upstream)
      const localPath = resolve(versionRoot, local)
      if (!existsSync(upstreamPath) || !existsSync(localPath)) {
        fail("missing canonical reference pair: " + local)
      } else if (sha256(upstreamPath) !== sha256(localPath)) {
        fail("canonical reference drift: " + local)
      }
    }

    const upstreamSpec = readFileSync(resolve(sibling, "docs/spec/v0.1/SPECIFICATION.md"), "utf8")
    const publicSpec = readFileSync(resolve(versionRoot, "reference/specification.md"), "utf8")
    if (normalizeSpecForPublic(upstreamSpec) !== publicSpec) {
      fail("public specification differs from the canonical contract beyond punctuation normalization")
    }

    const publicDecisions = readFileSync(resolve(versionRoot, "reference/decisions.md"), "utf8")
    for (let index = 1; index <= 25; index += 1) {
      const id = "D" + String(index).padStart(2, "0")
      if (!publicDecisions.includes("## " + id + ":")) {
        fail("public decision record is missing " + id)
      }
    }

    const upstreamLibrary = readFileSync(resolve(sibling, "docs/spec/v0.1/LIBRARY.md"), "utf8")
    const publicLibrary = readFileSync(resolve(versionRoot, "reference/library.md"), "utf8")
    const sectionHeadings = [...upstreamLibrary.matchAll(/^##\s+\d+\.\s+(.+)$/gm)].map((match) => match[1])
    for (const heading of sectionHeadings) {
      if (!publicLibrary.includes(heading)) fail("public library is missing section: " + heading)
    }

    const compiler = [
      resolve(sibling, "target/release/rava"),
      resolve(sibling, "target/debug/rava"),
    ].find((path) => existsSync(path))

    if (compiler) {
      const versionResult = spawnSync(compiler, ["--version"], { encoding: "utf8" })
      const versionText = (versionResult.stdout + versionResult.stderr).trim()
      if (versionResult.status !== 0 || !versionText.startsWith("rava " + currentVersion.id)) {
        fail("local compiler identity does not match documentation version " + currentVersion.id)
      }

      const help = spawnSync(compiler, ["--help"], { encoding: "utf8" })
      const helpText = help.stdout + help.stderr
      for (const command of ["check", "build", "run", "explain", "reference", "primitives", "parse", "format", "lock"]) {
        if (!new RegExp("rava " + command + "\\b").test(helpText)) {
          fail("compiler help is missing documented command: " + command)
        }
      }
      if (/rava compile\b/.test(helpText)) fail("obsolete rava compile command is exposed")

      const homepageSource = readFileSync(resolve(root, "src/app/page.tsx"), "utf8")
      const heroMatch = homepageSource.match(/const heroCode = \x60([\s\S]*?)\x60/)
      if (!heroMatch) {
        fail("homepage Rava program could not be extracted")
      } else {
        const tempDir = mkdtempSync(join(tmpdir(), "rava-docs-hero-"))
        const heroPath = join(tempDir, "volume.rava")
        try {
          writeFileSync(heroPath, heroMatch[1])
          const check = spawnSync(compiler, ["check", heroPath], { encoding: "utf8" })
          const run = spawnSync(compiler, ["run", heroPath], { encoding: "utf8", timeout: 30000 })
          if (check.status !== 0) fail("homepage program fails rava check: " + check.stderr.trim())
          if (run.status !== 0) fail("homepage program does not run: " + run.stderr.trim())
          if (run.stdout.trim() !== "42") fail("homepage program returned " + JSON.stringify(run.stdout.trim()) + ", expected 42")
        } finally {
          rmSync(tempDir, { recursive: true, force: true })
        }
      }

      const tutorialCases = [
        ["../learn-rava/tutorial/01_answer.rava", "learn/01-first-program.md", "42"],
        ["../learn-rava/tutorial/02_roles_and_calls.rava", "learn/02-roles-and-calls.md", "465"],
        ["../learn-rava/tutorial/03_decisions_and_bounds.rava", "learn/03-decisions.md", "30"],
        ["../learn-rava/tutorial/04_records_and_pipelines.rava", "learn/04-records-and-pipelines.md", "180"],
      ]

      for (const [tutorialSource, lesson, expected] of tutorialCases) {
        const tutorialPath = resolve(root, tutorialSource)
        const lessonPath = resolve(versionRoot, lesson)
        if (!existsSync(tutorialPath) || !existsSync(lessonPath)) {
          fail("missing Learn Rava verification source: " + tutorialSource)
          continue
        }

        const source = readFileSync(tutorialPath, "utf8").trim()
        const lessonText = readFileSync(lessonPath, "utf8")
        const fence = lessonText.match(/\x60\x60\x60rava\n([\s\S]*?)\n\x60\x60\x60/)
        if (!fence || fence[1].trim() !== source) {
          fail(lesson + " does not reproduce " + tutorialSource + " exactly")
          continue
        }

        const check = spawnSync(compiler, ["check", tutorialPath], { encoding: "utf8" })
        const run = spawnSync(compiler, ["run", tutorialPath], { encoding: "utf8", timeout: 30000 })
        if (check.status !== 0) fail(tutorialSource + " fails rava check: " + check.stderr.trim())
        if (run.status !== 0) fail(tutorialSource + " does not run: " + run.stderr.trim())
        if (run.stdout.trim() !== expected) {
          fail(tutorialSource + " returned " + JSON.stringify(run.stdout.trim()) + ", expected " + expected)
        }
      }

      if (!process.exitCode) pass("compiler-backed homepage and Learn Rava programs pass")
    } else {
      console.log("SKIP local Rava compiler unavailable; execution checks skipped")
    }
  }
} else {
  console.log("SKIP sibling rava-m08 checkout unavailable; canonical source checks skipped")
}

if (process.exitCode) process.exit(process.exitCode)
console.log("verify:docs: all checks passed")
