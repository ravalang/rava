// The current documentation version, read from the registry so that scripts and pages agree.
import { readFileSync } from "node:fs"
import { resolve } from "node:path"

export function currentVersion(root = process.cwd()) {
  const registry = readFileSync(resolve(root, "src/lib/docs-data.ts"), "utf8")
  const match = /id:\s*"([^"]+)",[^}]*?status:\s*"current"/.exec(registry)
  if (!match) throw new Error("docs-data.ts names no current version")
  return match[1]
}
