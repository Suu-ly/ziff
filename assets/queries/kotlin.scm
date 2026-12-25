[(line_comment) (block_comment) (shebang)] @comment
[(number_literal) (float_literal)] @number
[(string_literal) (multiline_string_literal) (character_literal)] @string
(escape_sequence) @string.special
[(class_modifier) (visibility_modifier) (inheritance_modifier) (function_modifier)
 (member_modifier) (parameter_modifier) (platform_modifier)] @keyword
["class" "interface" "object" "fun" "val" "var" "typealias" "constructor"
 "package" "import" "return" "if" "else" "for" "while" "do" "when"
 "try" "catch" "finally" "throw" "in" "is" "as" "by" "where" "init"] @keyword
["this" "super"] @variable.builtin
(user_type (identifier) @type)
(function_declaration (identifier) @function)
(call_expression (identifier) @function)
(class_declaration (identifier) @type)
((identifier) @constant.builtin (#any-of? @constant.builtin "true" "false" "null"))
["+" "-" "*" "/" "=" "==" "!=" "&&" "||" "?:" "->"] @operator
["(" ")" "[" "]" "{" "}" "," "." ":"] @punctuation
(parameter (identifier) @variable.parameter)
(class_parameter (identifier) @variable.parameter)
(navigation_expression (identifier) @property .)
(call_expression (navigation_expression (identifier) @function.method .))
((identifier) @variable.builtin (#any-of? @variable.builtin "it" "field"))
((identifier) @boolean (#any-of? @boolean "true" "false"))
((user_type (identifier) @type.builtin) (#match? @type.builtin "^(String|Char|Boolean|U?(Byte|Int|Long|Short)|Float|Double|Unit|Any|Nothing)$"))
["if" "else" "return" "when" "for" "while" "throw" "try" "catch"] @keyword.control
