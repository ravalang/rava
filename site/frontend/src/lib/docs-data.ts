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
    id: "getting-started",
    title: "Start",
    entries: [
      {
        slug: "getting-started/introduction",
        title: "Introduction",
        navTitle: "Introduction",
        description: "Meet Rava through the ideas that shape its programs: explicit roles, exact values, typed outcomes, capabilities, and native compilation.",
        tone: "guide",
        source: "getting-started/introduction.md",
        keywords: ["overview", "native", "AOT", "typed", "effects", "labelled calls", "exact arithmetic"],
      },
      {
        slug: "getting-started/install",
        title: "Set up Rava",
        navTitle: "Set up Rava",
        description: "Install the published Rava toolchain from GitHub Releases, or build it from source, and verify the compiler, language server, and native runtime.",
        tone: "tooling",
        source: "getting-started/install.md",
        keywords: ["install", "setup", "download", "release", "macOS", "Rust", "Clang", "source build"],
      },
      {
        slug: "getting-started/first-program",
        title: "Your first Rava program",
        navTitle: "First program",
        description: "Check, run, format, and explain a small native Rava program, then introduce labelled calls.",
        tone: "guide",
        source: "getting-started/first-program.md",
        keywords: ["main", "run", "check", "format", "labels", "explain"],
      },
      {
        slug: "getting-started/cli",
        title: "Command-line interface",
        navTitle: "CLI",
        description: "Use the Rava command line to check, run, build, format, inspect, and work with packages and capabilities.",
        tone: "tooling",
        source: "getting-started/cli.md",
        keywords: ["CLI", "check", "build", "run", "reference", "explain", "format", "manifest", "grant"],
      },
    ],
  },
  {
    id: "learn",
    title: "Learn Rava",
    entries: [
      {
        slug: "learn/first-program",
        title: "01 · A complete first program",
        navTitle: "A complete first program",
        description: "Start with one complete file, run it with the compiler, and read each part of the program literally.",
        tone: "guide",
        source: "learn/01-first-program.md",
        keywords: ["tutorial", "first program", "main", "return", "Int", "times", "42"],
      },
      {
        slug: "learn/roles-and-calls",
        title: "02 · Roles, names, and calls",
        navTitle: "Roles and calls",
        description: "Learn parameter roles, local names, labelled calls, bindings, and evaluation order through a complete program.",
        tone: "guide",
        source: "learn/02-roles-and-calls.md",
        keywords: ["tutorial", "parameters", "labels", "roles", "call", "let", "evaluation order"],
      },
      {
        slug: "learn/decisions",
        title: "03 · Decisions and bounds",
        navTitle: "Decisions and bounds",
        description: "Build a complete decision function with Bool values, comparisons, nested when expressions, and explicit return.",
        tone: "guide",
        source: "learn/03-decisions.md",
        keywords: ["tutorial", "when", "Bool", "comparison", "decision", "bounds", "condition"],
      },
      {
        slug: "learn/records-and-pipelines",
        title: "04 · Records and pipelines",
        navTitle: "Records and pipelines",
        description: "Move structured values through typed functions with record projection and take/then pipelines.",
        tone: "guide",
        source: "learn/04-records-and-pipelines.md",
        keywords: ["tutorial", "record", "pipeline", "take", "then", "yield", "it", "projection"],
      },
    ],
  },
  {
    id: "language",
    title: "Language",
    entries: [
      {
        slug: "language/functional-core",
        title: "Functional core",
        navTitle: "Functional core",
        description: "Functions, generic data, options, outcomes, closures, exact arithmetic, matching, lists, repeat, and iteration.",
        tone: "guide",
        source: "language/functional-core.md",
        keywords: ["functions", "generics", "Option", "Outcome", "closures", "lists", "repeat", "for each", "exact arithmetic"],
      },
      {
        slug: "language/narrative-collections",
        title: "Rules and collections",
        navTitle: "Rules and collections",
        description: "Executable vocabulary, checked evidence, quantifiers, queries, grouping, joins, sets, dictionaries, and typed paths.",
        tone: "guide",
        source: "language/narrative-collections.md",
        keywords: ["rules", "vocabulary", "quantifiers", "queries", "groups", "joins", "Set", "Dictionary", "DataTree"],
      },
      {
        slug: "language/modules",
        title: "Modules and packages",
        navTitle: "Modules and packages",
        description: "Manifests, explicit import aliases, public interfaces, lockfiles, module graphs, and package entry points.",
        tone: "guide",
        source: "language/modules.md",
        keywords: ["modules", "packages", "manifest", "import", "public", "lockfile", "domain"],
      },
      {
        slug: "language/runtime-resources",
        title: "Runtime resources and time",
        navTitle: "Resources and time",
        description: "Capabilities, cells, bytes, files, persistence receipts, exact time, series, streams, and ownership.",
        tone: "guide",
        source: "language/runtime-resources.md",
        keywords: ["capabilities", "effects", "Cell", "Bytes", "files", "time", "streams", "series", "ownership"],
      },
    ],
  },
  {
    id: "data",
    title: "Data and documents",
    entries: [
      {
        slug: "data/json",
        title: "JSON",
        navTitle: "JSON",
        description: "Exact JSON literals, typed holes, external parsing, insertion order, canonical rendering, and structural equality.",
        tone: "guide",
        source: "data/json.md",
        keywords: ["JSON", "literal", "typed holes", "parse", "render", "canonical"],
      },
      {
        slug: "data/text",
        title: "Structured Text",
        navTitle: "Structured Text",
        description: "Human-oriented text with language, annotations, provenance, composition, and plain projection.",
        tone: "guide",
        source: "data/text.md",
        keywords: ["Text", "language", "annotations", "provenance", "compose"],
      },
      {
        slug: "data/markup",
        title: "HTML, Markdown, and JSX",
        navTitle: "HTML, Markdown and JSX",
        description: "Typed document formats, pure components, interpolation, conversion, rendering, and application URLs.",
        tone: "guide",
        source: "data/markup.md",
        keywords: ["HTML", "Markdown", "CommonMark", "JSX", "component", "URL", "documents"],
      },
    ],
  },
  {
    id: "services",
    title: "Services and concurrency",
    entries: [
      {
        slug: "services/audio",
        title: "Audio contracts",
        navTitle: "Audio",
        description: "Checked audio profiles, exact metadata, confidence values, codec boundaries, and adapter schemas.",
        tone: "guide",
        source: "services/audio-services.md",
        keywords: ["audio", "WAV", "PCM", "FLAC", "MP3", "AAC", "Confidence"],
      },
      {
        slug: "services/provider-transport",
        title: "Provider authority and transport",
        navTitle: "Provider transport",
        description: "Provider initialization, HTTPS authority, credentials, deadlines, cancellation, and bounded responses.",
        tone: "guide",
        source: "services/provider-transport.md",
        keywords: ["provider", "HTTPS", "credentials", "deadline", "cancel", "network"],
      },
      {
        slug: "services/intelligence",
        title: "Intelligence services",
        navTitle: "Intelligence services",
        description: "Typed speech and structured summarization contracts with explicit outcomes and provenance.",
        tone: "guide",
        source: "services/intelligence-services.md",
        keywords: ["speech", "transcription", "summary", "provenance", "provider"],
      },
      {
        slug: "services/providers",
        title: "Provider profiles",
        navTitle: "Provider profiles",
        description: "Configure supported speech and text providers without changing the language-level service contract.",
        tone: "guide",
        source: "services/multi-provider-services.md",
        keywords: ["OpenAI", "Anthropic", "Gemini", "DeepSeek", "Groq", "xAI", "AssemblyAI", "Deepgram"],
      },
      {
        slug: "services/mail",
        title: "Mail delivery",
        navTitle: "Mail",
        description: "Recipients, attachments, SMTP TLS and STARTTLS, Resend submission, partial failures, and commitment.",
        tone: "guide",
        source: "services/mail.md",
        keywords: ["mail", "SMTP", "TLS", "STARTTLS", "Resend", "attachments"],
      },
      {
        slug: "services/workflows",
        title: "Service workflows",
        navTitle: "Service workflows",
        description: "Compose audio, transcription, summarization, documents, persistence, and delivery as one checked workflow.",
        tone: "guide",
        source: "services/service-workflows.md",
        keywords: ["workflow", "audio", "transcription", "summary", "HTML", "persistence", "delivery"],
      },
      {
        slug: "services/tasks",
        title: "Concurrent tasks",
        navTitle: "Concurrent tasks",
        description: "Bounded task admission, ordered outcomes, capability transfer, cancellation, and task-local ownership.",
        tone: "guide",
        source: "services/tasks.md",
        keywords: ["Task", "concurrency", "batch", "cancellation", "ordered outcomes", "capabilities"],
      },
    ],
  },
  {
    id: "tooling",
    title: "Tooling",
    entries: [
      {
        slug: "tooling/native-workflow",
        title: "Native development workflow",
        navTitle: "Native workflow",
        description: "Check, run, build, diagnose, and configure limits for ahead-of-time compiled Rava programs.",
        tone: "tooling",
        source: "tooling/native-workflow.md",
        keywords: ["build", "run", "native", "AOT", "Clang", "diagnostics", "limits"],
      },
      {
        slug: "tooling/explain",
        title: "Semantic explanation",
        navTitle: "Semantic explanation",
        description: "Inspect compiler-owned types, calls, roles, projections, query carriers, vocabulary, and exit targets.",
        tone: "tooling",
        source: "tooling/explain.md",
        keywords: ["explain", "semantic", "JSON", "types", "roles", "query", "exit"],
      },
      {
        slug: "tooling/editor",
        title: "Editor and Zed integration",
        navTitle: "Editor and Zed",
        description: "Formatting, diagnostics, completion, semantic tokens, definitions, runnables, snippets, and editor support.",
        tone: "tooling",
        source: "tooling/editor.md",
        keywords: ["Zed", "LSP", "format", "diagnostics", "completion", "semantic tokens", "runnables"],
      },
      {
        slug: "tooling/backends",
        title: "Execution backends",
        navTitle: "Execution backends",
        description: "Native LLVM and Clang execution, the reference evaluator, and the conformance rules shared by both.",
        tone: "tooling",
        source: "tooling/backends.md",
        keywords: ["backend", "LLVM", "Clang", "reference", "conformance"],
      },
    ],
  },
  {
    id: "reference",
    title: "Reference",
    entries: [
      {
        slug: "reference/specification",
        title: "Rava 0.1 specification",
        navTitle: "Specification",
        description: "The normative semantic contract for Rava 0.1.",
        tone: "reference",
        source: "reference/specification.md",
        keywords: ["specification", "normative", "semantics", "language"],
      },
      {
        slug: "reference/library",
        title: "Standard library",
        navTitle: "Standard library",
        description: "Primitive, resource, document, service, task, and manifest contracts for Rava 0.1.",
        tone: "reference",
        source: "reference/library.md",
        keywords: ["library", "primitives", "contracts", "files", "tasks", "documents", "manifest"],
      },
      {
        slug: "reference/grammar",
        title: "Grammar",
        navTitle: "Grammar",
        description: "The Rava 0.1 surface grammar used alongside the semantic specification.",
        tone: "reference",
        source: "reference/grammar.lark",
        keywords: ["grammar", "syntax", "Lark", "parser"],
      },
      {
        slug: "reference/conformance",
        title: "Conformance",
        navTitle: "Conformance",
        description: "Required frontend behavior, differential execution, resource integration, and compatibility checks.",
        tone: "reference",
        source: "reference/conformance.md",
        keywords: ["conformance", "testing", "verification", "differential"],
      },
      {
        slug: "reference/decisions",
        title: "Language decisions",
        navTitle: "Language decisions",
        description: "The versioned language decisions that define the 0.1 baseline.",
        tone: "reference",
        source: "reference/decisions.md",
        keywords: ["decisions", "design", "baseline", "requirements", "history"],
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
