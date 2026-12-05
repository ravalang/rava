import assert from "node:assert/strict"
import { mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync, cpSync } from "node:fs"
import { tmpdir } from "node:os"
import { join, resolve } from "node:path"
import { after, test } from "node:test"
import { spawn } from "node:child_process"
import { createRavaHighlighter, parseHighlightedHtml, captureScope } from "../src/lib/rava-highlight.mjs"

const root = resolve(process.cwd(), "../..")
const binary = process.env.RAVA_TREE_SITTER || join(root, "target/verification-tools/tree-sitter")
const highlighter = createRavaHighlighter({ root, binary })
after(() => highlighter.dispose())
const restore = (lines) => lines.map((line) => line.map((token) => token.content).join("")).join("\n")

test("preserves empty lines, line endings, tabs, Unicode and HTML-like source", () => {
  for (const source of [
    "", "\n", "\n\n", "\r", "a\r b", "let n be 1\r\n",
    "\t# ação 🐈 & <script> ' \"\t\n",
    'def main() ret String =\n  return "Hello, ${name}! <script>&amp;"\n',
    'def main() ret String =\n  return """\n    café 🐈\n    <hello>&quot;\n    """\n',
    'def main() ret Text =\n  return text"""\n    Hello\n    """',
    'def main() ret String =\n  return literal"${name}"',
  ]) assert.equal(restore(highlighter.highlight(source)), source)
})

test("uses Zed's current native-literal captures while preserving interpolation text", () => {
  const source = 'def main() ret Html =\n  return html"""\n    <h1>${name}</h1>\n    """\n'
  const lines = highlighter.highlight(source)
  assert.equal(restore(lines), source)
  const tokens = lines.flat()
  assert(tokens.some((token) => token.capture === "tag" && token.content === "html"))
  assert(tokens.some((token) => token.capture === "punctuation.special" && token.content === '"""'))
  assert.equal(captureScope("keyword.function"), "keyword.other.function")
  assert.equal(captureScope("function.call"), "entity.name.function.call")
  assert.equal(captureScope("type.future"), "entity.name.type")
})

test("keeps incomplete teaching examples intact", () => {
  for (const source of ['def main(', 'return html"""\n<p>${call f(', 'when value is perfect(', 'let values be [1, 2']) {
    assert.equal(restore(highlighter.highlight(source)), source)
  }
})

test("highlights the existing documentation Rava blocks without changing their text", () => {
  function files(dir) {
    return readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
      entry.isDirectory() ? files(join(dir, entry.name)) : [join(dir, entry.name)])
  }
  let count = 0
  for (const file of files(join(process.cwd(), "content")).filter((file) => file.endsWith(".md"))) {
    const content = readFileSync(file, "utf8")
    for (const block of content.matchAll(/^```rava[^\n]*\n([\s\S]*?)^```\s*$/gm)) {
      assert.equal(restore(highlighter.highlight(block[1])), block[1], file)
      count++
    }
  }
  assert.equal(count, 10, "the 0.0.3-rc-7 documentation contains 10 fenced Rava examples")
})

test("highlights every scene program without changing its text", () => {
  const scenes = join(process.cwd(), "content/scenes")
  let count = 0
  for (const name of readdirSync(scenes).filter((name) => name.endsWith(".rava"))) {
    const source = readFileSync(join(scenes, name), "utf8")
    assert.equal(restore(highlighter.highlight(source)), source, name)
    count++
  }
  assert.equal(count, 16, "the scenes use 16 programs of their own")
})

test("highlights every lesson program without changing its text", () => {
  function files(dir) {
    return readdirSync(dir, { withFileTypes: true }).flatMap((entry) =>
      entry.isDirectory() ? files(join(dir, entry.name)) : [join(dir, entry.name)])
  }
  const versions = join(process.cwd(), "content/versions")
  let count = 0
  for (const version of readdirSync(versions)) {
    const programs = join(versions, version, "programs")
    for (const file of files(programs).filter((file) => file.endsWith(".rava"))) {
      const source = readFileSync(file, "utf8")
      assert.equal(restore(highlighter.highlight(source)), source, file)
      count++
    }
  }
  assert.equal(count, 105, "the lessons and the brief for language models use 105 programs")
})

