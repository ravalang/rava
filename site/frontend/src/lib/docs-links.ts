import { getDocsForVersion } from "@/lib/docs-data"

const publicSourceRoutes: Record<string, string> = {
  "specification.md": "reference/specification",
  "library.md": "reference/library",
  "conformance.md": "reference/conformance",
  "decisions.md": "reference/decisions",
  "grammar.lark": "reference/grammar",
  "functional-core.md": "language/functional-core",
  "narrative-collections.md": "language/narrative-collections",
  "modules.md": "language/modules",
  "runtime-resources.md": "language/runtime-resources",
  "json.md": "data/json",
  "text.md": "data/text",
  "markup.md": "data/markup",
  "audio-services.md": "services/audio",
  "provider-transport.md": "services/provider-transport",
  "intelligence-services.md": "services/intelligence",
  "multi-provider-services.md": "services/providers",
  "mail.md": "services/mail",
  "service-workflows.md": "services/workflows",
  "tasks.md": "services/tasks",
  "editor.md": "tooling/editor",
  "explain.md": "tooling/explain",
  "native-workflow.md": "tooling/native-workflow",
  "backends.md": "tooling/backends",
}

export type ResolvedHref = {
  href?: string
  external?: boolean
  unresolved?: boolean
}

export function resolveDocumentationHref(rawHref: string | undefined, versionId: string): ResolvedHref {
  if (!rawHref) return { unresolved: true }
  if (rawHref.startsWith("#")) return { href: rawHref }

  if (/^(https?:|mailto:)/i.test(rawHref)) {
    return { href: rawHref, external: true }
  }

  if (rawHref === "/docs") return { href: `/docs/${versionId}` }

  if (rawHref.startsWith("/docs/")) {
    const rest = rawHref.slice("/docs/".length)
    if (rest.startsWith(versionId + "/") || rest === versionId) return { href: rawHref }
    return { href: `/docs/${versionId}/${rest}` }
  }

  const [withoutHash, hash] = rawHref.split("#", 2)
  const normalized = withoutHash.replace(/\\/g, "/")
  const lower = normalized.toLowerCase()

  if (
    lower.includes("examples/") ||
    lower.includes("docs/design/") ||
    lower.includes("verification/") ||
    lower.includes("roadmap") ||
    lower.includes("implementation/")
  ) {
    return { unresolved: true }
  }

  const basename = lower.split("/").at(-1) ?? ""
  const dynamicMap = new Map(
    getDocsForVersion(versionId).map((entry) => [entry.source.split("/").at(-1)?.toLowerCase() ?? "", entry.slug]),
  )
  const slug = publicSourceRoutes[basename] ?? dynamicMap.get(basename)

  if (slug) {
    return { href: `/docs/${versionId}/${slug}${hash ? `#${hash}` : ""}` }
  }

  return { unresolved: true }
}
