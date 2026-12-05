// Checks the built site in out/ after `pnpm build`.
// No page may contain a long dash, an earlier release candidate, a numbered design record or a
// machine path. Pages other than the normative reference may not use internal words, and only the
// registered documentation pages may exist.
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs"
import { join, relative, resolve } from "node:path"
import { currentVersion } from "./site-version.mjs"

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

// The sitemap lists every built page, and robots.txt points to it.
const sitemap = existsSync(join(out, "sitemap.xml")) ? readFileSync(join(out, "sitemap.xml"), "utf8") : ""
const listed = new Set([...sitemap.matchAll(/<loc>https?:\/\/[^/<]+(\/[^<]*)?<\/loc>/g)].map((match) => match[1] || "/"))
for (const path of filesUnder(out).filter((file) => file.endsWith(".html"))) {
  const name = relative(out, path)
  if (name === "404.html" || name.startsWith("_")) continue
  if (/NEXT_REDIRECT;/.test(readFileSync(path, "utf8"))) continue // a redirect, such as /docs
  const route = name === "index.html" ? "/" : "/" + name.replace(/(?:\/index)?\.html$/, "")
  if (!listed.has(route)) fail("the sitemap does not list " + route)
}
const robots = existsSync(join(out, "robots.txt")) ? readFileSync(join(out, "robots.txt"), "utf8") : ""
if (!/^Sitemap: https?:\/\/\S+\/sitemap\.xml$/m.test(robots)) fail("robots.txt does not name the sitemap")

// The installer is published unchanged, with the current release as the latest.
const installer = join(out, "install.sh")
if (!existsSync(installer)) fail("missing install.sh")
else if (readFileSync(installer, "utf8") !== readFileSync(resolve(root, "../install/install.sh"), "utf8")) {
  fail("install.sh differs from site/install/install.sh")
}
const latest = join(out, "install", "latest")
if (!existsSync(latest)) fail("missing install/latest")
else if (readFileSync(latest, "utf8") !== currentVersion(root) + "\n") fail("install/latest does not name " + currentVersion(root))

// The files for language models: a Markdown copy of every page, each linked from
// llms.txt, with no program or aside fence, relative link, machine path or long dash left in it,
// and llms-full.txt holds every guide page and no reference page.
const { CURRENT_DOCS_VERSION, getDocGroups } = await import("../src/lib/docs-data.ts")
const site = (process.env.NEXT_PUBLIC_SITE_URL || "https://ravalang.org").replace(/\/$/, "")
const readOut = (name) => (existsSync(join(out, name)) ? readFileSync(join(out, name), "utf8") : (fail("missing " + name), ""))
const llms = readOut("llms.txt")
const full = readOut("llms-full.txt")
function plain(name, text) {
  if (/^\s*`{3,}(?:program|aside)\s*$/m.test(text)) fail(name + " still has a program or aside block")
  if (/\]\((?!https?:|mailto:)/.test(text)) fail(name + " has a link that is not an absolute address")
  if (/\/Users\/|\/private\/|\/home\//.test(text)) fail(name + " contains a machine path")
  for (const [label, pattern] of reference.test(name) ? everywhere : [...everywhere, ...authored]) {
    if (pattern.test(text)) fail(label + " appears in " + name)
  }
}
plain("llms.txt", llms)
plain("llms-full.txt", full)
for (const group of getDocGroups(CURRENT_DOCS_VERSION.id)) {
  for (const entry of group.entries) {
    const name = "docs/" + CURRENT_DOCS_VERSION.id + "/" + entry.slug + ".md"
    const address = site + "/" + name
    if (!existsSync(join(out, name))) fail("no Markdown copy " + name)
    else plain(name, readFileSync(join(out, name), "utf8"))
    if (!llms.includes("](" + address + ")")) fail("llms.txt does not link " + address)
    const copied = full.includes("This is the Markdown copy of " + address.replace(/\.md$/, "") + ",")
    if (group.id === "reference" && copied) fail("llms-full.txt contains the reference page " + entry.slug)
    if (group.id !== "reference" && (!copied || !full.includes("\n# " + entry.title + "\n"))) {
      fail("llms-full.txt leaves out " + entry.slug)
    }
  }
}

if (process.exitCode) process.exit(process.exitCode)
console.log("check:out: " + pages.length + " built files pass the writing and route checks")
