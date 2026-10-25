; Comments and literals
(comment) @comment
(string) @string
(text_literal) @string
(template_text) @string
(integer) @number
(number) @number
(percent) @number
(duration) @number
["true" "false"] @boolean

; Native-format literals
(native_literal
  format: _ @tag)
(native_literal "\"\"\"" @punctuation.special)
(interpolation ["$" "{" "}"] @punctuation.special)

; Definitions and calls
(function_definition
  name: (definition_phrase) @function.definition)
(call_expression
  function: (qualified_call_name) @function.call)
(function_reference
  function: (qualified_name) @function)
(comparison_clause
  key: (qualified_name) @function)

; Types, variants, constructors
(record_declaration
  name: (type_identifier) @type)
(variant_declaration
  name: (type_identifier) @type)
(alias_declaration
  name: (type_identifier) @type)
(variant_case
  name: (type_identifier) @variant)
(construction
  constructor: (constructor) @constructor)
(nullary_variant) @constructor
(capital_path) @type
(record_value
  type: (variant_path) @type)
(inner_pattern
  (variant_path) @type)

((type_identifier) @type.builtin
  (#any-of? @type.builtin "String" "Int" "Number" "Bool" "Unit" "List" "Set" "Option" "Outcome" "Dictionary" "Pair" "Validated" "Function"))

; Variables, parameters, labels, and fields
(identifier) @variable
(parameter
  name: (identifier) @variable.parameter)
(parameter
  label: (label) @label)
(argument
  label: (label) @label)
(field_declaration
  name: (identifier) @property)
(field_value
  name: (identifier) @property)
(projection
  field: (identifier) @property)
(field_pattern
  field: (identifier) @property
  binding: (identifier) @variable)
(let_statement
  name: (identifier) @variable)
(constant_declaration
  name: (identifier) @constant)

; Modules and narrative declarations
(domain_declaration
  name: (module_path) @type)
(import_declaration
  module: (module_path) @type
  alias: (type_identifier) @type)
(rule_declaration
  name: (phrase) @function)
(sentence_rule
  name: (phrase) @function)
(noun_declaration
  name: (identifier) @function)
(members_declaration
  name: (phrase) @function)
(effects
  (type_identifier) @attribute)

; Control and declaration keywords
[
  "public"
  "closed"
  "private"
  "domain"
  "import"
  "as"
  "def"
  "ret"
  "requires"
  "type"
  "has"
  "is"
  "either"
  "or"
  "alias"
  "noun"
  "names"
  "members"
  "use"
  "rule"
  "must"
  "have"
  "let"
  "be"
  "return"
  "yield"
  "perform"
  "when"
  "then"
  "otherwise"
  "repeat"
  "for"
  "each"
  "in"
  "parallel"
  "take"
  "from"
  "keep"
  "those"
  "where"
  "transform"
  "group"
  "sort"
  "ascending"
  "descending"
  "unique"
  "join"
  "left"
  "into"
  "calculate"
  "all"
  "any"
  "none"
  "most"
  "at"
  "least"
  "most"
  "exactly"
  "more"
  "fewer"
  "than"
  "satisfy"
  "satisfies"
  "should"
  "because"
  "skip"
  "stop"
  "next"
  "finish"
] @keyword

[
  "call"
  "function"
  "extract"
] @keyword.function

[
  "+"
  "-"
  "*"
  "/"
  "=="
  "!="
  "<"
  "<="
  ">"
  ">="
  "plus"
  "minus"
  "times"
  "divided"
  "by"
  "and"
  "or"
  "not"
  "?"
  "="
] @operator

[
  "(" ")" "[" "]" "{" "}"
] @punctuation.bracket

[
  "," "." ":" "'s"
] @punctuation.delimiter

; Equality phrase words are operators only in the contextual comparison.
(compare_operator ["equal" "to" "greater" "less" "than" "at" "least" "most"] @operator)
(shared_compare_operator) @operator
