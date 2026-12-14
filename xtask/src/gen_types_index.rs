use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use syn::{Attribute, Expr, Item, UseTree};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RenameRule {
    CamelCase,
    SnakeCase,
    KebabCase,
    PascalCase,
    Lowercase,
    Uppercase,
    ScreamingSnakeCase,
}

impl RenameRule {
    pub(crate) fn parse(value: &str) -> Result<Self, String> {
        match value {
            "camelCase" => Ok(Self::CamelCase),
            "snake_case" => Ok(Self::SnakeCase),
            "kebab-case" => Ok(Self::KebabCase),
            "PascalCase" => Ok(Self::PascalCase),
            "lowercase" => Ok(Self::Lowercase),
            "UPPERCASE" => Ok(Self::Uppercase),
            "SCREAMING_SNAKE_CASE" => Ok(Self::ScreamingSnakeCase),
            other => Err(format!("unsupported serde rename_all `{other}`")),
        }
    }

    pub(crate) fn apply_variant(self, name: &str) -> String {
        match self {
            Self::CamelCase => {
                let mut chars = name.chars();
                match chars.next() {
                    Some(first) => first.to_ascii_lowercase().to_string() + chars.as_str(),
                    None => String::new(),
                }
            }
            Self::SnakeCase => pascal_to_separated(name, '_'),
            Self::KebabCase => pascal_to_separated(name, '-'),
            Self::PascalCase => name.to_owned(),
            Self::Lowercase => name.to_ascii_lowercase(),
            Self::Uppercase => name.to_ascii_uppercase(),
            Self::ScreamingSnakeCase => pascal_to_separated(name, '_').to_ascii_uppercase(),
        }
    }

    pub(crate) fn apply_field(self, name: &str) -> String {
        match self {
            Self::CamelCase => {
                let mut out = String::with_capacity(name.len());
                for (idx, part) in name.split('_').filter(|p| !p.is_empty()).enumerate() {
                    if idx == 0 {
                        out.push_str(part);
                    } else {
                        let mut chars = part.chars();
                        if let Some(first) = chars.next() {
                            out.push(first.to_ascii_uppercase());
                            out.push_str(chars.as_str());
                        }
                    }
                }
                out
            }
            Self::SnakeCase => name.to_owned(),
            Self::KebabCase => name.replace('_', "-"),
            Self::PascalCase => {
                let mut out = String::with_capacity(name.len());
                for part in name.split('_').filter(|p| !p.is_empty()) {
                    let mut chars = part.chars();
                    if let Some(first) = chars.next() {
                        out.push(first.to_ascii_uppercase());
                        out.push_str(chars.as_str());
                    }
                }
                out
            }
            Self::Lowercase => name.to_ascii_lowercase(),
            Self::Uppercase => name.to_ascii_uppercase(),
            Self::ScreamingSnakeCase => name.to_ascii_uppercase(),
        }
    }
}

fn pascal_to_separated(name: &str, sep: char) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    for (idx, ch) in name.chars().enumerate() {
        if idx > 0 && ch.is_ascii_uppercase() {
            out.push(sep);
        }
        out.push(ch.to_ascii_lowercase());
    }
    out
}

#[derive(Default)]
pub(crate) struct SerdeAttrs {
    pub(crate) tag: Option<String>,
    pub(crate) content: Option<String>,
    pub(crate) untagged: bool,
    pub(crate) rename_all: Option<RenameRule>,
    pub(crate) rename: Option<String>,
    pub(crate) aliases: Vec<String>,
    pub(crate) has_default: bool,
    pub(crate) skip: bool,
    pub(crate) flatten: bool,
}

pub(crate) fn parse_serde_attrs(attrs: &[Attribute]) -> Result<SerdeAttrs, String> {
    let mut out = SerdeAttrs::default();
    for attr in attrs {
        if !attr.path().is_ident("serde") {
            continue;
        }
        attr.parse_nested_meta(|meta| {
            let ident = meta
                .path
                .get_ident()
                .map(ToString::to_string)
                .unwrap_or_default();
            match ident.as_str() {
                "tag" => {
                    let lit: syn::LitStr = meta.value()?.parse()?;
                    out.tag = Some(lit.value());
                }
                "content" => {
                    let lit: syn::LitStr = meta.value()?.parse()?;
                    out.content = Some(lit.value());
                }
                "untagged" => out.untagged = true,
                "rename_all" => {
                    let lit: syn::LitStr = meta.value()?.parse()?;
                    out.rename_all = Some(
                        RenameRule::parse(&lit.value())
                            .map_err(|msg| syn::Error::new(lit.span(), msg))?,
                    );
                }
                "rename" => {
                    let lit: syn::LitStr = meta.value()?.parse()?;
                    out.rename = Some(lit.value());
                }
                "alias" => {
                    let lit: syn::LitStr = meta.value()?.parse()?;
                    out.aliases.push(lit.value());
                }
                "default" => {
                    out.has_default = true;
                    if meta.input.peek(syn::Token![=]) {
                        let _: syn::LitStr = meta.value()?.parse()?;
                    }
                }
                "skip" | "skip_deserializing" => out.skip = true,
                "flatten" => out.flatten = true,
                _ => {
                    if meta.input.peek(syn::Token![=]) {
                        let _: Expr = meta.value()?.parse()?;
                    } else if meta.input.peek(syn::token::Paren) {
                        meta.parse_nested_meta(|nested| {
                            if nested.input.peek(syn::Token![=]) {
                                let _: Expr = nested.value()?.parse()?;
                            }
                            Ok(())
                        })?;
                    }
                }
            }
            Ok(())
        })
        .map_err(|err| format!("failed to parse #[serde(...)]: {err}"))?;
    }
    Ok(out)
}

