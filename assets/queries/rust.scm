(parameter pattern: (identifier) @variable.parameter)
(field_expression field: (field_identifier) @property)
(call_expression function: (field_expression field: (field_identifier) @function.method))
(macro_invocation macro: (identifier) @function.macro)
(boolean_literal) @boolean
(lifetime) @label
((identifier) @type (#match? @type "^[A-Z]"))
((identifier) @constant (#match? @constant "^_*[A-Z][A-Z0-9_]*$"))
(shorthand_field_identifier) @property
(macro_invocation "!" @function.macro)
(enum_variant name: (identifier) @type)
["if" "else" "return" "match" "for" "loop" "while" "break" "continue"] @keyword.control
