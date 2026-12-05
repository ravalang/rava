export type HighlightToken = {
  content: string
  light: string
  dark: string
  fontStyle: number
}

export type HighlightLine = HighlightToken[]

export type HighlightedCode = HighlightLine[]
