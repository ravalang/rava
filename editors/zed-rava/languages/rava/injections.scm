(native_literal
  format: "json"
  body: (native_body) @injection.content
  (#set! injection.language "json"))

(native_literal
  format: "html"
  body: (native_body) @injection.content
  (#set! injection.language "html"))

(native_literal
  format: "markdown"
  body: (native_body) @injection.content
  (#set! injection.language "markdown"))

(native_literal
  format: "jsx"
  body: (native_body) @injection.content
  (#set! injection.language "javascript"))
