// Writes the files for language models into out/ after `next build`:
//
//   out/llms.txt                         the summary, "Rava in brief" and a link to every page
//   out/llms-full.txt                    the summary, the brief and every guide page in full
//   out/docs/<version>/<slug>.md         a Markdown copy of every page of the current version
//
// Everything comes from src/lib/docs-data.ts and content/, so the files always match the pages.
// A ```program block becomes the files it shows and a terminal block with the command and Rava's
// captured answer, an ```aside becomes a quote headed by its title, and every link becomes an
// absolute address, pointing at a page's Markdown copy where there is one.
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs"
import { dirname, join, resolve } from "node:path"
import { CURRENT_DOCS_VERSION, getDocGroups } from "../src/lib/docs-data.ts"

const root = process.cwd()
const site = (process.env.NEXT_PUBLIC_SITE_URL || "https://ravalang.org").replace(/\/$/, "")
const out = resolve(root, "out")
const version = CURRENT_DOCS_VERSION
const versionRoot = resolve(root, version.contentRoot)
const groups = getDocGroups(version.id)
const entries = groups.flatMap((group) => group.entries)
const guides = groups.filter((group) => group.id !== "reference").flatMap((group) => group.entries)

export const SUMMARY =
  "Rava is a programming language shaped like the way people state a rule, a decision or a process, and exact enough to run it. " +
  "Numbers are exact decimals, every case of a choice must be handled, failures are values, rules can be named and required, " +
  "and a program touches files, the network or the terminal only when it is given the authority to. " +
  `Programs compile to native executables. These files describe Rava ${version.languageVersion}, release ${version.label}, ` +
  "which runs on macOS on Apple silicon."

const pageUrl = (slug) => `${site}/docs/${version.id}/${slug}`
const markdownUrl = (slug) => pageUrl(slug) + ".md"

// The same routes as src/lib/docs-links.ts, so a link goes where it goes on the page.
const sourceRoutes = new Map([
  ["specification.md", "reference/specification"],
  ["library.md", "reference/library"],
  ["grammar.lark", "reference/grammar"],
  ...entries.map((entry) => [entry.source.split("/").at(-1).toLowerCase(), entry.slug]),
])
const slugs = new Set(entries.map((entry) => entry.slug))

function absolute(href, slug) {
  if (/^(https?:|mailto:)/i.test(href)) return href
  if (href.startsWith("#")) return markdownUrl(slug) + href
  const [path, hash] = href.split("#", 2)
  const anchor = hash ? "#" + hash : ""
  if (path === "/docs") return `${site}/docs/${version.id}`
  if (path.startsWith("/docs/")) {
    let rest = path.slice("/docs/".length)
    if (rest.startsWith(version.id + "/")) rest = rest.slice(version.id.length + 1)
    return slugs.has(rest) ? markdownUrl(rest) + anchor : site + path + anchor
  }
  if (path.startsWith("/")) return site + path + anchor
  const lower = path.replace(/\\/g, "/").toLowerCase()
  if (/examples\/|docs\/design\/|verification\/|roadmap|implementation\//.test(lower)) return undefined
  const routed = sourceRoutes.get(lower.split("/").at(-1))
  return routed ? markdownUrl(routed) + anchor : undefined
}

// Rewrites the links of one line of prose, leaving code spans alone. A link that leads nowhere
// public keeps its text, as it does on the page.
function rewriteLinks(line, slug) {
  return line
    .split(/(`+[^`]*`+)/)
    .map((part, index) =>
      index % 2 === 1
        ? part
        : part.replace(/(!?)\[([^\]]*)\]\(([^)\s]+)(\s+"[^"]*")?\)/g, (whole, bang, text, href, title = "") => {
            const target = absolute(href, slug)
            return target ? `${bang}[${text}](${target}${title})` : text
          }),
    )
    .join("")
}

function fenceFor(text, shortest = 3) {
  const longest = Math.max(0, ...(text.match(/`+/g) ?? []).map((run) => run.length))
  return "`".repeat(Math.max(shortest, longest + 1))
}

function block(language, text) {
  const fence = fenceFor(text)
  return `${fence}${language}\n${text}\n${fence}`
}

const languages = { rava: "rava", toml: "toml", json: "json", html: "html", md: "markdown" }

