(identifier) @variable
; Capitalization is a fallback. Explicit roles below take precedence.
((identifier) @constant (#match? @constant "^_*[A-Z][A-Z0-9_]*$"))
[(shorthand_property_identifier) (shorthand_property_identifier_pattern)] @variable
[(true) (false)] @boolean
(this) @variable.this
(super) @variable.super
["class" "const" "let" "var" "function" "=>"] @keyword.declaration
["async" "static" "extends"] @keyword.modifier
(escape_sequence) @string.escape
(class_declaration name: (identifier) @type.class)
(function_declaration name: (identifier) @function)
(function_expression name: (identifier) @function)
(variable_declarator name: (identifier) @function.arrow value: [(arrow_function) (function_expression)])
(pair key: (property_identifier) @property.key)
(formal_parameters (identifier) @variable.parameter)
(formal_parameters [(object_pattern (shorthand_property_identifier_pattern) @variable.parameter)
 (rest_pattern (identifier) @variable.parameter)
 (assignment_pattern left: (identifier) @variable.parameter)
 (array_pattern (identifier) @variable.parameter)])
(arrow_function parameter: (identifier) @variable.parameter)
(catch_clause parameter: (identifier) @variable.parameter)
(private_property_identifier) @property
(method_definition name: [(property_identifier) (private_property_identifier)] @function.method)
(call_expression function: (identifier) @function)
(call_expression function: (member_expression property: [(property_identifier) (private_property_identifier)] @function.method))
(new_expression constructor: (identifier) @type)
(template_substitution) @scope.template
(template_substitution "${" @punctuation.template "}" @punctuation.template)
(regex "/" @regex.delimiter)
(regex_flags) @regex.flags
