import { execFileSync } from "node:child_process"
import { createHash } from "node:crypto"
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, writeFileSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"

// These are presentation categories. Syntax and captures belong to Zed's query.
const scopes = {
  comment: "comment",
  string: "string",
  number: "constant.numeric",
  boolean: "constant.language",
  constant: "constant.language",
  keyword: "keyword.control",
  "keyword.function": "keyword.other.function",
  operator: "keyword.operator",
  function: "entity.name.function",
  "function.definition": "entity.name.function.definition",
  "function.call": "entity.name.function.call",
  type: "entity.name.type",
  "type.builtin": "support.type",
  variant: "entity.name.type",
  constructor: "constant.language",
  label: "variable.other.label",
  property: "variable.other.property",
  tag: "entity.name.tag",
  attribute: "entity.name.type",
  variable: "variable",
  punctuation: "punctuation",
}

export function captureScope(capture = "") {
  for (let name = capture; name; name = name.includes(".") ? name.slice(0, name.lastIndexOf(".")) : "") {
    if (Object.hasOwn(scopes, name)) return scopes[name]
  }
  return ""
}

const grammarInputs = [
  "editors/tree-sitter-rava/grammar.js",
  "editors/tree-sitter-rava/tree-sitter.json",
  "editors/tree-sitter-rava/src/parser.c",
  "editors/tree-sitter-rava/src/scanner.c",
  "editors/tree-sitter-rava/src/grammar.json",
  "editors/tree-sitter-rava/src/node-types.json",
  "editors/tree-sitter-rava/src/tree_sitter/parser.h",
  "editors/tree-sitter-rava/src/tree_sitter/alloc.h",
  "editors/tree-sitter-rava/src/tree_sitter/array.h",
  "editors/zed-rava/languages/rava/highlights.scm",
  "tools/verification_tools.json",
]

const queryPath = "editors/zed-rava/languages/rava/highlights.scm"
const entities = { amp: "&", lt: "<", gt: ">", quot: '"', apos: "'", "#39": "'" }

function decode(text) {
  return text.replace(/&(#x[0-9a-f]+|#\d+|amp|lt|gt|quot|apos);/gi, (entity, name) => {
    if (Object.hasOwn(entities, name)) return entities[name]
    return String.fromCodePoint(Number.parseInt(name.slice(name[1] === "x" ? 2 : 1), name[1] === "x" ? 16 : 10))
  })
}

