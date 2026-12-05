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
        description: "Install Rava on macOS on Apple silicon with one command, by hand or from source, then check it and run your first program.",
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
      {
        slug: "think/decide-every-case",
        title: "Decide every case",
        navTitle: "Decide every case",
        description: "Pick each expense's approval in the policy's order, and let Rava check that every answer is handled.",
        tone: "guide",
        source: "think/decide-every-case.md",
        keywords: ["think in rava", "when", "otherwise", "cases", "labels", "roles", "approval"],
      },
      {
        slug: "think/write-rules-as-rules",
        title: "Write rules as rules",
        navTitle: "Write rules as rules",
        description: "Give the policy's report rules names of their own, one as a rule and one as a sentence.",
        tone: "guide",
        source: "think/write-rules-as-rules.md",
        keywords: ["think in rava", "rule", "satisfies", "percentage", "noun", "members", "sentence"],
      },
      {
        slug: "think/make-the-check-part-of-the-type",
        title: "Make the check part of the type",
        navTitle: "Make the check part of the type",
        description: "Pay only a report that has passed the complete rule, and let the type say so.",
        tone: "guide",
        source: "think/make-the-check-part-of-the-type.md",
        keywords: ["think in rava", "validated", "must satisfy", "perfect", "imperfect", "violation", "payment"],
      },
      {
        slug: "think/carry-failures-to-where-they-are-decided",
        title: "Carry failures to where they are decided",
        navTitle: "Carry failures onward",
        description: "Turn rows of text into expenses or reasons, and pass each reason to the code that decides about it.",
        tone: "guide",
        source: "think/carry-failures-to-where-they-are-decided.md",
        keywords: ["think in rava", "outcome", "perfect", "imperfect", "question mark", "let", "parse"],
      },
      {
        slug: "think/ask-for-authority",
        title: "Ask for authority, never assume it",
        navTitle: "Ask for authority",
        description: "Read the reports from a folder the launch grants, and see what a program may touch before it runs.",
        tone: "guide",
        source: "think/ask-for-authority.md",
        keywords: ["think in rava", "grants", "FileRead", "requires", "inspect", "plan", "launch policy"],
      },
      {
        slug: "think/keep-numbers-exact-and-say-what-happened",
        title: "Keep numbers exact, and say what happened",
        navTitle: "Say what happened",
        description: "Put the whole program together, keep every amount exact, and print each decision to the terminal.",
        tone: "guide",
        source: "think/keep-numbers-exact-and-say-what-happened.md",
        keywords: ["think in rava", "Number", "exact decimals", "Console", "print line", "ExitStatus", "should satisfy"],
      },
      {
        slug: "think/choose-the-format-where-data-leaves",
        title: "Choose the format where data leaves the program",
        navTitle: "Choose the format",
        description: "Write a report as an HTML page, where names stay text and the markup is checked.",
        tone: "guide",
        source: "think/choose-the-format-where-data-leaves.md",
        keywords: ["think in rava", "Html", "html literal", "escaping", "render html", "documents"],
      },
      {
        slug: "think/test-the-limits-of-the-policy",
        title: "Test the limits of the policy",
        navTitle: "Test the limits",
        description: "Write tests on both sides of every limit, so that a change to the policy cannot pass unnoticed.",
        tone: "guide",
        source: "think/test-the-limits-of-the-policy.md",
        keywords: ["think in rava", "rava test", "@test", "boundaries", "satisfies"],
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
      {
        slug: "tour/values",
        title: "Values that keep their meaning",
        navTitle: "Values",
        description: "Add decimals exactly, keep whole numbers and decimals apart, and put values into Strings.",
        tone: "guide",
        source: "tour/values.md",
        keywords: ["tour", "Number", "Int", "exact decimals", "as number", "String", "holes", "multiline"],
      },
      {
        slug: "tour/functions",
        title: "Functions and the roles of their arguments",
        navTitle: "Functions",
        description: "Name each argument by its role, give defaults, write one function for any type, and return a function that remembers a value.",
        tone: "guide",
        source: "tour/functions.md",
        keywords: ["tour", "functions", "labels", "default", "with any", "generics", "closures", "Function"],
      },
      {
        slug: "tour/possibilities",
        title: "Name every possibility",
        navTitle: "Possibilities",
        description: "List every case a value can be, handle each one with when, and say that a value might be absent with Option.",
        tone: "guide",
        source: "tour/possibilities.md",
        keywords: ["tour", "is either", "when", "variants", "Option", "present", "absent", "records", "lists"],
      },
      {
        slug: "tour/outcomes",
        title: "Success and failure are values",
        navTitle: "Outcomes",
        description: "Handle a result that worked and one that did not, pass a failure on with ?, and give it a reason of your own.",
        tone: "guide",
        source: "tour/outcomes.md",
        keywords: ["tour", "Outcome", "perfect", "imperfect", "?", "because", "otherwise", "ArithmeticIssue"],
      },
      {
        slug: "tour/collections",
        title: "Lists, in the order you would say it",
        navTitle: "Lists and queries",
        description: "Keep, sort and change a list in one query, ask questions about a whole list, group, join, and repeat with state.",
        tone: "guide",
        source: "tour/collections.md",
        keywords: ["tour", "query", "keep those where", "group by", "left join", "Option", "all", "most of", "repeat"],
      },
      {
        slug: "tour/rules",
        title: "Rules you can name, check and require",
        navTitle: "Rules",
        description: "Write a requirement as a sentence, check a value with must satisfy, require the checked value, and raise concerns with should satisfy.",
        tone: "guide",
        source: "tour/rules.md",
        keywords: ["tour", "rule", "noun", "members", "satisfies", "must satisfy", "should satisfy", "Validated", "Set"],
      },
      {
        slug: "tour/authority",
        title: "What a program may touch",
        navTitle: "What a program may touch",
        description: "Give a program the terminal or a folder through a launch policy, see what it asks for before it runs, and hand a smaller grant to code that needs less.",
        tone: "guide",
        source: "tour/authority.md",
        keywords: ["tour", "grants", "launch policy", "Console", "FileRead", "requires", "inspect", "plan", "restrict file read"],
      },
      {
        slug: "tour/documents",
        title: "Data and documents keep their structure",
        navTitle: "Documents",
        description: "Write the same record as HTML, JSON, Markdown and CSV, where inserted text stays text and numbers are written exactly.",
        tone: "guide",
        source: "tour/documents.md",
        keywords: ["tour", "Html", "json", "markdown", "csv", "FiniteDecimal", "escaping", "render canonical json"],
      },
      {
        slug: "tour/concurrency",
        title: "Resources, tasks and stopping",
        navTitle: "Resources and tasks",
        description: "Read a file piece by piece and close it exactly once, then run jobs as tasks and see what finished, failed and never started.",
        tone: "guide",
        source: "tour/concurrency.md",
        keywords: ["tour", "resources", "Files", "repeat", "ownership", "tasks", "run until imperfect", "TaskReport"],
      },
      {
        slug: "tour/service",
        title: "A small web service with a database",
        navTitle: "A web service",
        description: "Read a JSON order, answer each request with a status, save it in SQLite, and see both policies before anything runs.",
        tone: "guide",
        source: "tour/service.md",
        keywords: ["tour", "http server", "HttpServer", "database", "sqlite", "json", "rava plan", "grants"],
      },
      {
        slug: "tour/intelligence",
        title: "Answers from a model",
        navTitle: "Answers from a model",
        description: "Treat a model's answer as an estimate, decide in your own code what it allows, and keep a declined answer apart from a no.",
        tone: "guide",
        source: "tour/intelligence.md",
        keywords: ["tour", "Decisions", "model", "confidence", "declined", "provider", "intelligence"],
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
