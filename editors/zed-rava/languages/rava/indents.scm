[
  (suite)
  (record_declaration)
  (variant_declaration)
  (match_block)
  (take_block)
  (query_block)
  (repeat_block)
  (for_statement)
] @indent

(match_block) @start.match
(take_block) @start.take

(match_block
  (match_arm)
  (match_arm) @outdent)

(match_block
  (match_arm)
  (otherwise_arm) @outdent)

(query_block
  (query_stage)
  (query_stage) @outdent)

[
  (string)
  (text_literal)
  (native_body)
  (comment)
] @indent.ignore
