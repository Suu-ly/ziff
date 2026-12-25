(word) @string
(variable_name) @variable
(function_definition name: (word) @function)
(command_name (word) @function)
((comment) @keyword (#match? @keyword "^#!"))
[(command_substitution) (process_substitution) (expansion)] @embedded
["if" "then" "elif" "else" "fi" "while" "do" "done" "for" "case" "esac"] @keyword.control
