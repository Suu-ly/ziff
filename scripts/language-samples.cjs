// Mark a representative token in its native TextMate context with |.
// Roles without a language override inherit the corresponding generic style.
const python = {
  comment: '# |note', 'keyword.control':'def f():\n    |return 1', keyword: '|def f(): pass', function: 'def |f(): pass',
  'function.method': 'x.|read()', 'function.builtin': '|print(x)',
  'variable.parameter': 'def f(|name: str): pass', 'variable.builtin': 'def f(|self): pass',
  variable: '|val = 2', property: 'x.|name', type: 'class |Widget: pass', 'type.builtin': 'x: |str',
  boolean: 'x = |True', 'constant.builtin': 'x = |None', number: 'x = |12',
  string: 'x = "|abc"', operator: 'x |+ y', constant: '|MAX = 1',
};
const css = {
  tag: '|div {}', property: 'a { |color: red; }', type: '.|card {}', number: 'a { padding: |4px; }',
  'string.special': 'a { color: |#123456; }', string: 'a { content: "|hello"; }',
  keyword: '|@import "base";', function: 'a { color: |var(--x); }', comment: '/* |note */',
  variable: 'a { |--x: 1; }', punctuation: 'a { color|: red; }',
};
const html = {
  tag: '<|button />', attribute: '<a |href="a">', string: '<a href="|a">',
  punctuation: '|<span>', comment: '<!-- |note -->', constant: '|<!DOCTYPE html>',
};
const json = {
  property: '{"|key": 2}', string: '{"k": "|value"}', number: '[|1]', boolean: '[|true]',
  'constant.builtin': '[|null]', punctuation: '{"k"|: 1}', 'string.escape': '["|\\n"]',
};
const native = (keyword, signature) => ({
  'keyword.control': keyword+' main() { |return }', keyword: '|'+keyword+' main() {}', function: keyword+' |main() {}',
  'variable.parameter': keyword+' main('+signature+') {}', 'function.method': 'obj.|read()',
  type: 'class |Widget {}', property: 'obj.|name', string: '"|abc"', number: '|42',
  comment: '// |note', operator: 'x |+ y', boolean: '|true', variable: '|data',
});
module.exports = {
  py: ['source.python', python],
  css: ['source.css', css], less: ['source.css.less', {...css, variable:'|@color: red;'}],
  scss: ['source.css.scss', {...css, variable:'|$color: red;'}],
  json: ['source.json', json], jsonc: ['source.json.comments', {...json, comment:'// |note'}],
  html: ['text.html.basic', html], xml: ['text.xml', html],
  go: ['source.go', {...native('func','|x int'), type: 'type |User struct {}',
    'type.builtin': 'var x |int', namespace: 'package |main', constant: 'const |Pi = 3'}],
  kt: ['source.kotlin', native('fun','|x: Int')],
  swift: ['source.swift', {...native('func','|x: Int'), 'type.builtin':'let x: |Int'}],
  rs: ['source.rust', {...native('fn','|x: usize'), type:'struct |User {}',
    'type.builtin':'let x: |usize;', 'function.macro':'|println!("hi")', 'variable.builtin': 'fn foo(&|self) {}'}],
  yaml: ['source.yaml', {property:'|key: name',string:'x: |text',number:'x: |1',boolean:'x: |true',
    'constant.builtin':'x: |null',comment:'# |note', punctuation:'x|: y'}],
  bash: ['source.shell', {keyword:'|export x=1','keyword.control':'|if true; then exit; fi', comment:'# |note',function:'|echo foo',
    string:'echo "|word"',variable:'echo $|foo', number:'exit |1',operator:'echo x |&& echo y'}],
  md: ['text.html.markdown', {'text.strikethrough':'~~|old~~','text.title':'# |Title','text.literal':'`|code`','text.uri':'[x](|https://x)',
    'text.strong':'**|bold**','text.emphasis':'*|italic*','text.reference':'[|docs](url)', punctuation:'|# Title'}],
  sql: ['source.sql',{keyword:'|SELECT x FROM data',function:'SELECT |COUNT(*) FROM t',string:"SELECT '|x'",
    number:'SELECT |42',operator:'SELECT 1 |= 2',comment:'-- |note',variable:'SELECT |x FROM t'}],
  lua: ['source.lua',{keyword:'|local n = 1',function:'function |f() end',number:'x = |1',comment:'-- |note',string:'x="|txt"'}],
  graphql: ['source.graphql',{keyword:'|query Q { value }',function:'query |Q { x }',property:'query Q { |value }',
    variable:'query Q(|$x: Int) { x }', type:'type |User { x: Int }',comment:'# |note',string:'query { x(name: "|a") }'}],
  toml: ['source.toml',{property:'|name = 1',string:'key = "|abc"',number:'key = |1',boolean:'key = |true',comment:'# |note'}],
  glsl: ['source.glsl',{type:'|float x;',keyword:'|return 0;',function:'void |main() {}',number:'int x = |1;',comment:'// |note'}],
  wgsl: ['source.wgsl',{keyword:'|fn main() {}',function:'fn |main() {}',type:'let x: |f32;',number:'let x = |1;',comment:'// |note'}],
  angular: ['text.html.basic', html],
  jsdoc: ['source.ts',{keyword:'/**\n * |@param {string} x\n */','variable.parameter':'/**\n * @param {string} |x\n */',type:'/**\n * @param {|string} x\n */'}],
  latex: ['text.tex.latex',{function:'|\\alpha',number:'$|1$',operator:'$x |+ y$'}],
};
