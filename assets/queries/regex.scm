(pattern) @string.special
(character_class) @regex.set
(class_range) @regex.range
["[" "]"] @regex.bracket
(character_class "^" @regex.negation)
[(start_assertion) (end_assertion) (boundary_assertion) (non_boundary_assertion)] @regex.anchor
[(character_class_escape) (any_character)] @regex.character
[(control_escape) (identity_escape) (unicode_character_escape) (decimal_escape)] @regex.escape
["+" "*" "?" (count_quantifier)] @regex.quantifier
"|" @regex.alternative
["(" ")" "(?:" "(?<"] @regex.group
