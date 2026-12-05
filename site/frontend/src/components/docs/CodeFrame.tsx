"use client"

import * as React from "react"
import { Check, Copy, WrapText } from "lucide-react"
import type { HighlightedCode, HighlightToken } from "@/lib/highlight-types"
import { cn } from "@/lib/utils"

export type DisplayBlockLabel =
  | "Code"
  | "Terminal"
  | "Result"
  | "Usage"
  | "Config"
  | "JSON"
  | "Grammar"
  | "Text"

export type DisplaySection = {
  label: DisplayBlockLabel
  code: string
  highlighted?: HighlightedCode
  meta?: string
  lineNumbers?: boolean
  firstLine?: number
  /** Lines, counted like the line numbers, that the display opens on (see SourceSection). */
  focus?: { from: number; through: number }
  prompt?: boolean
  wrappable?: boolean
}

async function writeClipboard(value: string) {
  if (navigator.clipboard?.writeText) {
    try {
      await navigator.clipboard.writeText(value)
      return
    } catch {
      // Local HTTP and restricted browser contexts use the fallback below.
    }
  }

  const textarea = document.createElement("textarea")
  textarea.value = value
  textarea.setAttribute("readonly", "")
  textarea.style.position = "fixed"
  textarea.style.opacity = "0"
  textarea.style.pointerEvents = "none"
  document.body.appendChild(textarea)
  textarea.select()
  const copied = document.execCommand("copy")
  textarea.remove()
  if (!copied) throw new Error("Clipboard copy failed")
}

function CopyAction({ value }: { value: string }) {
  const [copied, setCopied] = React.useState(false)

  async function copy() {
    try {
      await writeClipboard(value)
      setCopied(true)
      window.setTimeout(() => setCopied(false), 1400)
    } catch {
      setCopied(false)
    }
  }

  const label = copied ? "Copied" : "Copy"

  return (
    <button type="button" onClick={copy} className="block-action" aria-label={label} title={label}>
      {copied
        ? <Check className="size-3.5" aria-hidden="true" />
        : <Copy className="size-3.5" aria-hidden="true" />}
    </button>
  )
}

function WrapAction({
  wrapped,
  onChange,
}: {
  wrapped: boolean
  onChange: (wrapped: boolean) => void
}) {
  const label = wrapped ? "Disable wrapping" : "Enable wrapping"

  return (
    <button
      type="button"
      className={cn("block-action", wrapped && "block-action-active")}
      aria-label={label}
      title={label}
      aria-pressed={wrapped}
      onClick={() => onChange(!wrapped)}
    >
      <WrapText className="size-3.5" aria-hidden="true" />
    </button>
  )
}

function BlockHeader({
  section,
  wrapped,
  onWrapChange,
}: {
  section: DisplaySection
  wrapped?: boolean
  onWrapChange?: (value: boolean) => void
}) {
  return (
    <div className="display-block-header">
      <div className="display-block-title">
        <span className="display-block-label">{section.label}</span>
        {section.meta ? <span className="display-block-meta">{section.meta}</span> : null}
      </div>
      <div className="display-block-actions">
        {section.wrappable && typeof wrapped === "boolean" && onWrapChange ? (
          <WrapAction wrapped={wrapped} onChange={onWrapChange} />
        ) : null}
        <CopyAction value={section.code} />
      </div>
    </div>
  )
}

function tokenStyle(token: HighlightToken) {
  const italic = Boolean(token.fontStyle & 1)
  const bold = Boolean(token.fontStyle & 2)
  const underline = Boolean(token.fontStyle & 4)

  return {
    "--token-light": token.light,
    "--token-dark": token.dark,
    fontStyle: italic ? "italic" : undefined,
    fontWeight: bold ? 650 : undefined,
    textDecoration: underline ? "underline" : undefined,
  } as React.CSSProperties
}

function TokenLine({ tokens }: { tokens: HighlightToken[] }) {
  if (tokens.length === 0) return <>{" "}</>

  return (
    <>
      {tokens.map((token, index) => (
        <span key={index} className="shiki-token" style={tokenStyle(token)}>
          {token.content}
        </span>
      ))}
    </>
  )
}

