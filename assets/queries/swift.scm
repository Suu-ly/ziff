(self_expression) @variable.builtin
(function_declaration name: (simple_identifier) @function.method)
(parameter name: (simple_identifier) @variable.parameter)
(parameter external_name: (simple_identifier) @variable.parameter)
(value_argument name: (value_argument_label) @label)
(type_parameter (type_identifier) @property)
["if" (else) "return" "switch" "guard" "for" "while" "break" "continue"] @keyword.control
