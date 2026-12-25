// Run with Node, vscode-textmate and vscode-oniguruma. Pass VS Code's extensions
// directory followed by unpacked extension roots. No extensions are executed.
// Sources: VS Code 1.149.1, github-vscode-theme 6.8.0, vsc-material-theme 34.7.16,
// ayu 1.6.0, theme-dracula 2.25.1 and theme-monokai-light 1.2.0.
// Additional grammars: fwcd.kotlin 0.2.37, vscode-graphql-syntax 2.0.1,
// even-better-toml 0.21.2, shader 1.1.5, wgsl-analyzer 0.13.0-dev.
// node scripts/typescript-themes.cjs <builtins> <extension roots...> > assets/themes/typescript.json
const fs = require('node:fs');
const path = require('node:path');
const tm = require('vscode-textmate');
const onig = require('vscode-oniguruma');

const [builtins, ...roots] = process.argv.slice(2);
const extensions = new Map(roots.map(root => {
  const manifest = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
  return [manifest.name, { root, manifest }];
}));

function extension(name, label) {
  const { root, manifest } = extensions.get(name);
  const theme = manifest.contributes.themes.find(theme => theme.label === label);
  return path.join(root, theme.path);
}

const themes = {
  'GitHub Light': extension('github-vscode-theme', 'GitHub Light Default'),
  'GitHub Dark': extension('github-vscode-theme', 'GitHub Dark Default'),
  'Monokai': path.join(builtins, 'theme-monokai/themes/monokai-color-theme.json'),
  'Monokai Light': extension('theme-monokai-light', 'Monokai Light'),
  'VS Code Default Dark': path.join(builtins, 'theme-defaults/themes/2026-dark.json'),
  'VS Code Default Light': path.join(builtins, 'theme-defaults/themes/2026-light.json'),
  'VS Code Dark+': path.join(builtins, 'theme-defaults/themes/dark_plus.json'),
  'VS Code Light+': path.join(builtins, 'theme-defaults/themes/light_plus.json'),
  'Material Default': extension('vsc-material-theme', 'Material Theme'),
  'Material Ocean': extension('vsc-material-theme', 'Material Theme Ocean'),
  'Ayu Dark': extension('ayu', 'Ayu Dark'),
  'Ayu Mirage': extension('ayu', 'Ayu Mirage'),
  'Ayu Light': extension('ayu', 'Ayu Light'),
  'Dracula': extension('theme-dracula', 'Dracula Theme'),
  'Solarized Dark': path.join(builtins, 'theme-solarized-dark/themes/solarized-dark-color-theme.json'),
  'Solarized Light': path.join(builtins, 'theme-solarized-light/themes/solarized-light-color-theme.json'),
};

// Each | marks a token to resolve with the real grammar and theme selector precedence.
const ts = {
  'comment': '// |note',
  'string': 'const s = "|hello";',
  'string.quote': 'const s = |"hello";',
  'string.escape': 'const s = "|\\n";',
  'string.template': 'const s = |`hello`;',
  'punctuation.template': 'const s = `|${user}`;',
  'regex.anchor': 'const re = /|^a/;',
  'regex.bracket': 'const re = /|[a-z]/;',
  'regex.range': 'const re = /[|a-z]/;',
  'regex.set': 'const re = /[|abc]/;',
  'regex.negation': 'const re = /[|^abc]/;',
  'regex.character': 'const re = /|\\d/;',
  'regex.escape': 'const re = /|\\./;',
  'regex.quantifier': 'const re = /a|+/;',
  'regex.group': 'const re = /|(a)/;',
  'regex.alternative': 'const re = /a||b/;',
  'regex.delimiter': 'const re = |/abc/;',
  'regex.flags': 'const re = /abc/|i;',
  'string.special': 'const re = /|abc/;',
  'keyword': '|return x;',
  'keyword.declaration': '|const x = 1;',
  'keyword.modifier': '|async function f() {}',
  'keyword.expression': 'for (const x |of items) {}',
  'keyword.new': 'const x = |new Map();',
  'operator': 'const x |= y;',
  'function': 'function |Card() {}',
  'function.arrow': 'const |Card = () => null;',
  'function.method': 'class C { |render() {} }',
  'type': 'type |Item = string;',
  'type.class': 'class |Widget {}',
  'type.inherited': 'class Widget extends |Base {}',
  'type.parameter': 'function f<|T>() {}',
  'type.builtin': 'const x: |number = 0;',
  'number': 'const n = |123;',
  'boolean': 'const b = |true;',
  'constant.builtin': 'const x = |null;',
  'constant': 'const |x = 0;',
  'variable': 'let |x = 0;',
  'variable.parameter': 'function foo(|x: number) {}',
  'variable.import': 'import { |name as alias } from "pkg";',
  'variable.this': 'return |this.x;',
  'variable.super': 'class C extends B { foo() { |super.foo(); } }',
  'property': 'return user.|name;',
  'property.constant': 'let x = Math.|PI;',
  'property.signature': 'type Props = { |name: string };',
  'property.key': 'const obj = { |name: 1 };',
  'punctuation': 'let x = 0|;',
  'punctuation.export': 'export default function F|() {}',
  'punctuation.exportMember': 'export default class C extends React|.Component {}',
  'punctuation.embedded': 'const v = { x: f|() };',
  'punctuation.innerBinding': 'function f() { const { a|: b } = p; }',
  'punctuation.bracket': 'function f|() {}',
  'punctuation.inner': 'function f() { f()|; }',
  'punctuation.member': 'function f() { return a|.b; }',
  'punctuation.arguments': 'function f() { return foo|(); }',
  'punctuation.destructure': 'const {a|: b} = obj;',
  'punctuation.interpolation': 'const s = `${a|.b}`;',
  'punctuation.block': 'function f() |{}',
  'punctuation.accessor': 'let x = a|.b;',
  'punctuation.call': 'f|();',
  'punctuation.key': 'const o = { x|: 1 };',
  'punctuation.binding': 'function f(|{ x }) {}',
};
const tsx = {
  'tag': 'const v = <|div />;',
  'type.component': 'const v = <|Card />;',
  'attribute': 'const v = <a |href="test" />;',
  'punctuation.tag': 'const v = |<div />;',
  'punctuation.jsx': 'const v = <div>|{name}</div>;',
  'text.jsx': 'const v = <div>|Hello</div>;',
  'punctuation.entity': 'const v = <div>|&amp;</div>;',
  'constant.entity': 'const v = <div>&|amp;</div>;',
};