// The format of a program block is documented in src/lib/programs.ts.
function expandProgram(spec, where) {
  let folder = ""
  const shown = []
  let run
  let answer
  for (const line of spec.split("\n")) {
    const match = /^\s*(in|show|run|answer):\s*(.+?)\s*$/.exec(line)
    if (!match) {
      if (line.trim()) throw new Error(`${where}: unreadable program line: ${line}`)
      continue
    }
    const [, key, value] = match
    if (key === "in") folder = value
    else if (key === "show") {
      const [, name, from, through] = /^(\S+)(?:\s+lines\s+(\d+)-(\d+))?$/.exec(value) ?? []
      if (!name) throw new Error(`${where}: unreadable show line: ${value}`)
      shown.push({ name, from, through })
    } else if (key === "run") run = value
    else answer = value
  }
  const read = (name) => {
    const path = join(versionRoot, "programs", folder, name)
    if (!existsSync(path)) throw new Error(`${where}: missing program file ${folder}/${name}`)
    return readFileSync(path, "utf8").replace(/\n+$/, "")
  }
  // A file the page opens on a few lines is copied as those lines only: the text is about them,
  // and the rest repeats a file shown earlier on the page.
  const parts = shown.map(({ name, from, through }) => {
    const language = languages[name.split(".").at(-1)] ?? "text"
    if (!from) return `\`${name}\`:\n\n` + block(language, read(name))
    const lines = read(name).split("\n").slice(Number(from) - 1, Number(through)).join("\n")
    return `\`${name}\`, lines ${from} to ${through}:\n\n` + block(language, lines)
  })
  if (run) parts.push(`In the same folder, \`${run}\` answers:\n\n` + block("text", read(answer)))
  return parts.join("\n\n")
}

function expandAside(text, slug, where) {
  const [title, ...rest] = text.split("\n")
  const body = transform(rest.join("\n").trim(), slug, where)
  const quoted = body.split("\n").map((line) => (line ? "> " + line : ">"))
  return [`> **${title.trim()}**`, ">", ...quoted].join("\n")
}

function transform(markdown, slug, where) {
  const lines = markdown.split("\n")
  const result = []
  for (let index = 0; index < lines.length; index++) {
    const open = /^(\s*)(`{3,})([^`\s]*)\s*$/.exec(lines[index])
    if (!open) {
      result.push(rewriteLinks(lines[index], slug))
      continue
    }
    const [, , fence, language] = open
    const closing = new RegExp(`^\\s*${fence}\`*\\s*$`)
    let end = index + 1
    while (end < lines.length && !closing.test(lines[end])) end++
    if (end >= lines.length) throw new Error(`${where}: a ${language || "code"} block is never closed`)
    const body = lines.slice(index + 1, end).join("\n")
    if (language === "program") result.push(expandProgram(body, where))
    else if (language === "aside") result.push(expandAside(body, slug, where))
    else result.push(lines.slice(index, end + 1).join("\n"))
    index = end
  }
  return result.join("\n")
}

function pageMarkdown(entry) {
  const where = `${version.contentRoot}/${entry.source}`
  const raw = readFileSync(join(versionRoot, entry.source), "utf8")
  const body = entry.source.endsWith(".lark")
    ? `Read this grammar together with the [specification](/docs/reference/specification), which says what each form means when a program is checked and run.\n\n${block("lark", raw.trimEnd())}`
    : raw.replace(/^#\s+[^\n]+\n+/, "")
  return [
    `# ${entry.title}`,
    entry.description,
    `This is the Markdown copy of ${pageUrl(entry.slug)}, for Rava ${version.label}.`,
    transform(body.trim(), entry.slug, where),
  ].join("\n\n") + "\n"
}

function write(path, text) {
  mkdirSync(dirname(path), { recursive: true })
  writeFileSync(path, text)
}

const brief = transform(readFileSync(join(versionRoot, "llms/brief.md"), "utf8").trim(), "", "llms/brief.md")
const pages = new Map(entries.map((entry) => [entry.slug, pageMarkdown(entry)]))
for (const [slug, text] of pages) write(join(out, "docs", version.id, slug + ".md"), text)

const sections = groups.map((group) =>
  [`## ${group.title}`, ...group.entries.map((entry) => `- [${entry.title}](${markdownUrl(entry.slug)}): ${entry.description}`)].join("\n"),
)
const optional = [
  "## Optional",
  `- [Why Rava](${site}/why): what the language is for, in one page.`,
  `- [Rava at a glance](${site}/glance): fifteen short Rava programs, each with what it means and what Rava answers.`,
  `- [Everything in one file](${site}/llms-full.txt): this summary and the brief, followed by every page of the guides in full.`,
].join("\n")

const heading = `# Rava\n\n> ${SUMMARY}`
write(join(out, "llms.txt"), [heading, brief, ...sections, optional].join("\n\n") + "\n")
write(
  join(out, "llms-full.txt"),
  [heading, brief, ...guides.map((entry) => pages.get(entry.slug).trimEnd())].join("\n\n") + "\n",
)
console.log(`write-llms: llms.txt, llms-full.txt and ${pages.size} Markdown pages for ${version.id}`)
