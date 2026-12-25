use super::*;
use crate::search::Block;
use std::sync::atomic::AtomicBool;

fn role(lines: &[Line], word: &str) -> &'static str {
    let line = lines.iter().find(|l| l.text.contains(word)).unwrap();
    let offset = line.text.find(word).unwrap();
    line.tokens
        .iter()
        .find(|(range, _)| range.contains(&offset))
        .map(|(_, id)| grammar::name(*id))
        .unwrap_or("plain")
}

#[test]
fn javascript_uppercase_names_keep_explicit_roles() {
    for language in ["js", "jsx"] {
        for (code, word, expected) in [
            ("class API {}", "API", "type.class"),
            ("function URL() {}", "URL", "function"),
            ("const ID = () => 1", "ID", "function.arrow"),
            ("URL()", "URL", "function"),
            ("new API()", "API", "type"),
            ("function run(X) {}", "X", "variable.parameter"),
            ("const view = <API />", "API", "type.component"),
            ("const x = X", "X", "constant"),
            ("let x = MAX_SIZE", "MAX_SIZE", "constant"),
            ("let x = _ID", "_ID", "constant"),
        ] {
            assert_eq!(
                role(&highlight_snippet(code, language), word),
                expected,
                "{language}: {code}"
            );
        }
    }
}

#[test]
fn quoted_fences_preserve_code_offsets_and_markdown_prefixes() {
    for (language, code) in [
        (
            "ts",
            "const value = 1\nconst other = true\n\nconst large = value > 0",
        ),
        ("tsx", "const view = <Card>λ\n🎉 &amp; {x}</Card>"),
        ("ts", "/* first\nsecond */\nconst x = 1"),
        ("sql", "SELECT name\nFROM users"),
    ] {
        let standalone = highlight_snippet(code, language);
        for prefix in ["", "> ", "> > "] {
            let body = code
                .lines()
                .map(|s| format!("{prefix}{s}\n"))
                .collect::<String>();
            let md = format!("{prefix}```{language}\n{body}{prefix}```");
            let lines = highlight_snippet(&md, "md");
            for (i, expected) in standalone.iter().enumerate() {
                let line = &lines[i + 1];
                let offset = prefix.len();
                let mut tokens = Vec::new();
                for (range, id) in &line.tokens {
                    if range.end <= offset {
                        assert_eq!(grammar::name(*id), "punctuation", "{md}");
                    } else {
                        assert!(range.start >= offset, "{md}");
                        tokens.push((range.start - offset..range.end - offset, *id));
                    }
                }
                assert_eq!(tokens, expected.tokens, "{md} row {i}");
            }
        }
    }
}

#[test]
fn quoted_fence_keeps_context_when_a_page_starts_mid_comment() {
    let source = format!(
        "> ```ts\n> /*\n{}> */\n> const value = 1\n> ```",
        "> λ\n".repeat(100)
    );
    let block = Block::source(&source);
    let grammar = &GRAMMARS["md"];
    grammar.rules();
    let source = pages::Source::new(grammar);
    let mut pages = pages::Pages::default();
    let page = pages::Trees::default()
        .render(pages::PageJob {
            block: &block,
            key: pages::Key::new(&source, 96),
            cancelled: &AtomicBool::new(false),
        })
        .unwrap();
    pages.insert(page);
    for (row, range, role) in [(96, 2..4, "comment"), (103, 2..7, "keyword.declaration")] {
        let tokens = pages.line(&source, row);
        assert!(
            tokens
                .iter()
                .any(|(r, id)| *r == range && grammar::name(*id) == role)
        );
    }
}

#[test]
fn zed_typescript_roles() {
    for (code, word, expected) in [
        (
            "const view = <UI.Forms.Button />;",
            "Button",
            "type.component",
        ),
        (
            "const view = <UI.Forms.Button />;",
            "Forms",
            "type.component",
        ),
        ("class A { #read() {} }", "#read", "function.method"),
        (
            "class A { x(){ this.#read() } }",
            "#read",
            "function.method",
        ),
        ("type Keys = `user:${string}`;", "user", "string"),
        (
            "type Registry = { [key: string]: number };",
            "key",
            "variable.parameter",
        ),
        (
            "function test(v: unknown): value is Ready { return true; }",
            "value",
            "variable.parameter",
        ),
        (
            "function profile([id = 1]: number[]) {}",
            "id",
            "variable.parameter",
        ),
        ("try {} catch (error) {}", "error", "variable.parameter"),
    ] {
        let lines = highlight_snippet(code, "tsx");
        assert_eq!(role(&lines, word), expected, "{code}");
    }
}

