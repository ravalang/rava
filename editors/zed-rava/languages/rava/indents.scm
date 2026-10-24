; Brackets indent their contents. Blocks are indented by `increase_indent_pattern` in
; config.toml: a line being typed is never inside a finished block, so a rule that needs one
; would put the next line at the margin.
(_ "(" ")" @end) @indent
(_ "[" "]" @end) @indent
(_ "{" "}" @end) @indent

; The blocks whose arms `decrease_indent_patterns` moves back as they are typed.
(match_block) @start.match
(condition_block) @start.match
(take_block) @start.take
