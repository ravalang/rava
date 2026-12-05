// Checks the built site in out/ after `pnpm build`.
// No page may contain a long dash, an earlier release candidate, a numbered design record or a
// machine path. Pages other than the normative reference may not use internal words, and only the
// registered documentation pages may exist.
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs"
import { join, relative, resolve } from "node:path"

const root = process.cwd()
const out = resolve(root, "out")

function fail(message) {
  console.error("check:out: " + message)
  process.exitCode = 1
}

function filesUnder(dir) {
  const result = []
  for (const name of readdirSync(dir)) {
    const path = join(dir, name)
    if (statSync(path).isDirectory()) result.push(...filesUnder(path))
    else result.push(path)
  }
  return result
}

if (!existsSync(out)) {
  console.error("check:out: run `pnpm build` first")
  process.exit(1)
}

const pages = filesUnder(out).filter((path) => /\.(?:html|txt)$/.test(path))
const reference = /^docs\/[^/]+\/reference\//

const everywhere = [
  ["a long dash", /\u2014/],
  ["an earlier release candidate", /\brc-6\b/i],
  ["a numbered design record", /\bdesign\s*[0-9]+\b/i],
  ["a machine path", /\/Users\/|\/private\/tmp\//],
]
const authored = [
  ["an internal role", /\bowners?\b/i],
  ["internal release work", /\bqualification\b/i],
]

function visibleText(html) {
  return html
    .replace(/<script[\s\S]*?<\/script>/g, " ")
    .replace(/<style[\s\S]*?<\/style>/g, " ")
    .replace(/<[^>]+>/g, " ")
    .replace(/&[a-z]+;|&#[0-9]+;/g, " ")
}

for (const path of pages) {
  const name = relative(out, path)
  if (!name.endsWith(".html")) continue
  const text = visibleText(readFileSync(path, "utf8"))
  for (const [label, pattern] of everywhere) {
    if (pattern.test(text)) fail(label + " appears on " + name)
  }
  if (reference.test(name)) continue
  for (const [label, pattern] of authored) {
    if (pattern.test(text)) fail(label + " appears on " + name)
  }
}

const registry = readFileSync(resolve(root, "src/lib/docs-data.ts"), "utf8")
const slugs = new Set([...registry.matchAll(/slug:\s*"([^"]+)"/g)].map((match) => match[1]))
const versions = [...registry.matchAll(/\bid:\s*"([^"]+)",\s*\n\s*label:/g)].map((match) => match[1])
for (const version of versions) {
  const docsRoot = join(out, "docs", version)
  if (!existsSync(docsRoot)) {
    fail("no documentation was built for " + version)
    continue
  }
  for (const path of filesUnder(docsRoot).filter((file) => file.endsWith(".html"))) {
    const slug = relative(docsRoot, path).replace(/(?:\/index)?\.html$/, "")
    if (slug === "index" || slug === "") continue
    if (!slugs.has(slug)) fail("an unregistered page was built: docs/" + version + "/" + slug)
  }
}

for (const page of ["index.html", "why.html", "glance.html"]) {
  if (!existsSync(join(out, page))) fail("missing " + page)
}

if (process.exitCode) process.exit(process.exitCode)
console.log("check:out: " + pages.length + " built files pass the writing and route checks")
