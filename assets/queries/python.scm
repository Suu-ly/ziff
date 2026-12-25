(parameters (identifier) @variable.parameter)
(parameters (typed_parameter (identifier) @variable.parameter))
(default_parameter name: (identifier) @variable.parameter)
(typed_default_parameter name: (identifier) @variable.parameter)
[(list_splat_pattern (identifier) @variable.parameter)
 (dictionary_splat_pattern (identifier) @variable.parameter)
 (lambda_parameters (identifier) @variable.parameter)]
(class_definition name: (identifier) @type)
(call function: (attribute attribute: (identifier) @function.method))
(keyword_argument name: (identifier) @property)
[(true) (false)] @boolean
((identifier) @variable.builtin (#any-of? @variable.builtin "self" "cls"))
((identifier) @type.builtin (#any-of? @type.builtin "int" "str" "float" "dict" "list" "tuple" "bool" "set" "bytes"))
(interpolation) @scope.template
(interpolation ["{" "}"] @punctuation)
((call function: (identifier) @type.class) (#match? @type.class "^_*[A-Z]"))
["if" "elif" "else" "for" "while" "return" "raise" "try" "except" "finally" "with" "continue" "break" "yield"] @keyword.control
["(" ")" "[" "]" "{" "}" "," ":" "."] @punctuation