#[test]
fn embedded_languages_keep_their_host_boundaries() {
    for (language, code, word, expected) in [
        (
            "md",
            "\n```view.tsx\nconst C = styled.button`color: ${p.color};`;\n```",
            "color",
            "property",
        ),
        (
            "tsx",
            "const C = styled.button`color: ${p.tint};`;",
            "tint",
            "property",
        ),
        (
            "ts",
            "const query = sql`SELECT name FROM users`;",
            "SELECT",
            "keyword",
        ),
        (
            "js",
            "const query = gql`query User { name }`;",
            "query User",
            "keyword",
        ),
        ("ts", "/** @param {string} name */", "@param", "keyword"),
        (
            "py",
            "# sql\ns = f\"SELECT {name} FROM users\"",
            "FROM",
            "keyword",
        ),
        (
            "py",
            "# sql\ns = f\"SELECT {name} FROM users\"",
            "name",
            "variable",
        ),
        (
            "py",
            "# sql\ns = f\"SELECT {name} FROM users\"\nother = \"WHERE x\"",
            "WHERE",
            "string",
        ),
        ("html", "<script>const x = 42</script>", "42", "number"),
        (
            "html",
            "<style>a { color: red }</style>",
            "color",
            "property",
        ),
        (
            "go",
            "package p\nvar q = /* sql */ `SELECT 1`",
            "SELECT",
            "keyword",
        ),
        (
            "rs",
            "fn f() { sql!(\"SELECT a FROM b\"); }",
            "SELECT",
            "keyword",
        ),
        (
            "md",
            "```unknown\nSELECT a FROM b\n```\n# Heading",
            "Heading",
            "text.title",
        ),
    ] {
        let lines = highlight_snippet(code, language);
        assert_eq!(role(&lines, word), expected, "{language} {code}");
    }
}

#[test]
fn visible_pages_retain_context_and_survive_cancellation() {
    let text = format!(
        "/*\n{}*/\n{}\nconst answer = 42;",
        "🔥\n".repeat(120),
        " ".repeat(160 * 1024)
    );
    let block = Block::source(&text);
    let cache = SharedCache::default();
    let table = highlight_block(Path::new("page.ts"), &block, Some("a"), &cache).unwrap();
    let source = table.paged.as_ref().unwrap();
    let mut trees = pages::Trees::default();
    let mut pages = pages::Pages::default();
    let key = pages::Key::new(source, 97);
    let cancel = AtomicBool::new(true);
    assert!(
        trees
            .render(pages::PageJob {
                key: key.clone(),
                block: &block,
                cancelled: &cancel
            })
            .is_none()
    );
    assert!(!source.exhausted());
    let page = trees
        .render(pages::PageJob {
            key: key.clone(),
            block: &block,
            cancelled: &AtomicBool::new(false),
        })
        .unwrap();
    pages.insert(page);
    assert!(pages.contains(&key));
    assert_eq!(grammar::name(pages.line(source, 97)[0].1), "comment");
    assert!(pages.line(source, 122).is_empty());
    assert!(
        pages
            .line(source, 123)
            .iter()
            .any(|(_, id)| grammar::name(*id) == "number")
    );
    assert!(pages.line(source, 0).is_empty());
}

#[test]
fn zed_profiles_keep_their_own_style_when_nested() {
    use crate::theme::Palette;
    let palette = Palette::new("Monokai Light", false);
    for (language, text, word, color) in [
        ("py", "def show(value): pass", "value", 0xfd971f),
        ("py", "def show(value): pass", "show", 0x6aaf19),
        ("go", "func main() {}", "main", 0x6aaf19),
        ("html", "<div title='abc'/>", "title", 0x6aaf19),
        ("tsx", "try {} catch (error) {}", "error", 0xfd971f),
        ("jsonc", "{\"enabled\": true}", "enabled", 0x28c6e4),
        ("scss", ".panel { color: red; }", "color", 0x28c6e4),
    ] {
        let plain = highlight_snippet(text, language);
        let embedded = highlight_snippet(&format!("```{language}\n{text}\n```"), "md");
        assert_eq!(plain[0].tokens, embedded[1].tokens, "{language}");
        let at = text.find(word).unwrap();
        let token = plain[0]
            .tokens
            .iter()
            .find(|(r, _)| r.contains(&at))
            .unwrap()
            .1;
        assert_eq!(palette.token(token), color, "{language} {word}");
    }
}
