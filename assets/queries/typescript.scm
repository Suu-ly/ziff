; Refine the bundled queries after their generic identifier and keyword rules.
["class" "const" "enum" "function" "interface" "let" "var" "=>"] @keyword.declaration
(type_alias_declaration "type" @keyword.declaration)
["async" "abstract" "declare" "extends" "implements" "private" "protected"
 "public" "readonly" "static" "override"] @keyword.modifier
["of" "in" "instanceof" "typeof" "delete"] @keyword.expression
"new" @keyword.new
(as_expression "const" @keyword.modifier)
(predefined_type "void" @type.builtin)
(literal_type (null) @type.builtin)

; Capitalization alone doesn't distinguish types, components, or imports.
(identifier) @variable
((identifier) @constant (#match? @constant "^[A-Z_][A-Z0-9_]+$"))
((property_identifier) @property.constant (#match? @property.constant "^[A-Z_][A-Z0-9_]+$"))
(import_specifier name: (identifier) @variable.import alias: (identifier))
(shorthand_property_identifier) @property
(shorthand_property_identifier_pattern) @property
(this) @variable.this
(super) @variable.super
[(true) (false)] @boolean
(class_declaration name: (type_identifier) @type.class)
(constraint (type_identifier) @type.parameter)
(type_parameter name: (type_identifier) @type.parameter)
(type_arguments (type_identifier) @type.parameter)
(nested_type_identifier module: (identifier) @type)
(extends_clause value: (identifier) @type.inherited)
(extends_clause value: (member_expression
  object: (identifier) @type
  property: (property_identifier) @type.inherited))
(enum_declaration name: (identifier) @type)
(enum_body (property_identifier) @constant)
(enum_assignment name: (property_identifier) @constant)
(pair key: (property_identifier) @property.key)
(pair_pattern key: (property_identifier) @property.signature)
(property_signature name: (property_identifier) @property.signature)
(public_field_definition name: (property_identifier) @property.signature)
(property_signature name: (property_identifier) @function.method type: (type_annotation (function_type)))
(pair key: (property_identifier) @function value: [(function_expression) (arrow_function)])
(function_declaration name: (identifier) @function)
(function_expression name: (identifier) @function)
(function_signature name: (identifier) @function)
(generator_function_declaration name: (identifier) @function)
(variable_declarator name: (identifier) @function.arrow value: [(arrow_function) (function_expression)])
(assignment_expression left: (identifier) @function.arrow right: [(arrow_function) (function_expression)])
(call_expression function: (identifier) @function)
(call_expression function: (member_expression property: (property_identifier) @function.method))
(new_expression constructor: (identifier) @type.class)
(method_signature name: (property_identifier) @function.method)
((method_definition name: (property_identifier) @keyword.declaration)
 (#eq? @keyword.declaration "constructor"))

; Capture only the bindings, leaving type annotations and default expressions alone.
(required_parameter pattern: (identifier) @variable.parameter)
(optional_parameter pattern: (identifier) @variable.parameter)
(arrow_function parameter: (identifier) @variable.parameter)
(required_parameter (rest_pattern (identifier) @variable.parameter))
(required_parameter (array_pattern (identifier) @variable.parameter))
(required_parameter (object_pattern
  [(shorthand_property_identifier_pattern) @variable.parameter
   (object_assignment_pattern left: (shorthand_property_identifier_pattern) @variable.parameter)
   (pair_pattern value: (identifier) @variable.parameter)
   (rest_pattern (identifier) @variable.parameter)]))

(type_annotation ":" @punctuation)
(ternary_expression ["?" ":"] @punctuation)
(optional_parameter "?" @operator)
(property_signature "?" @operator)
(method_signature "?" @operator)
(spread_element "..." @operator)
(rest_pattern "..." @operator)
["." (optional_chain)] @punctuation.accessor
["(" ")" "[" "]" "{" "}"] @punctuation.bracket
(type_parameters ["<" ">"] @punctuation.bracket)
(type_arguments ["<" ">"] @punctuation.bracket)
(statement_block ["{" "}"] @punctuation.block)
(for_in_statement ["(" ")"] @punctuation.call)
(named_imports ["{" "}"] @punctuation.block)
(named_imports "," @punctuation.inner)
(arguments ["(" ")"] @punctuation.call)
(parenthesized_expression ["(" ")"] @punctuation.call)
(array ["[" "]"] @punctuation.call)
(array_type ["[" "]"] @punctuation.call)
(pair ":" @punctuation.key)
(pair_pattern ":" @punctuation.destructure)
(required_parameter (object_pattern (pair_pattern ":" @punctuation.binding)))
(required_parameter (object_pattern ["{" "}"] @punctuation.binding))
(string ["'" "\""] @string.quote)
(escape_sequence) @string.escape
(template_string "`" @string.template)
(template_substitution "${" @punctuation.template "}" @punctuation.template)
(regex "/" @regex.delimiter)
(regex_flags) @regex.flags
(template_substitution) @scope.template

; Bindings that sit outside an ordinary parameter list.
(catch_clause parameter: (identifier) @variable.parameter)
(index_signature name: (identifier) @variable.parameter)
(type_predicate name: (identifier) @variable.parameter)
(required_parameter (array_pattern (assignment_pattern left: (identifier) @variable.parameter)))
(required_parameter (object_pattern (pair_pattern value: (assignment_pattern left: (identifier) @variable.parameter))))
(template_literal_type) @string
(template_type) @scope.template
(template_type ["${" "}"] @punctuation.template)
(private_property_identifier) @property
(method_definition name: (private_property_identifier) @function.method)
(call_expression function: (member_expression property: (private_property_identifier) @function.method))
(this_type) @type.builtin
((call_expression function: (member_expression object: (identifier) @type))
 (#match? @type "^(Array|ArrayBuffer|BigInt|Boolean|DataView|Date|Error|Function|Map|Number|Object|Promise|Proxy|RegExp|Set|String|Symbol|TypeError|WeakMap|WeakSet)$"))
