(parameter_declaration name: (identifier) @variable.parameter)
(variadic_parameter_declaration name: (identifier) @variable.parameter)
(const_spec name: (identifier) @constant)
(call_expression function: (identifier) @function)
(call_expression function: (selector_expression field: (field_identifier) @function.method))
(function_declaration name: (identifier) @function)
(method_declaration name: (field_identifier) @function.method)
[(true) (false)] @boolean
(package_identifier) @namespace
((type_identifier) @type.builtin (#match? @type.builtin "^(bool|string|byte|rune|error|any|u?int(8|16|32|64)?|float(32|64))$"))
(label_name) @label
(keyed_element . (literal_element (identifier) @property))
(method_elem name: (field_identifier) @function.method)
((call_expression function: (identifier) @function.builtin)
 (#match? @function.builtin "^(len|cap|make|append|clear|delete|copy|new|close|recover|panic|print|println|complex|real|imag|max|min)$"))
["(" ")" "[" "]" "{" "}" "." "," ":" ";"] @punctuation
["if" "else" "return" "switch" "case" "for" "select" "break" "continue" "goto"] @keyword.control