function readTheme(file) {
  const text = fs.readFileSync(file, 'utf8');
  if (file.endsWith('.tmTheme')) return tm.parseRawGrammar(text);
  const theme = JSON.parse(text);
  const base = theme.include ? readTheme(path.resolve(path.dirname(file), theme.include)) : { settings: [] };
  const foreground = theme.colors?.['editor.foreground'] ?? base.settings[0]?.settings.foreground;
  return { settings: [{ settings: { foreground } }, ...base.settings.slice(1),
    ...(theme.tokenColors ?? []).filter(rule => rule.scope)] };
}

function resolve(registry, grammar, sample) {
  const lines = sample.split('\n');
  let state = tm.INITIAL;
  let line;
  for (line of lines) {
    if (line.includes('|')) break;
    state = grammar.tokenizeLine2(line, state).ruleStack;
  }
  const index = line.indexOf('|');
  if (index < 0) throw new Error('Missing token marker in ' + sample);
  const { tokens } = grammar.tokenizeLine2(line.replace('|', ''), state);
  let offset = 0;
  while (tokens[offset + 2] <= index) offset += 2;
  const metadata = tokens[offset + 1];
  const rgba = registry.getColorMap()[(metadata >>> 15) & 511].slice(1).toLowerCase();
  const color = rgba.length === 8 && rgba.endsWith('ff') ? rgba.slice(0, 6) : rgba;
  const style = (metadata >>> 11) & 15;
  const names = ['italic', 'bold', 'underline', 'strikethrough'];
  return [color, ...names.filter((_, i) => style & (1 << i))].join(' ');
}

async function main() {
  await onig.loadWASM(fs.readFileSync(require.resolve('vscode-oniguruma/release/onig.wasm')));
  const files = new Map();
  for (const root of [...fs.readdirSync(builtins).map(name => path.join(builtins, name)), ...roots]) {
    const manifest = path.join(root, 'package.json');
    if (!fs.existsSync(manifest)) continue;
    for (const grammar of JSON.parse(fs.readFileSync(manifest, 'utf8')).contributes?.grammars ?? []) {
      files.set(grammar.scopeName, path.resolve(root, grammar.path));
    }
  }
  const registry = new tm.Registry({
    onigLib: Promise.resolve(onig),
    loadGrammar: async scope => {
      const file = files.get(scope);
      return file ? tm.parseRawGrammar(fs.readFileSync(file, 'utf8'), file) : null;
    },
  });
  const grammars = [[await registry.loadGrammar('source.ts'), ts], [await registry.loadGrammar('source.tsx'), tsx]];
  const javascript = {...ts, ...tsx, 'variable.parameter':'function f(|x) {}', 'type':'new |Card()'};
  for (const [profile, [scope, samples]] of Object.entries({
    js: ['source.js', javascript], jsx: ['source.js.jsx', javascript], ...require('./language-samples.cjs'),
  })) {
    const grammar = await registry.loadGrammar(scope);
    if (!grammar) throw new Error('Missing grammar for ' + scope);
    grammars.push([grammar, Object.fromEntries(Object.entries(samples).map(([role, sample]) =>
      [profile + ':' + role, sample]))]);
  }
  const result = {};
  for (const [name, file] of Object.entries(themes)) {
    registry.setTheme(readTheme(file));
    const foreground = registry.getColorMap()[1].slice(1).toLowerCase();
    const rules = new Map([[foreground, ['foreground']]]);
    for (const [grammar, samples] of grammars) {
      for (const [role, sample] of Object.entries(samples)) {
        const style = resolve(registry, grammar, sample);
        if (!rules.has(style)) rules.set(style, []);
        rules.get(style).push(role);
      }
    }
    result[name] = Object.fromEntries([...rules].map(([style, roles]) => [style, roles.join(' ')]));
  }
  console.log(JSON.stringify(result, null, 2));
}
main();