/** Convert only Tree-sitter's escaped spans to text tokens; HTML is never rendered. */
export function parseHighlightedHtml(html, source) {
  const cells = [...html.matchAll(/<td class=line>([\s\S]*?)<\/td><\/tr>/g)]
  const lines = cells.map((cell) => {
    const text = cell[1].replace(/\n$/, "")
    const stack = []
    const tokens = []
    for (const part of text.split(/(<[^>]*>)/g)) {
      if (!part) continue
      const opening = part.match(/^<span class=['"]([a-zA-Z0-9_. -]+)['"]>$/)
      if (opening) stack.push(opening[1].replaceAll(" ", "."))
      else if (part === "</span>") {
        if (!stack.length) throw new Error("Tree-sitter returned an unmatched closing span")
        stack.pop()
      } else {
        if (part.startsWith("<")) throw new Error("Tree-sitter returned unexpected HTML")
        tokens.push({ content: decode(part), capture: stack.at(-1) ?? "" })
      }
    }
    if (stack.length) throw new Error("Tree-sitter returned an unclosed span")
    return tokens
  })
  if (source === "" && lines.length === 0) lines.push([])
  if (source.endsWith("\n") && lines.length === source.split("\n").length - 1) lines.push([])
  // The CLI's HTML renderer omits carriage returns. Restore them from the input,
  // preserving CRLF and lone CR without changing the displayed or copied source.
  const originals = source.split("\n")
  for (const [index, line] of lines.entries()) {
    const original = originals[index]
    if (original === undefined || line.map((token) => token.content).join("") !== original.replaceAll("\r", "")) {
      throw new Error("Tree-sitter highlighting did not preserve the original code text")
    }
    let cursor = 0
    for (const token of line) {
      let restored = ""
      for (const character of token.content) {
        while (original[cursor] === "\r") restored += original[cursor++]
        restored += character
        cursor += character.length
      }
      token.content = restored
    }
    if (cursor < original.length) line.push({ content: original.slice(cursor), capture: "" })
  }
  const restored = lines.map((line) => line.map((token) => token.content).join("")).join("\n")
  if (restored !== source) throw new Error("Tree-sitter highlighting did not preserve the original code text")
  return lines
}

/** One build owns this cache and its temporary files. Grammar changes invalidate it. */
export function createRavaHighlighter({
  root = resolve(process.cwd(), "../.."),
  binary = process.env.RAVA_TREE_SITTER || join(root, "target/verification-tools/tree-sitter"),
  cacheRoot = join(root, "site/frontend/.cache/rava-highlight"),
} = {}) {
  let identity = ""
  let stamps = ""
  let workspace
  let parserCache
  const cache = new Map()
  let disposed = false

  function cleanup() {
    if (workspace) rmSync(workspace, { recursive: true, force: true })
    workspace = undefined
    cache.clear()
  }

  function prepare() {
    if (disposed) throw new Error("Rava highlighter has been disposed")
    const paths = [...grammarInputs.map((file) => join(root, file)), binary]
    for (const file of paths) {
      if (!existsSync(file)) throw new Error(`Rava highlighting requires ${file}. Set RAVA_TREE_SITTER to the pinned CLI; install it explicitly with tools/install_tree_sitter.py if needed.`)
    }
    const currentStamps = paths.map((file) => {
      const stat = statSync(file, { bigint: true })
      return `${stat.size}:${stat.mtimeNs}:${stat.ctimeNs}`
    }).join("|")
    if (workspace && currentStamps === stamps) return
    const hash = createHash("sha256")
    for (const file of paths) hash.update(file).update(readFileSync(file))
    const currentIdentity = hash.digest("hex")
    stamps = currentStamps
    if (workspace && currentIdentity === identity) return
    cleanup()
    const pin = JSON.parse(readFileSync(join(root, "tools/verification_tools.json"), "utf8")).tree_sitter.version
    let version
    try { version = execFileSync(binary, ["--version"], { encoding: "utf8", timeout: 10000 }).trim().split(/\s+/)[1] }
    catch (error) { throw new Error(`Cannot run the pinned Tree-sitter CLI at ${binary}`, { cause: error }) }
    if (version !== pin) throw new Error(`Rava highlighting requires Tree-sitter ${pin}; found ${version}. Set RAVA_TREE_SITTER to the pinned CLI.`)
    identity = currentIdentity
    workspace = mkdtempSync(join(tmpdir(), "rava-docs-highlight-"))
    // The CLI serializes compilation by grammar path. Parallel callers must use
    // the same output directory so a waiting caller can load that compilation.
    parserCache = join(cacheRoot, identity)
    mkdirSync(parserCache, { recursive: true })
    const query = readFileSync(join(root, queryPath), "utf8")
    const captures = [...new Set([...query.matchAll(/@([a-zA-Z][a-zA-Z0-9_.]*)/g)].map((match) => match[1]))]
    writeFileSync(join(workspace, "config.json"), JSON.stringify({
      "parser-directories": [join(root, "editors")],
      theme: Object.fromEntries(captures.map((capture) => [capture, "white"])),
    }))
  }

  function highlight(source) {
    prepare()
    const key = createHash("sha256").update(source).digest("hex")
    if (cache.has(key)) return cache.get(key)
    const file = join(workspace, "snippet.rava")
    writeFileSync(file, source)
    let html
    try {
      html = execFileSync(binary, [
        "highlight", "--html", "--css-classes", "--scope", "source.rava",
        "--query-paths", join(root, queryPath),
        "--config-path", join(workspace, "config.json"), file,
      ], {
        encoding: "utf8", timeout: 60000,
        maxBuffer: Math.max(1024 * 1024, Buffer.byteLength(source) * 64),
        env: { ...process.env, TREE_SITTER_LIBDIR: parserCache },
      })
    } catch (error) {
      throw new Error(`Rava Tree-sitter highlighting failed: ${String(error.stderr || error.message).slice(0, 1600)}`, { cause: error })
    } finally {
      rmSync(file, { force: true })
    }
    const result = parseHighlightedHtml(html, source)
    cache.set(key, result)
    return result
  }

  function dispose() {
    cleanup()
    disposed = true
    process.off("exit", cleanup)
  }
  process.once("exit", cleanup)
  return { highlight, dispose, get identity() { prepare(); return identity } }
}

let defaultHighlighter
/** @returns {Array<Array<{ content: string, capture: string }>>} */
export function highlightRava(code) {
  defaultHighlighter ??= createRavaHighlighter()
  return defaultHighlighter.highlight(code)
}
