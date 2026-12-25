[(line_comment) (block_comment)] @comment
[(int_literal) (float_literal)] @number
(bool_literal) @boolean
(type_declaration) @type
(function_declaration (identifier) @function)
(attribute) @attribute
["fn" "var" "let" "return" "struct" "if" "else" "for"] @keyword
