(domain_declaration
  "domain" @context
  name: (module_path) @name) @item

(import_declaration
  "import" @context
  module: (module_path) @name
  "as" @context
  alias: (type_identifier) @context.extra) @item

(function_definition
  "def" @context
  name: (definition_phrase) @name) @item

(record_declaration
  "type" @context
  name: (type_identifier) @name
  "has" @context) @item

(variant_declaration
  "type" @context
  name: (type_identifier) @name
  "is" @context
  "either" @context) @item

(alias_declaration
  "alias" @context
  name: (type_identifier) @name) @item

(rule_declaration
  "rule" @context
  name: (phrase) @name) @item

(sentence_rule
  "A" @context
  name: (phrase) @name
  "must" @context) @item

(noun_declaration
  "noun" @context
  name: (identifier) @name) @item

(members_declaration
  "members" @context
  name: (phrase) @name) @item