fn is_cfg_test(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        if !attr.path().is_ident("cfg") {
            return false;
        }
        let mut found = false;
        let _ = attr.parse_nested_meta(|meta| {
            if meta.path.is_ident("test") {
                found = true;
            }
            if meta.input.peek(syn::Token![=]) {
                let _: Expr = meta.value()?.parse()?;
            } else if meta.input.peek(syn::token::Paren) {
                meta.parse_nested_meta(|nested| {
                    if nested.path.is_ident("test") {
                        found = true;
                    }
                    if nested.input.peek(syn::Token![=]) {
                        let _: Expr = nested.value()?.parse()?;
                    }
                    Ok(())
                })?;
            }
            Ok(())
        });
        found
    })
}

pub(crate) fn clean_ident(ident: &syn::Ident) -> String {
    let raw = ident.to_string();
    raw.strip_prefix("r#").unwrap_or(&raw).to_owned()
}

#[derive(Clone)]
pub(crate) enum TypeDef {
    Struct(syn::ItemStruct),
    Enum(syn::ItemEnum),
    Alias(syn::ItemType),
}

struct ParsedModule {
    defs: BTreeMap<String, TypeDef>,
    imports: BTreeMap<String, Vec<String>>,
    glob_imports: Vec<Vec<String>>,
}

pub(crate) struct CrateIndex {
    src_root: PathBuf,
    modules: BTreeMap<Vec<String>, ParsedModule>,
}

impl CrateIndex {
    pub(crate) fn new(editor_root: &Path) -> Self {
        Self {
            src_root: editor_root.join("crates/editor-core/src"),
            modules: BTreeMap::new(),
        }
    }

    fn module_file(&self, module: &[String]) -> Option<PathBuf> {
        if module.is_empty() {
            let root = self.src_root.join("lib.rs");
            return root.is_file().then_some(root);
        }
        let mut rel = self.src_root.clone();
        for seg in module {
            rel.push(seg);
        }
        let rs_file = rel.with_extension("rs");
        if rs_file.is_file() {
            return Some(rs_file);
        }
        let mod_file = rel.join("mod.rs");
        mod_file.is_file().then_some(mod_file)
    }

    fn has_child_module(&self, module: &[String], child: &str) -> bool {
        let mut cand = module.to_vec();
        cand.push(child.to_owned());
        self.module_file(&cand).is_some()
    }

    fn load_module(&mut self, module: &[String]) -> Result<(), String> {
        if self.modules.contains_key(module) {
            return Ok(());
        }
        let path = self
            .module_file(module)
            .ok_or_else(|| format!("module `{}` not found in editor-core", module.join("::")))?;
        let source = std::fs::read_to_string(&path)
            .map_err(|err| format!("failed to read {}: {err}", path.display()))?;
        let ast = syn::parse_file(&source)
            .map_err(|err| format!("failed to parse {}: {err}", path.display()))?;

        let mut defs = BTreeMap::new();
        let mut imports = BTreeMap::new();
        let mut glob_imports = Vec::new();
        for item in ast.items {
            match item {
                Item::Struct(s) if !is_cfg_test(&s.attrs) => {
                    defs.insert(clean_ident(&s.ident), TypeDef::Struct(s));
                }
                Item::Enum(e) if !is_cfg_test(&e.attrs) => {
                    defs.insert(clean_ident(&e.ident), TypeDef::Enum(e));
                }
                Item::Type(t) if !is_cfg_test(&t.attrs) => {
                    defs.insert(clean_ident(&t.ident), TypeDef::Alias(t));
                }
                Item::Use(u) if !is_cfg_test(&u.attrs) => {
                    self.collect_use_tree(
                        module,
                        &[],
                        &u.tree,
                        true,
                        &mut imports,
                        &mut glob_imports,
                    );
                }
                _ => {}
            }
        }
        self.modules.insert(
            module.to_vec(),
            ParsedModule {
                defs,
                imports,
                glob_imports,
            },
        );
        Ok(())
    }

