// Publishes the installer: site/install/install.sh becomes /install.sh, and
// /install/latest names the current release on one line, because every Rava release is still a
// pre-release, which GitHub's own "latest" leaves out.
import { copyFileSync, existsSync, mkdirSync, writeFileSync } from "node:fs"
import { join, resolve } from "node:path"
import { currentVersion } from "./site-version.mjs"

const root = process.cwd()
const out = resolve(root, "out")
if (!existsSync(out)) {
  console.error("copy-install: run `next build` first")
  process.exit(1)
}
copyFileSync(resolve(root, "../install/install.sh"), join(out, "install.sh"))
mkdirSync(join(out, "install"), { recursive: true })
writeFileSync(join(out, "install", "latest"), currentVersion(root) + "\n")
console.log("copy-install: /install.sh and /install/latest for " + currentVersion(root))
