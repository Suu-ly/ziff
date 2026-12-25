(comment) @comment
(number_literal) @number
[(primitive_type) (type_identifier)] @type
(function_declarator declarator: (identifier) @function)
(call_expression function: (identifier) @function)
["return" "if" "else" "for" "while" "struct"] @keyword