test("HTML conversion keeps nested spans and decodes entities exactly once", () => {
  const html = '<table><tr><td class=line><span class="string">&amp;lt;<span class="punctuation special">&lt;</span>&#39;&quot;</span>\n</td></tr></table>'
  assert.equal(restore(parseHighlightedHtml(html, '&lt;<\'"')), '&lt;<\'"')
  assert.throws(() => parseHighlightedHtml('<tr><td class=line><img src=x>\n</td></tr>', "x"), /unexpected HTML/)
  assert.throws(() => parseHighlightedHtml('<tr><td class=line>x\n</td></tr>', "y"), /preserve/)
})

test("missing and incompatible tools fail explicitly", () => {
  const absent = createRavaHighlighter({ root, binary: join(tmpdir(), "missing-rava-tree-sitter-cli") })
  try { assert.throws(() => absent.highlight("let n be 1"), /Set RAVA_TREE_SITTER/) }
  finally { absent.dispose() }
  const dir = mkdtempSync(join(tmpdir(), "rava-highlight-tool-test-"))
  try {
    const tool = join(dir, "tree-sitter")
    writeFileSync(tool, '#!/bin/sh\necho "tree-sitter 0.0.0"\n', { mode: 0o700 })
    const wrong = createRavaHighlighter({ root, binary: tool })
    try { assert.throws(() => wrong.highlight("let n be 1"), /requires Tree-sitter .*found 0.0.0/) }
    finally { wrong.dispose() }
  } finally { rmSync(dir, { recursive: true, force: true }) }
})

test("changing the shared query invalidates cached snippets", () => {
  const dir = mkdtempSync(join(tmpdir(), "rava-highlight-change-test-"))
  try {
    cpSync(join(root, "editors/tree-sitter-rava"), join(dir, "editors/tree-sitter-rava"), { recursive: true })
    cpSync(join(root, "editors/zed-rava/languages/rava"), join(dir, "editors/zed-rava/languages/rava"), { recursive: true })
    cpSync(join(root, "tools/verification_tools.json"), join(dir, "tools/verification_tools.json"))
    const local = createRavaHighlighter({ root: dir, binary })
    try {
      const source = "let value be 42"
      const first = local.highlight(source)
      const identity = local.identity
      assert.strictEqual(local.highlight(source), first)
      const query = join(dir, "editors/zed-rava/languages/rava/highlights.scm")
      writeFileSync(query, readFileSync(query, "utf8").replaceAll("@number", "@constant"))
      const second = local.highlight(source)
      assert.notEqual(local.identity, identity)
      assert(second.flat().some((token) => token.content === "42" && token.capture === "constant"))
      assert.equal(restore(second), source)
      rmSync(query)
      assert.throws(() => local.highlight(source), /requires .*highlights.scm/)
    } finally { local.dispose() }
  } finally { rmSync(dir, { recursive: true, force: true }) }
})

test("parallel page workers share the compiled parser safely", async () => {
  const cacheRoot = mkdtempSync(join(tmpdir(), "rava-highlight-parallel-test-"))
  const script = `
    import { createRavaHighlighter } from './src/lib/rava-highlight.mjs'
    const highlighter = createRavaHighlighter({ cacheRoot: process.argv[1] })
    try { for (let i = 0; i < 3; i++) highlighter.highlight('let n be ' + i) }
    finally { highlighter.dispose() }
  `
  try {
    const results = await Promise.allSettled(Array.from({ length: 7 }, () => new Promise((resolve, reject) => {
      const child = spawn(process.execPath, ["--input-type=module", "-e", script, cacheRoot], {
        env: { ...process.env, RAVA_TREE_SITTER: binary },
        timeout: 30000, stdio: ["ignore", "pipe", "pipe"],
      })
      let output = ""
      child.stdout.on("data", (chunk) => { output += chunk })
      child.stderr.on("data", (chunk) => { output += chunk })
      child.on("error", reject)
      child.on("exit", (code) => code === 0 ? resolve() : reject(new Error(output)))
    })))
    for (const result of results) assert.equal(result.status, "fulfilled", result.reason?.message)
  } finally { rmSync(cacheRoot, { recursive: true, force: true }) }
})