    fn collect_use_tree(
        &self,
        module: &[String],
        prefix: &[String],
        tree: &UseTree,
        at_root: bool,
        imports: &mut BTreeMap<String, Vec<String>>,
        glob_imports: &mut Vec<Vec<String>>,
    ) {
        match tree {
            UseTree::Path(p) => {
                let seg = clean_ident(&p.ident);
                let next = if at_root {
                    match seg.as_str() {
                        "crate" => Vec::new(),
                        "self" => module.to_vec(),
                        "super" => {
                            let mut base = module.to_vec();
                            base.pop();
                            base
                        }
                        other if self.has_child_module(module, other) => {
                            let mut base = module.to_vec();
                            base.push(other.to_owned());
                            base
                        }
                        _ => return,
                    }
                } else if seg == "super" {
                    let mut base = prefix.to_vec();
                    base.pop();
                    base
                } else {
                    let mut base = prefix.to_vec();
                    base.push(seg);
                    base
                };
                self.collect_use_tree(module, &next, &p.tree, false, imports, glob_imports);
            }
            UseTree::Name(n) => {
                let ident = clean_ident(&n.ident);
                if ident == "self" {
                    if let Some(last) = prefix.last() {
                        imports.insert(last.clone(), prefix.to_vec());
                    }
                } else {
                    let mut full = prefix.to_vec();
                    full.push(ident.clone());
                    imports.insert(ident, full);
                }
            }
            UseTree::Rename(r) => {
                let ident = clean_ident(&r.ident);
                let alias = clean_ident(&r.rename);
                if ident == "self" {
                    imports.insert(alias, prefix.to_vec());
                } else {
                    let mut full = prefix.to_vec();
                    full.push(ident);
                    imports.insert(alias, full);
                }
            }
            UseTree::Glob(_) => {
                glob_imports.push(prefix.to_vec());
            }
            UseTree::Group(g) => {
                for item in &g.items {
                    self.collect_use_tree(module, prefix, item, at_root, imports, glob_imports);
                }
            }
        }
    }

    pub(crate) fn resolve_in_module(
        &mut self,
        module: &[String],
        segments: &[String],
    ) -> Result<(Vec<String>, TypeDef), String> {
        let target = match segments.first().map(String::as_str) {
            Some("crate") => segments[1..].to_vec(),
            Some("self") => {
                let mut path = module.to_vec();
                path.extend_from_slice(&segments[1..]);
                path
            }
            Some("super") => {
                let mut base = module.to_vec();
                let mut idx = 0;
                while segments.get(idx).map(String::as_str) == Some("super") {
                    base.pop();
                    idx += 1;
                }
                base.extend_from_slice(&segments[idx..]);
                base
            }
            Some(first) if segments.len() == 1 => {
                self.load_module(module)?;
                if let Some(def) = self.modules[module].defs.get(first).cloned() {
                    let mut full = module.to_vec();
                    full.push(first.to_owned());
                    return Ok((full, def));
                }
                if let Some(imported) = self.modules[module].imports.get(first).cloned() {
                    imported
                } else {
                    let globs = self.modules[module].glob_imports.clone();
                    for glob_mod in globs {
                        let mut cand = glob_mod;
                        cand.push(first.to_owned());
                        if let Ok(found) = self.resolve_canonical(&cand, &mut BTreeSet::new()) {
                            return Ok(found);
                        }
                    }
                    return Err(format!(
                        "unresolved type `{first}` in module `{}`",
                        module.join("::")
                    ));
                }
            }
            Some(first) => {
                self.load_module(module)?;
                if let Some(mut imported) = self.modules[module].imports.get(first).cloned() {
                    imported.extend_from_slice(&segments[1..]);
                    imported
                } else {
                    let mut path = module.to_vec();
                    path.extend_from_slice(segments);
                    path
                }
            }
            None => return Err("empty type path".into()),
        };
        self.resolve_canonical(&target, &mut BTreeSet::new())
    }

    pub(crate) fn resolve_canonical(
        &mut self,
        full_path: &[String],
        visited: &mut BTreeSet<Vec<String>>,
    ) -> Result<(Vec<String>, TypeDef), String> {
        if !visited.insert(full_path.to_vec()) {
            return Err(format!(
                "cyclic import while resolving `{}`",
                full_path.join("::")
            ));
        }
        let (name, mod_path) = full_path
            .split_last()
            .ok_or_else(|| "empty canonical type path".to_owned())?;
        self.load_module(mod_path)?;
        if let Some(def) = self.modules[mod_path].defs.get(name).cloned() {
            return Ok((full_path.to_vec(), def));
        }
        if let Some(target) = self.modules[mod_path].imports.get(name).cloned() {
            return self.resolve_canonical(&target, visited);
        }
        let globs = self.modules[mod_path].glob_imports.clone();
        for glob_mod in globs {
            let mut cand = glob_mod;
            cand.push(name.clone());
            if let Ok(found) = self.resolve_canonical(&cand, visited) {
                return Ok(found);
            }
        }
        Err(format!(
            "type `{name}` not found in module `{}`",
            mod_path.join("::")
        ))
    }
}
