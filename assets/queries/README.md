# Syntax highlighting

Ziff combines the bundled Tree-sitter grammars’ queries with local rules for Zed-style captures. The behavior references are [Zed’s built-in languages](https://github.com/zed-industries/zed/tree/51241d4560e98778bbf56a645655652b45993e96/crates/grammars/src) and the [Swift](https://github.com/zed-extensions/swift/blob/302c7978f1bc3d512960531ce11000ca333d5268/languages/swift/highlights.scm) and [Kotlin](https://github.com/zed-extensions/kotlin/blob/768549d54558aab1f3998f2c2254818c92a5a07f/languages/kotlin/highlights.scm) extensions.

[The registry](../../src/syntax/grammar.rs) selects the parser and orders the rules. Later captures can refine a broad match. [Embedded languages](../../src/syntax/embedded.rs) use the host document’s byte offsets, so an expression between two fragments of an SQL string keeps the host language’s highlighting. The engine limits nesting to six levels and skips embedded regions larger than 512 KiB. Unknown languages retain the host style. Isograph has no dedicated parser here. Rust view macros use HTML, Sass documentation uses JSDoc and CSV uses a small field tokenizer.

## Theme data

The generator resolves representative tokens with VS Code’s TextMate grammars and theme selectors. The header of [the generator](../../scripts/typescript-themes.cjs) lists the extension versions. Install `vscode-textmate` and `vscode-oniguruma` for Node, then pass the built-in extensions directory followed by the unpacked extension directories. Each directory must contain its extension manifest. Run from the repository root.

```sh
node scripts/typescript-themes.cjs "$builtins" "${extension_roots[@]}" > assets/themes/typescript.json
```

The output includes every language profile. Ziff reads the bundled data without running VS Code or any extension. Roles without a specific sample inherit a broader language style, a shared role or the theme foreground. Changing themes reuses cached tokens. Language-server semantic tokens are outside this mapping.

## Adaptive highlighting

Diff and File share a 32 MiB cache keyed by blob and language. Files above 64 KiB or 2,048 rows, or with a line over 32 KiB, use visible pages of 96 rows. The separate page cache holds at most 128 pages and 16 MiB of token data. The tree cache retains up to eight trees totaling at most 1.6 million nodes. These limits exclude source text and temporary parser allocations.

When the page cache fills, Ziff evicts pages outside the current view first. If several folded hunks still need more space, Ziff drops the hidden rows from those pages and keeps the visible rows. Pages that still cannot fit stay plain until the requested rows or source change. This lets background work stop while the view is stationary.

Large files have a 12 MiB input limit and a 1.2 second parsing budget. Each page has a 150 ms query budget. A line over 128 KiB is skipped independently. The engine can leave a page partially colored if time runs out.

Run the manual benchmarks separately to measure cold and warm results and scrolling query latency. These timings exclude window rendering.

```sh
cargo test --lib syntax::benchmark::visible_lines -- --ignored --nocapture
cargo test --lib syntax::benchmark::scroll_pages -- --ignored --nocapture
```
