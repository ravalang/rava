import type { LanguageRegistration, ThemeRegistrationRaw } from "shiki/types"

export const larkLanguage: LanguageRegistration = {
  name: "rava-grammar",
  displayName: "Rava grammar",
  scopeName: "source.lark.rava",
  repository: {},
  patterns: [
    { match: "//.*$|#.*$", name: "comment.line.rava-grammar" },
    { match: "%[A-Za-z_][A-Za-z0-9_]*", name: "keyword.control.directive.rava-grammar" },
    { match: "^\\s*[!?]?[a-z_][A-Za-z0-9_]*(?=\\s*:)", name: "entity.name.function.rule.rava-grammar" },
    { match: "\\b[A-Z_][A-Z0-9_]*\\b", name: "entity.name.type.token.rava-grammar" },
    { begin: "/", end: "/", name: "string.regexp.rava-grammar" },
    { begin: "\"", end: "\"", name: "string.quoted.double.rava-grammar" },
    { match: "->|\\||\\?|\\*|\\+|:", name: "keyword.operator.rava-grammar" },
    { match: "[()\\[\\]{}]", name: "punctuation.section.rava-grammar" },
  ],
}

const darkSettings = [
  { settings: { foreground: "#E8F5F8" } },
  { scope: ["comment"], settings: { foreground: "#68818D", fontStyle: "italic" } },
  { scope: ["string"], settings: { foreground: "#75E6C6" } },
  { scope: ["constant.numeric", "constant.numeric.percentage", "constant.numeric.duration"], settings: { foreground: "#8EAAFF" } },
  { scope: ["constant.language"], settings: { foreground: "#A4B6FF" } },
  { scope: ["keyword.control"], settings: { foreground: "#45DDF6", fontStyle: "bold" } },
  { scope: ["keyword.other.function"], settings: { foreground: "#24D3F3", fontStyle: "bold" } },
  { scope: ["keyword.operator"], settings: { foreground: "#B4C4CC" } },
  { scope: ["entity.name.function", "entity.name.function.definition"], settings: { foreground: "#E9F7FA" } },
  { scope: ["entity.name.function.call"], settings: { foreground: "#D7F4F3" } },
  { scope: ["entity.name.type", "entity.name.type.definition", "support.type"], settings: { foreground: "#7C9CFF" } },
  { scope: ["variable.other.label", "variable.other.property"], settings: { foreground: "#5DF0D0" } },
  { scope: ["variable.other.interpolation"], settings: { foreground: "#72DDFB" } },
  { scope: ["entity.name.tag"], settings: { foreground: "#58E8D0" } },
  { scope: ["storage.type"], settings: { foreground: "#45DDF6" } },
  { scope: ["punctuation"], settings: { foreground: "#8498A1" } },
  { scope: ["constant.character.escape"], settings: { foreground: "#50D7FF" } },
]

const lightSettings = [
  { settings: { foreground: "#132832" } },
  { scope: ["comment"], settings: { foreground: "#73878E", fontStyle: "italic" } },
  { scope: ["string"], settings: { foreground: "#087D68" } },
  { scope: ["constant.numeric", "constant.numeric.percentage", "constant.numeric.duration"], settings: { foreground: "#355BCB" } },
  { scope: ["constant.language"], settings: { foreground: "#4F62C8" } },
  { scope: ["keyword.control"], settings: { foreground: "#007EAA", fontStyle: "bold" } },
  { scope: ["keyword.other.function"], settings: { foreground: "#006E9E", fontStyle: "bold" } },
  { scope: ["keyword.operator"], settings: { foreground: "#4F6570" } },
  { scope: ["entity.name.function", "entity.name.function.definition"], settings: { foreground: "#122B35" } },
  { scope: ["entity.name.function.call"], settings: { foreground: "#174650" } },
  { scope: ["entity.name.type", "entity.name.type.definition", "support.type"], settings: { foreground: "#3655B4" } },
  { scope: ["variable.other.label", "variable.other.property"], settings: { foreground: "#087E70" } },
  { scope: ["variable.other.interpolation"], settings: { foreground: "#007FA8" } },
  { scope: ["entity.name.tag"], settings: { foreground: "#087E70" } },
  { scope: ["storage.type"], settings: { foreground: "#007EAA" } },
  { scope: ["punctuation"], settings: { foreground: "#6F8189" } },
  { scope: ["constant.character.escape"], settings: { foreground: "#007FA8" } },
]

export const ravaDarkTheme: ThemeRegistrationRaw = {
  name: "rava-dark",
  type: "dark",
  colors: {
    "editor.background": "#061018",
    "editor.foreground": "#E8F5F8",
  },
  settings: darkSettings,
}

export const ravaLightTheme: ThemeRegistrationRaw = {
  name: "rava-light",
  type: "light",
  colors: {
    "editor.background": "#F7FAFB",
    "editor.foreground": "#132832",
  },
  settings: lightSettings,
}
