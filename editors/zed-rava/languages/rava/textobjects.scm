(function_definition
  body: (suite) @function.inside) @function.around

[
  (record_declaration)
  (variant_declaration)
  (alias_declaration)
  (rule_declaration)
  (sentence_rule)
  (noun_declaration)
  (members_declaration)
] @class.around

(comment)+ @comment.around
