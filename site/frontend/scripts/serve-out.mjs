// Serves the built site in out/ on 127.0.0.1 the way GitHub Pages does: `/why` answers with
// why.html, a folder answers with its index.html, and anything else gets 404.html.
// Usage: node scripts/serve-out.mjs [--port 4403]
import { createReadStream, existsSync, statSync } from "node:fs"
import { createServer } from "node:http"
import { extname, join, normalize, resolve } from "node:path"

const out = resolve(process.cwd(), "out")
const portFlag = process.argv.indexOf("--port")
const port = portFlag > 0 ? Number(process.argv[portFlag + 1]) : 4403

const types = {
  ".css": "text/css; charset=utf-8",
  ".html": "text/html; charset=utf-8",
  ".ico": "image/x-icon",
  ".js": "text/javascript; charset=utf-8",
  ".json": "application/json; charset=utf-8",
  ".png": "image/png",
  ".svg": "image/svg+xml",
  ".txt": "text/plain; charset=utf-8",
  ".woff2": "font/woff2",
  ".xml": "application/xml; charset=utf-8",
}

function isFile(path) {
  return existsSync(path) && statSync(path).isFile()
}

function find(urlPath) {
  const clean = normalize(decodeURIComponent(urlPath)).replace(/^(\.\.[/\\])+/, "")
  const base = join(out, clean)
  if (!base.startsWith(out)) return undefined
  const trimmed = base.replace(/[/\\]+$/, "")
  for (const candidate of [base, trimmed + ".html", join(base, "index.html")]) {
    if (isFile(candidate)) return candidate
  }
  return undefined
}

createServer((request, response) => {
  const urlPath = new URL(request.url ?? "/", "http://localhost").pathname
  const found = find(urlPath)
  const path = found ?? join(out, "404.html")
  if (!isFile(path)) {
    // out/ is missing or being rebuilt: answer instead of stopping the server.
    response.writeHead(503, { "Content-Type": "text/plain; charset=utf-8" })
    response.end("out/ is not built yet. Run pnpm build, then reload.\n")
    return
  }
  response.writeHead(found ? 200 : 404, {
    "Content-Type": types[extname(path)] ?? "application/octet-stream",
  })
  createReadStream(path)
    .on("error", () => response.destroy())
    .pipe(response)
}).listen(port, "127.0.0.1", () => {
  console.log("Serving out/ at http://127.0.0.1:" + port)
})
