//! A missing server result may be filled only by an explicit import and one
//! visible, top-level declaration. This module never supplies hover content.
use super::*;
use crate::lsp::{Definition, Position};
use tree_sitter::{Node, Parser};

fn grammar(adapter: Adapter, path: &Path) -> tree_sitter::Language {
    match adapter {
        Adapter::Swift => tree_sitter_swift::LANGUAGE,
        Adapter::Kotlin => tree_sitter_kotlin_ng::LANGUAGE,
        Adapter::Rust => tree_sitter_rust::LANGUAGE,
        Adapter::Go => tree_sitter_go::LANGUAGE,
        Adapter::Python => tree_sitter_python::LANGUAGE,
        Adapter::TypeScript if path.extension().is_some_and(|e| e == "tsx" || e == "jsx") => {
            tree_sitter_typescript::LANGUAGE_TSX
        }
        Adapter::TypeScript => tree_sitter_typescript::LANGUAGE_TYPESCRIPT,
    }
    .into()
}

fn at(text: &str, pos: Position) -> Option<usize> {
    let mut offset = 0;
    for (row, line) in text.split_inclusive('\n').enumerate() {
        if row == pos.line {
            let mut col = 0;
            for (byte, c) in line.char_indices() {
                if col == pos.utf16 {
                    return Some(offset + byte);
                }
                col += c.len_utf16();
            }
            break;
        }
        offset += line.len();
    }
    None
}
fn location(text: &str, id: Node<'_>, path: &Path) -> Definition {
    let start = id.start_position();
    let utf16 = text[id.start_byte() - start.column..id.start_byte()]
        .encode_utf16()
        .count();
    let start = Position {
        line: start.row,
        utf16,
    };
    let end = Position {
        utf16: utf16 + text[id.byte_range()].encode_utf16().count(),
        ..start
    };
    Definition {
        path: path.to_owned(),
        range: start..end,
    }
}

