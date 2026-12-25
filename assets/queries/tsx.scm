; Intrinsic tags keep @tag. Component references have their own type style.
([
  (jsx_opening_element name: (identifier) @type.component)
  (jsx_closing_element name: (identifier) @type.component)
  (jsx_self_closing_element name: (identifier) @type.component)
] (#match? @type.component "^[A-Z]"))

(jsx_opening_element ["<" ">"] @punctuation.tag)
(jsx_closing_element ["</" ">"] @punctuation.tag)
(jsx_self_closing_element ["<" "/>"] @punctuation.tag)
(jsx_expression) @scope.jsx
(jsx_expression ["{" "}"] @punctuation.jsx)
(jsx_text) @text.jsx
(html_character_reference) @constant.entity
