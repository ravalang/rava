import type { ComponentPropsWithoutRef, ReactNode } from "react"
import Link from "next/link"
import ReactMarkdown from "react-markdown"
import rehypeSlug from "rehype-slug"
import remarkGfm from "remark-gfm"
import { ExternalLink } from "lucide-react"
import {
  CodeBlock,
  ConfigBlock,
  GrammarBlock,
  JsonBlock,
  ResultBlock,
  TerminalBlock,
  TextBlock,
  UsageBlock,
} from "@/components/docs/CodeBlock"
import { ProgramBlock } from "@/components/docs/ProgramBlock"
import { resolveDocumentationHref } from "@/lib/docs-links"

function Heading({
  level,
  children,
  id,
  ...props
}: ComponentPropsWithoutRef<"h2"> & { level: 2 | 3 }) {
  const Tag = level === 2 ? "h2" : "h3"
  return (
    <Tag id={id} {...props}>
      {id ? (
        <a href={`#${id}`} className="heading-anchor">
          {children}
        </a>
      ) : (
        children
      )}
    </Tag>
  )
}

function DocumentationLink({
  href,
  children,
  version,
}: {
  href?: string
  children?: ReactNode
  version: string
}) {
  const resolved = resolveDocumentationHref(href, version)

  if (resolved.unresolved || !resolved.href) return <>{children}</>

  if (resolved.external) {
    return (
      <a href={resolved.href} target="_blank" rel="noreferrer">
        {children}
        <ExternalLink className="ml-1 inline size-3 align-baseline" aria-hidden="true" />
      </a>
    )
  }

  return <Link href={resolved.href}>{children}</Link>
}

function looksLikeUsage(code: string) {
  const lines = code.trim().split("\n").filter(Boolean)
  if (lines.length === 0) return false

  const commandForm = /\b(?:FILE|PATH|DIR|DIRECTORY|EXECUTABLE|LABEL|NAME|COMMAND|VALUE)\b/
  return lines.every((line) => /^rava\s+/.test(line.trim())) && lines.some((line) => commandForm.test(line))
}

function looksLikeResult(code: string) {
  const value = code.trim()
  if (!value || value.includes("\n")) return false
  return /^(?:-?\d+(?:\.\d+)?|true|false|absent|present\([^\n]*\)|perfect\([^\n]*\)|imperfect\([^\n]*\))$/.test(value)
}

// A ```aside block is a collapsed note: its first line is the title shown when closed, and the rest
// is ordinary markdown, which may hold its own program blocks.
function Aside({ text, version }: { text: string; version: string }) {
  const [title, ...rest] = text.split("\n")
  return (
    <details className="docs-aside">
      <summary>{title.trim()}</summary>
      <div className="docs-aside-body">
        <MarkdownBody markdown={rest.join("\n")} version={version} />
      </div>
    </details>
  )
}

export function MarkdownDocument({ markdown, version }: { markdown: string; version: string }) {
  return (
    <div className="docs-prose">
      <MarkdownBody markdown={markdown} version={version} />
    </div>
  )
}

function MarkdownBody({ markdown, version }: { markdown: string; version: string }) {
  return (
    <ReactMarkdown
      remarkPlugins={[remarkGfm]}
      rehypePlugins={[rehypeSlug]}
      components={{
        h2: (props) => <Heading level={2} {...props} />,
        h3: (props) => <Heading level={3} {...props} />,
        a: ({ href, children }) => (
          <DocumentationLink href={href} version={version}>{children}</DocumentationLink>
        ),
        pre: ({ children }) => <>{children}</>,
        code: ({ className, children }) => {
          const code = String(children).replace(/\n$/, "")
          const match = /language-([\w-]+)/.exec(className ?? "")
          const language = match?.[1]?.toLowerCase()
          const block = Boolean(match) || code.includes("\n")

          if (!block) {
            return <code className={className}>{children}</code>
          }

          if (language === "program") return <ProgramBlock spec={code} version={version} />
          if (language === "aside") return <Aside text={code} version={version} />

          if (language === "sh" || language === "shell" || language === "bash" || language === "zsh") {
            return <TerminalBlock code={code} />
          }

          if (language === "toml") return <ConfigBlock code={code} />
          if (language === "json") return <JsonBlock code={code} />
          if (language === "lark" || language === "grammar") return <GrammarBlock code={code} />
          if (language === "usage") return <UsageBlock code={code} />
          if (language === "result" || language === "output") return <ResultBlock code={code} />

          if (!language || language === "text" || language === "plaintext") {
            if (looksLikeUsage(code)) return <UsageBlock code={code} />
            if (looksLikeResult(code)) return <ResultBlock code={code} />
            return <TextBlock code={code} />
          }

          return <CodeBlock code={code} language={language} />
        },
        table: ({ children, ...props }) => (
          <div className="display-frame table-frame">
            <div className="display-block-header">
              <div className="display-block-title">
                <span className="display-block-label">Table</span>
              </div>
            </div>
            <div className="docs-table-wrap">
              <table {...props}>{children}</table>
            </div>
          </div>
        ),
      }}
    >
      {markdown}
    </ReactMarkdown>
  )
}