fn binding(node: Node<'_>) -> Option<Node<'_>> {
    match node.kind() {
        "variable_declaration"
        | "parameter"
        | "pattern"
        | "class_parameter"
        | "required_parameter"
        | "lambda_parameter" => node.named_child(0),
        "assignment" => node.child_by_field_name("left"),
        "let_declaration" => node.child_by_field_name("pattern"),
        "function_declaration"
        | "function_definition"
        | "class_declaration"
        | "type_alias"
        | "class_definition"
        | "function_item"
        | "struct_item"
        | "variable_declarator"
        | "enum_item"
        | "property_declaration"
        | "object_declaration"
        | "interface_declaration"
        | "type_alias_declaration"
        | "type_spec"
        | "protocol_declaration"
        | "const_item"
        | "type_item"
        | "trait_item" => node.child_by_field_name("name"),
        _ => None,
    }
}

fn imported(
    root: Node<'_>,
    text: &str,
    id: Node<'_>,
    adapter: Adapter,
) -> Option<BTreeSet<String>> {
    let name = &text[id.byte_range()];
    let selector = id.parent()?;
    let qualifier = if adapter == Adapter::Go && selector.kind() == "selector_expression" {
        let operand = selector.child_by_field_name("operand")?;
        if operand.kind() != "identifier" {
            return None;
        }
        &text[operand.byte_range()]
    } else {
        if adapter == Adapter::Go || text[..id.start_byte()].trim_end().ends_with('.') {
            return None;
        }
        name
    };
    let mut imports = BTreeSet::new();
    for node in crate::syntax::named_nodes(root) {
        let raw = &text[node.byte_range()];
        if let Some(bound) = binding(node)
            && &text[bound.byte_range()] == qualifier
        {
            return None;
        }
        match (adapter, node.kind()) {
            (Adapter::Swift, "import_declaration") => {
                let path = node.named_child(0)?;
                if path.kind() != "identifier" {
                    continue;
                }
                let path = &text[path.byte_range()];
                if let Some((module, item)) = path.split_once('.') {
                    if item == name {
                        imports.insert(module.to_owned());
                    }
                } else {
                    imports.insert(path.to_owned());
                }
            }
            (Adapter::Kotlin, "import") => {
                if node.named_child_count() != 1 || raw.ends_with('*') {
                    return None;
                }
                let target = node.named_child(0)?;
                if let Some((pkg, item)) = text[target.byte_range()].rsplit_once('.')
                    && item == name
                {
                    imports.insert(pkg.to_owned());
                }
            }
            (Adapter::TypeScript, "import_specifier")
                if node.child_by_field_name("alias").is_none() && raw == name =>
            {
                let stmt = node.parent()?.parent()?.parent()?;
                if stmt.kind() == "import_statement" {
                    let source = stmt.child_by_field_name("source")?;
                    imports.insert(
                        text[source.byte_range()]
                            .trim_matches(['\'', '"'])
                            .to_owned(),
                    );
                }
            }
            (Adapter::Rust, "use_declaration") => {
                let arg = node.child_by_field_name("argument")?;
                if let Some((module, item)) = text[arg.byte_range()].split_once("::")
                    && item == name
                {
                    imports.insert(module.to_owned());
                }
            }
            (Adapter::Go, "import_spec") => {
                let module =
                    text[node.child_by_field_name("path")?.byte_range()].trim_matches(['"', '`']);
                let alias = node
                    .child_by_field_name("name")
                    .map(|n| &text[n.byte_range()])
                    .or_else(|| module.rsplit('/').next())?;
                if alias == qualifier {
                    imports.insert(module.to_owned());
                }
            }
            (Adapter::Python, "import_from_statement") => {
                let module = node.child_by_field_name("module_name")?;
                if node
                    .children_by_field_name("name", &mut node.walk())
                    .any(|n| n.kind() == "dotted_name" && &text[n.byte_range()] == name)
                {
                    imports.insert(text[module.byte_range()].to_owned());
                }
            }
            _ => {}
        }
    }
    if imports.is_empty() || (adapter != Adapter::Swift && imports.len() != 1) {
        return None;
    }
    Some(imports)
}

#[derive(Default)]
pub(super) struct Symbols {
    package: String,
    names: HashMap<String, Vec<Definition>>,
}

fn index(parser: &mut Parser, adapter: Adapter, path: &Path, text: &str) -> Option<Symbols> {
    parser.set_language(&grammar(adapter, path)).ok()?;
    let tree = parser.parse(text, None)?;
    let root = tree.root_node();
    let mut symbols = Symbols::default();
    for mut node in root.named_children(&mut root.walk()) {
        if node.kind() == "package_header" {
            symbols.package = text[node.named_child(0)?.byte_range()].to_owned();
            continue;
        }
        if node.has_error() {
            continue;
        }
        match adapter {
            Adapter::Swift | Adapter::Rust => {
                let prefix = text[node.byte_range()].split_whitespace();
                if !prefix.take(5).any(|s| {
                    s == if adapter == Adapter::Swift {
                        "public"
                    } else {
                        "pub"
                    }
                }) {
                    continue;
                }
            }
            Adapter::Kotlin => {
                if text[node.byte_range()]
                    .split_whitespace()
                    .take(4)
                    .any(|s| matches!(s, "private" | "internal" | "protected"))
                {
                    continue;
                }
                if node.kind() == "property_declaration"
                    && let Some(decl) = node
                        .named_children(&mut node.walk())
                        .find(|n| n.kind() == "variable_declaration")
                {
                    node = decl;
                }
            }
            Adapter::TypeScript => {
                if node.kind() != "export_statement" {
                    continue;
                }
                let Some(decl) = node.child_by_field_name("declaration") else {
                    continue;
                };
                node = decl;
                if node.kind() == "lexical_declaration" && node.named_child_count() == 1 {
                    node = node.named_child(0)?;
                }
            }
            _ => {}
        }
        let Some(id) = binding(node) else { continue };
        let name = &text[id.byte_range()];
        if adapter == Adapter::Go && !name.starts_with(char::is_uppercase) {
            continue;
        }
        symbols
            .names
            .entry(name.to_owned())
            .or_default()
            .push(location(text, id, path));
    }
    Some(symbols)
}

impl Workspace {
    pub(in crate::lsp) fn fallback(
        &mut self,
        path: &Path,
        position: Position,
        cancelled: impl Fn() -> bool,
    ) -> Option<Definition> {
        let (adapter, _) = Adapter::detect(path)?;
        let mut parser = Parser::new();
        parser.set_language(&grammar(adapter, path)).ok()?;
        let source = self.read(path).ok()?;
        let tree = parser.parse(&source, None)?;
        let root = tree.root_node();
        let offset = at(&source, position)?;
        let id = root.named_descendant_for_byte_range(offset, offset + 1)?;
        if !matches!(
            id.kind(),
            "identifier" | "simple_identifier" | "type_identifier" | "field_identifier"
        ) {
            return None;
        }
        let name = &source[id.byte_range()];
        let imports = imported(root, &source, id, adapter)?;
        let paths = self.candidates(path, adapter, &imports)?;
        let mut found = None;
        for candidate in paths {
            if cancelled() {
                return None;
            }
            if candidate == path || !self.sources.contains(&candidate) {
                continue;
            }
            if !self.symbols.contains_key(&candidate) {
                let text = self.read(&candidate).ok()?;
                self.symbols.insert(
                    candidate.clone(),
                    index(&mut parser, adapter, &candidate, &text)?,
                );
            }
            let symbols = self.symbols.get(&candidate)?;
            if adapter == Adapter::Kotlin && !imports.contains(&symbols.package) {
                continue;
            }
            if let Some(decls) = symbols.names.get(name) {
                if found.is_some() || decls.len() != 1 {
                    return None;
                }
                found = decls.first().cloned();
            }
        }
        found
    }

    fn candidates(
        &self,
        path: &Path,
        adapter: Adapter,
        imports: &BTreeSet<String>,
    ) -> Option<BTreeSet<PathBuf>> {
        let dir = self.root.strip_prefix(self.dir.path()).ok()?;
        let module = imports.first()?;
        let mut result = BTreeSet::new();
        let config = |file: &str| -> Option<Value> {
            serde_json::from_str(&fs::read_to_string(self.root.join(file)).ok()?).ok()
        };
        match adapter {
            Adapter::Swift => {
                for target in imports {
                    let root = dir.join("Sources").join(target);
                    result.extend(
                        self.sources
                            .iter()
                            .filter(|p| p.starts_with(&root))
                            .cloned(),
                    );
                }
            }
            Adapter::Kotlin => result.extend(self.sources.iter().cloned()),
            Adapter::Rust => {
                result.insert(self.rust_dependencies(path)?.get(module)?.clone());
            }
            Adapter::Python => {
                if module.starts_with('.') {
                    return None;
                }
                let ty: Value =
                    toml::from_str(&fs::read_to_string(self.root.join("ty.toml")).ok()?).ok()?;
                for base in ty["environment"]["extra-paths"].as_array()? {
                    let stem = local(dir, base.as_str()?)?.join(module.replace('.', "/"));
                    result.insert(stem.with_extension("py"));
                    result.insert(stem.join("__init__.py"));
                }
            }
            Adapter::Go => {
                for file in &self.sources {
                    let parent = file.parent()?;
                    if let Some((base, name)) = self
                        .go_modules
                        .iter()
                        .filter(|(p, _)| file.starts_with(p))
                        .max_by_key(|(p, _)| p.components().count())
                        && Path::new(name).join(parent.strip_prefix(base).ok()?)
                            == Path::new(module)
                    {
                        result.insert(file.clone());
                    }
                }
            }
            Adapter::TypeScript => {
                let ts = config("tsconfig.json")?;
                let options = &ts["compilerOptions"];
                let base = local(dir, options["baseUrl"].as_str().unwrap_or("."))?;
                let mut stems = vec![];
                if module.starts_with('.') {
                    stems.push(local(path.parent()?, module)?);
                } else {
                    for (pattern, targets) in options["paths"].as_object()? {
                        let sub = if let Some((pre, post)) = pattern.split_once('*') {
                            let Some(sub) =
                                module.strip_prefix(pre).and_then(|s| s.strip_suffix(post))
                            else {
                                continue;
                            };
                            sub
                        } else if pattern == module {
                            ""
                        } else {
                            continue;
                        };
                        for target in targets.as_array()? {
                            stems.push(local(&base, &target.as_str()?.replace('*', sub))?);
                        }
                    }
                    if options["baseUrl"].is_string() {
                        stems.push(local(&base, module)?);
                    }
                }
                for stem in stems {
                    for ext in ["ts", "tsx", "js", "jsx", "mts", "cts", "mjs", "cjs"] {
                        result.insert(PathBuf::from(format!("{}.{ext}", stem.display())));
                        result.insert(stem.join(format!("index.{ext}")));
                    }
                    result.insert(stem);
                }
            }
        }
        result.retain(|p| self.sources.contains(p));
        if matches!(
            adapter,
            Adapter::TypeScript | Adapter::Rust | Adapter::Python
        ) && result.len() != 1
        {
            return None;
        }
        Some(result)
    }
}
