export type DocsVersionStatus = "preview" | "current" | "archived"

export type DocsVersion = {
  id: string
  label: string
  languageVersion: string
  status: DocsVersionStatus
  publishedAt: string
  contentRoot: string
  platforms: readonly string[]
}

export type DocTone = "guide" | "reference" | "tooling"

export type DocEntry = {
  version: string
  slug: string
  title: string
  navTitle: string
  description: string
  group: string
  tone: DocTone
  source: string
  keywords: readonly string[]
}

export type DocGroup = {
  id: string
  title: string
  entries: DocEntry[]
}

export const DOCS_VERSIONS: readonly DocsVersion[] = [
  {
    id: "0.0.3-rc-7",
    label: "0.0.3-rc-7",
    languageVersion: "0.0.3",
    status: "current",
    publishedAt: "2026-10-28",
    contentRoot: "content/versions/0.0.3-rc-7",
    platforms: ["macOS arm64"],
  },
] as const

export const CURRENT_DOCS_VERSION = DOCS_VERSIONS.find((version) => version.status === "current")!

const rawGroups = [
  {
    id: "start",
    title: "Start",
    entries: [
      {
        slug: "getting-started/install",
        title: "Install Rava",
        navTitle: "Install",
        description: "Download the release for macOS on Apple silicon or build Rava from source, then check and run your first program.",
        tone: "tooling",
        source: "getting-started/install.md",
        keywords: ["install", "setup", "download", "release", "macOS", "Rust", "Clang", "source build"],
      },
    ],
  },
  {
    id: "think",
    title: "Think in Rava",
    entries: [
      {
        slug: "think/start-from-the-words",
        title: "Start from the words",
        navTitle: "Start from the words",
        description: "Turn the things an expense policy talks about, and the answers it gives, into Rava types.",
        tone: "guide",
        source: "think/start-from-the-words.md",
        keywords: ["think in rava", "policy", "types", "records", "either", "expense"],
      },
    ],
  },
  {
    id: "tour",
    title: "A tour of Rava",
    entries: [
      {
        slug: "tour/first-project",
        title: "Your first Rava project",
        navTitle: "Your first project",
        description: "Run a program in one file, start a project with two modules, write a test and fix an import.",
        tone: "guide",
        source: "tour/first-project.md",
        keywords: ["tour", "project", "rava init", "modules", "import", "test", "manifest"],
      },
    ],
  },
  {
    id: "reference",
    title: "Reference",
    entries: [
      {
        slug: "reference/specification",
        title: "Specification",
        navTitle: "Specification",
        description: "The rules that define what every Rava 0.0.3 program means.",
        tone: "reference",
        source: "reference/specification.md",
        keywords: ["specification", "normative", "semantics", "language", "rules"],
      },
      {
        slug: "reference/library",
        title: "Standard library",
        navTitle: "Standard library",
        description: "What each part of the standard library does, what it needs and how it can fail.",
        tone: "reference",
        source: "reference/library.md",
        keywords: ["library", "primitives", "contracts", "files", "tasks", "documents", "manifest"],
      },
      {
        slug: "reference/grammar",
        title: "Grammar",
        navTitle: "Grammar",
        description: "The grammar that says how Rava source is written, read alongside the specification.",
        tone: "reference",
        source: "reference/grammar.lark",
        keywords: ["grammar", "syntax", "Lark", "parser"],
      },
    ],
  },
] as const

function materializeGroups(version: DocsVersion): DocGroup[] {
  return rawGroups.map((group) => ({
    id: group.id,
    title: group.title,
    entries: group.entries.map((entry) => ({
      ...entry,
      version: version.id,
      group: group.id,
    })) as DocEntry[],
  }))
}

export function getDocsVersion(id: string) {
  return DOCS_VERSIONS.find((version) => version.id === id)
}

export function getDocGroups(versionId: string) {
  const version = getDocsVersion(versionId)
  return version ? materializeGroups(version) : []
}

export function getDocsForVersion(versionId: string) {
  return getDocGroups(versionId).flatMap((group) => group.entries)
}

export const DOC_GROUPS = getDocGroups(CURRENT_DOCS_VERSION.id)
export const ALL_DOCS = DOCS_VERSIONS.flatMap((version) => getDocsForVersion(version.id))

export function getDocBySlug(versionId: string, slug: string) {
  return getDocsForVersion(versionId).find((entry) => entry.slug === slug)
}

export function getAdjacentDocs(versionId: string, slug: string) {
  const docs = getDocsForVersion(versionId)
  const index = docs.findIndex((entry) => entry.slug === slug)

  return {
    previous: index > 0 ? docs[index - 1] : undefined,
    next: index >= 0 && index < docs.length - 1 ? docs[index + 1] : undefined,
  }
}

export function docsHref(slug: string, versionId = CURRENT_DOCS_VERSION.id) {
  return `/docs/${versionId}/${slug}`
}

export const SEARCH_DOCUMENTS = ALL_DOCS.map(({ version, slug, title, navTitle, description, group, tone, keywords }) => ({
  version,
  slug,
  title,
  navTitle,
  description,
  group,
  tone,
  keywords,
}))
