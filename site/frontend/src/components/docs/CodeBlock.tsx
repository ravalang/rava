import { CodeFrame, type DisplayBlockLabel, type DisplaySection } from "@/components/docs/CodeFrame"
import { highlightCode } from "@/lib/shiki-highlight"

function terminalCopyValue(code: string) {
  return code
    .split("\n")
    .map((line) => line.replace(/^\s*[$›]\s?/, ""))
    .join("\n")
}

export async function highlightedSection(
  label: DisplayBlockLabel,
  code: string,
  language: string,
  options: {
    meta?: string
    lineNumbers?: boolean
    firstLine?: number
    focus?: { from: number; through: number }
    prompt?: boolean
    wrappable?: boolean
  } = {},
): Promise<DisplaySection> {
  const normalizedCode = label === "Terminal" ? terminalCopyValue(code) : code

  return {
    label,
    code: normalizedCode,
    highlighted: await highlightCode(normalizedCode, language),
    meta: options.meta,
    lineNumbers: options.lineNumbers,
    firstLine: options.firstLine,
    focus: options.focus,
    prompt: options.prompt,
    wrappable: options.wrappable ?? true,
  }
}

export interface CodeBlockProps {
  code: string
  language?: string
  filename?: string
  output?: string
  command?: string
  firstLine?: number
  focus?: { from: number; through: number }
  className?: string
}

export async function CodeBlock({
  code,
  language = "text",
  filename,
  output,
  command,
  firstLine,
  focus,
  className,
}: CodeBlockProps) {
  const sections: DisplaySection[] = [
    await highlightedSection("Code", code, language, {
      meta: filename ?? language,
      lineNumbers: true,
      firstLine,
      focus,
    }),
  ]

  if (command) {
    sections.push(await highlightedSection("Terminal", command, "bash", {
      prompt: true,
    }))
  }

  if (output !== undefined) {
    sections.push({
      label: "Result",
      code: output,
      wrappable: true,
    })
  }

  return <CodeFrame sections={sections} className={className} />
}

export async function TerminalBlock({ code, className }: { code: string; className?: string }) {
  return (
    <CodeFrame
      className={className}
      sections={[await highlightedSection("Terminal", code, "bash", { prompt: true })]}
    />
  )
}

export async function UsageBlock({ code, className }: { code: string; className?: string }) {
  return (
    <CodeFrame
      className={className}
      sections={[await highlightedSection("Usage", code, "bash")]}
    />
  )
}

export async function ConfigBlock({ code, className }: { code: string; className?: string }) {
  return (
    <CodeFrame
      className={className}
      sections={[await highlightedSection("Config", code, "toml", { meta: "TOML" })]}
    />
  )
}

export async function JsonBlock({ code, className }: { code: string; className?: string }) {
  return (
    <CodeFrame
      className={className}
      sections={[await highlightedSection("JSON", code, "json")]}
    />
  )
}

export async function GrammarBlock({ code, className }: { code: string; className?: string }) {
  return (
    <CodeFrame
      className={className}
      sections={[await highlightedSection("Grammar", code, "rava-grammar")]}
    />
  )
}

export function ResultBlock({ code, className }: { code: string; className?: string }) {
  return (
    <CodeFrame
      className={className}
      sections={[{ label: "Result", code, wrappable: true }]}
    />
  )
}

export function TextBlock({ code, className }: { code: string; className?: string }) {
  return (
    <CodeFrame
      className={className}
      sections={[{ label: "Text", code, wrappable: true }]}
    />
  )
}
