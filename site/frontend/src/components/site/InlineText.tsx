import ReactMarkdown from "react-markdown"

// Renders one paragraph of authored text, keeping its inline code and emphasis.
export function InlineText({ text }: { text: string }) {
  return (
    <ReactMarkdown
      allowedElements={["p", "code", "em", "strong"]}
      unwrapDisallowed
      components={{ p: ({ children }) => <>{children}</> }}
    >
      {text}
    </ReactMarkdown>
  )
}
