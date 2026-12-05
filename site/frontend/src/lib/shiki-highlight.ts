import "server-only"

import { createHighlighter } from "shiki"
import type { HighlightedCode } from "@/lib/highlight-types"
import {
  larkLanguage,
  ravaDarkTheme,
  ravaLightTheme,
} from "@/lib/code-themes"
import { highlightRava, captureScope } from "@/lib/rava-highlight.mjs"

const BUNDLED_LANGUAGES = [
  "bash",
  "css",
  "go",
  "html",
  "javascript",
  "json",
  "jsx",
  "python",
  "rust",
  "toml",
  "tsx",
  "typescript",
  "yaml",
] as const

const LANGUAGE_ALIASES: Record<string, string> = {
  sh: "bash",
  shell: "bash",
  shellscript: "bash",
  zsh: "bash",
  js: "javascript",
  mjs: "javascript",
  cjs: "javascript",
  ts: "typescript",
  py: "python",
  rs: "rust",
  yml: "yaml",
  xml: "html",
  svg: "html",
  markup: "html",
  grammar: "rava-grammar",
  lark: "rava-grammar",
  text: "text",
  plaintext: "text",
  txt: "text",
}

let highlighterPromise: ReturnType<typeof createHighlighter> | undefined

function getHighlighter() {
  highlighterPromise ??= createHighlighter({
    themes: [ravaLightTheme, ravaDarkTheme],
    langs: [larkLanguage, ...BUNDLED_LANGUAGES],
  })
  return highlighterPromise
}

function normalizeLanguage(language: string) {
  const lower = language.toLowerCase()
  if (lower === "rava" || lower === "rava-grammar") return lower
  return LANGUAGE_ALIASES[lower] ?? lower
}

export async function highlightCode(code: string, language: string): Promise<HighlightedCode> {
  const normalized = normalizeLanguage(language)
  if (normalized === "rava") {
    return highlightRava(code).map((line) => line.map((token) => {
      const scope = captureScope(token.capture)
      const light = themeStyle(ravaLightTheme, scope)
      const dark = themeStyle(ravaDarkTheme, scope)
      return {
        content: token.content,
        light: light.foreground ?? "#132832",
        dark: dark.foreground ?? "#E8F5F8",
        fontStyle: (dark.fontStyle?.includes("italic") ? 1 : 0)
          | (dark.fontStyle?.includes("bold") ? 2 : 0)
          | (dark.fontStyle?.includes("underline") ? 4 : 0),
      }
    }))
  }
  const highlighter = await getHighlighter()
  const loaded = highlighter.getLoadedLanguages()
  const lang = loaded.includes(normalized) ? normalized : "text"

  const tokenLines = highlighter.codeToTokensWithThemes(code, {
    lang: lang as never,
    themes: {
      light: ravaLightTheme,
      dark: ravaDarkTheme,
    },
  })

  return tokenLines.map((line) =>
    line.map((token) => ({
      content: token.content,
      light: token.variants.light.color ?? "#132832",
      dark: token.variants.dark.color ?? "#E8F5F8",
      fontStyle: token.variants.dark.fontStyle ?? 0,
    })),
  )
}

function themeStyle(theme: typeof ravaLightTheme, scope: string) {
  let style: { foreground?: string; fontStyle?: string } = {}
  for (const rule of theme.settings ?? []) {
    const scopes = Array.isArray(rule.scope) ? rule.scope : rule.scope?.split(",")
    if (!scopes || scopes.some((name) => scope === name.trim() || scope.startsWith(name.trim() + "."))) {
      style = { ...style, ...rule.settings }
    }
  }
  return style
}