// A display with a focus holds the whole file but opens on the focused lines: its height fits
// them and it is scrolled to the first one. Wrapped lines change the heights, so they are
// measured in the browser, again whenever the text reflows. Before that, CSS estimates the height
// from the number of lines (--focus-lines).
function useFocusedScroll(
  scroller: React.RefObject<HTMLDivElement | null>,
  focus: DisplaySection["focus"],
  firstLine: number,
  wrapped: boolean,
) {
  const from = focus?.from
  const through = focus?.through

  React.useLayoutEffect(() => {
    const element = scroller.current
    if (!element || from === undefined || through === undefined) return

    let width = -1
    const place = () => {
      const lines = element.querySelectorAll<HTMLElement>(".source-line")
      const first = lines[from - firstLine]
      const last = lines[through - firstLine]
      if (!first || !last) return
      // Cut at line edges so no part of a neighbouring line shows; at either end of the file the
      // display keeps its usual padding.
      const top = first === lines[0] ? 0 : first.offsetTop
      const bottom = last === lines[lines.length - 1] ? element.scrollHeight : last.offsetTop + last.offsetHeight
      element.style.maxHeight = `${bottom - top}px`
      element.scrollTop = top
    }

    place()
    const code = element.firstElementChild
    if (!code) return
    const observer = new ResizeObserver(() => {
      if (element.clientWidth === width) return
      width = element.clientWidth
      place()
    })
    observer.observe(code)
    return () => observer.disconnect()
  }, [scroller, from, through, firstLine, wrapped])
}

function SourceSection({
  section,
  wrapped,
}: {
  section: DisplaySection
  wrapped: boolean
}) {
  const lines = section.highlighted ?? []
  const firstLine = section.firstLine ?? 1
  const scroller = React.useRef<HTMLDivElement>(null)
  const focus = section.focus
  useFocusedScroll(scroller, focus, firstLine, wrapped)

  return (
    <div
      ref={scroller}
      className={cn("display-scroll source-scroll", focus && "source-scroll-focused", wrapped ? "display-wrap" : "display-nowrap")}
      style={focus ? ({ "--focus-lines": focus.through - focus.from + 1 } as React.CSSProperties) : undefined}
    >
      <div className="source-code" role="presentation">
        {lines.map((tokens, index) => (
          <div className="source-line" key={index}>
            <span className="source-line-number" aria-hidden="true">{firstLine + index}</span>
            <code className="source-line-code"><TokenLine tokens={tokens} /></code>
          </div>
        ))}
      </div>
    </div>
  )
}

function PromptedLines({
  section,
  wrapped,
}: {
  section: DisplaySection
  wrapped: boolean
}) {
  const lines = section.highlighted ?? []
  const rawLines = section.code.split("\n")
  const prompts = rawLines.map((raw, index) => {
    if (!raw.trim()) return ""
    return index > 0 && rawLines[index - 1].trimEnd().endsWith("\\") ? "> " : "$ "
  })

  return (
    <pre className={cn("plain-display-canvas terminal-canvas-v2", wrapped ? "display-wrap" : "display-nowrap")}>
      <code>
        {rawLines.map((raw, index) => {
          return (
            <React.Fragment key={index}>
              <span className="terminal-prompt">{prompts[index]}</span>
              <TokenLine tokens={lines[index] ?? []} />
              {index < rawLines.length - 1 ? "\n" : null}
            </React.Fragment>
          )
        })}
      </code>
    </pre>
  )
}

function PlainSection({
  section,
  wrapped,
}: {
  section: DisplaySection
  wrapped: boolean
}) {
  if (section.prompt) {
    return <PromptedLines section={section} wrapped={wrapped} />
  }

  if (!section.highlighted) {
    return (
      <pre className={cn(
        "plain-display-canvas",
        section.label === "Result" && "result-text",
        wrapped ? "display-wrap" : "display-nowrap",
      )}>
        <code>{section.code}</code>
      </pre>
    )
  }

  return (
    <pre className={cn("plain-display-canvas", wrapped ? "display-wrap" : "display-nowrap")}>
      <code>
        {section.highlighted.map((tokens, index) => (
          <React.Fragment key={index}>
            <TokenLine tokens={tokens} />
            {index < section.highlighted!.length - 1 ? "\n" : null}
          </React.Fragment>
        ))}
      </code>
    </pre>
  )
}

function Section({
  section,
  first,
}: {
  section: DisplaySection
  first: boolean
}) {
  const [wrapped, setWrapped] = React.useState(true)

  return (
    <section className={cn(
      first ? "display-primary-section" : "display-subsection",
      section.label === "Result" && "display-result-section",
    )}>
      <BlockHeader section={section} wrapped={wrapped} onWrapChange={setWrapped} />
      {section.lineNumbers ? (
        <SourceSection section={section} wrapped={wrapped} />
      ) : (
        <div className="display-scroll">
          <PlainSection section={section} wrapped={wrapped} />
        </div>
      )}
    </section>
  )
}

export function CodeFrame({
  sections,
  className,
}: {
  sections: DisplaySection[]
  className?: string
}) {
  return (
    <div className={cn("display-frame", className)}>
      {sections.map((section, index) => (
        <Section
          key={[section.label, section.meta ?? "", index].join(":")}
          section={section}
          first={index === 0}
        />
      ))}
    </div>
  )
}
