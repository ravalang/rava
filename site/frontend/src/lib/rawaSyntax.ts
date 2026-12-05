export const ravaGrammar = {
  name: "rava",
  scopeName: "source.rava",
  patterns: [
    {
      name: "keyword.control.rava",
      match: "\\b(def|ret|requires|call|let|be|when|then|otherwise|take|yield|from|type|has|is|either|or|with|as|of|at|by|for|not|and|return|finish|next|repeat)\\b"
    },
    {
      name: "entity.name.type.rava",
      match: "\\b(Int|Nat|Number|String|Bool|Option|Outcome|Unit|List|Set|Dictionary|Series)\\b"
    },
    {
      name: "constant.language.rava",
      match: "\\b(true|false|present|absent|perfect|imperfect)\\b"
    },
    {
      name: "constant.numeric.rava",
      match: "\\b\\d+(\\.\\d+)?\\b"
    },
    {
      name: "string.quoted.double.rava",
      begin: "\"",
      end: "\"",
      patterns: [
        {
          name: "constant.character.escape.rava",
          match: "\\\\."
        }
      ]
    },
    {
      name: "comment.line.number-sign.rava",
      match: "#.*$"
    },
    {
      name: "variable.language.rava",
      match: "\\b(it)\\b"
    }
  ]
}
