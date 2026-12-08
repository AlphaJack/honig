//! A description means the same in any order of its maps and of its `anyOf` and `oneOf` branches. So reordering them
//! changes no public name of the generated code and no type that a name stands for. Only `properties` and `headers`
//! keep their order: it is the order of the fields and of the arguments of a response.

use std::collections::{BTreeMap, BTreeSet};

use quote::ToTokens;
use serde_json::Value;
use syn::{Attribute, Fields, ImplItem, Item, TraitItem, UseTree, Visibility};

use super::common;

/// `value` with every map and every `anyOf`, `oneOf` and `required` list reversed, except `properties` and `headers`.
fn reversed(value: &Value) -> Value {
    match value {
        Value::Object(map) => Value::Object(
            map.iter()
                .rev()
                .map(|(key, v)| {
                    let v = match (key.as_str(), v) {
                        ("properties" | "headers", Value::Object(kept)) => {
                            Value::Object(kept.iter().map(|(k, p)| (k.clone(), reversed(p))).collect())
                        }
                        ("anyOf" | "oneOf" | "required", Value::Array(items)) => {
                            Value::Array(items.iter().rev().map(reversed).collect())
                        }
                        _ => reversed(v),
                    };
                    (key.clone(), v)
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(reversed).collect()),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => value.clone(),
    }
}

/// Whether the docs show an item with `attrs`.
fn shown(attrs: &[Attribute]) -> bool {
    !attrs.iter().any(|a| a.path().is_ident("doc") && tokens(a).contains("hidden"))
}

/// Whether users reach an item of `vis` with `attrs`.
fn public(vis: &Visibility, attrs: &[Attribute]) -> bool {
    matches!(vis, Visibility::Public(_)) && shown(attrs)
}

fn tokens(t: &dyn ToTokens) -> String {
    t.to_token_stream().to_string()
}

/// The fields of a variant. Named fields are sorted: their order is not part of the API.
fn fields(fields: &Fields) -> String {
    match fields {
        Fields::Named(named) => {
            let mut each: Vec<String> = named.named.iter().map(|f| tokens(f)).collect();
            each.sort_unstable();
            format!("{{ {} }}", each.join(" , "))
        }
        Fields::Unnamed(_) | Fields::Unit => tokens(fields),
    }
}

/// What users see of a generated file: each public item at its path with what it stands for.
#[derive(Default)]
struct Surface {
    lines: BTreeSet<String>,
    /// Each type, at its path, that the file declares.
    declared: BTreeSet<String>,
    /// `(alias, target)`: a `type` or `use ... as` that names a type of its own module again.
    aliases: Vec<(String, String)>,
    /// `(path, source)`: a `use` that re-exports the item at `source` as `path`.
    reexports: Vec<(String, String)>,
}

impl Surface {
    /// The public items of `items` in module `path`.
    fn read(&mut self, items: &[Item], path: &str) {
        for item in items {
            self.item(item, path);
        }
    }

    fn item(&mut self, item: &Item, path: &str) {
        match item {
            Item::Enum(e) if public(&e.vis, &e.attrs) => {
                self.declared.insert(format!("{path}::{}", e.ident));
                for v in e.variants.iter().filter(|v| shown(&v.attrs)) {
                    self.lines.insert(format!("{path}::{}::{} {}", e.ident, v.ident, fields(&v.fields)));
                }
            }
            Item::Struct(s) if public(&s.vis, &s.attrs) => {
                self.declared.insert(format!("{path}::{}", s.ident));
                self.lines.insert(format!("{path}::{}{}", s.ident, tokens(&s.generics)));
                for (i, f) in s.fields.iter().enumerate().filter(|(_, f)| public(&f.vis, &f.attrs)) {
                    let name = f.ident.as_ref().map_or_else(|| i.to_string(), ToString::to_string);
                    self.lines.insert(format!("{path}::{}.{name}: {}", s.ident, tokens(&f.ty)));
                }
            }
            Item::Type(t) if public(&t.vis, &t.attrs) => {
                self.aliases.push((format!("{path}::{}", t.ident), format!("{path}::{}", tokens(&t.ty))));
                self.lines.insert(format!("{path}::{} = {}", t.ident, tokens(&t.ty)));
            }
            Item::Fn(f) if public(&f.vis, &f.attrs) => drop(self.lines.insert(format!("{path}::{}", tokens(&f.sig)))),
            Item::Const(c) if public(&c.vis, &c.attrs) => {
                self.lines.insert(format!("{path}::{}: {}", c.ident, tokens(&c.ty)));
            }
            Item::Static(s) if public(&s.vis, &s.attrs) => {
                self.lines.insert(format!("{path}::{}: {}", s.ident, tokens(&s.ty)));
            }
            Item::Use(u) if public(&u.vis, &u.attrs) => self.uses(&u.tree, path, path),
            // A macro such as `object!` wraps the items that it derives for.
            Item::Macro(m) => {
                if let Ok(file) = syn::parse2::<syn::File>(m.mac.tokens.clone()) {
                    self.read(&file.items, path);
                }
            }
            Item::Mod(m) if public(&m.vis, &m.attrs) => {
                let inner = format!("{path}::{}", m.ident);
                self.lines.insert(inner.clone());
                if let Some((_, items)) = &m.content {
                    self.read(items, &inner);
                }
            }
            Item::Trait(t) if public(&t.vis, &t.attrs) => {
                for i in &t.items {
                    match i {
                        TraitItem::Fn(f) if shown(&f.attrs) => {
                            self.lines.insert(format!("{path}::{}::{}", t.ident, tokens(&f.sig)));
                        }
                        TraitItem::Type(ty) if shown(&ty.attrs) => {
                            self.lines.insert(format!("{path}::{}::{}", t.ident, tokens(ty)));
                        }
                        // `TraitItem` is non-exhaustive.
                        TraitItem::Const(_)
                        | TraitItem::Fn(_)
                        | TraitItem::Type(_)
                        | TraitItem::Macro(_)
                        | TraitItem::Verbatim(_)
                        | _ => {}
                    }
                }
            }
            Item::Impl(i) if shown(&i.attrs) => {
                let of = i.trait_.as_ref().map(|(t, _)| tokens(t)).unwrap_or_default();
                let owner = format!("{path}::impl {of} for {}", tokens(&i.self_ty));
                let reached =
                    |vis: &Visibility, attrs: &[Attribute]| shown(attrs) && (i.trait_.is_some() || public(vis, attrs));
                for item in &i.items {
                    match item {
                        ImplItem::Fn(f) if reached(&f.vis, &f.attrs) => {
                            self.lines.insert(format!("{owner}::{}", tokens(&f.sig)));
                        }
                        ImplItem::Const(c) if reached(&c.vis, &c.attrs) => {
                            self.lines.insert(format!("{owner}::{}: {}", c.ident, tokens(&c.ty)));
                        }
                        ImplItem::Type(t) if shown(&t.attrs) => {
                            self.lines.insert(format!("{owner}::{} = {}", t.ident, tokens(&t.ty)));
                        }
                        // `ImplItem` is non-exhaustive.
                        ImplItem::Const(_)
                        | ImplItem::Fn(_)
                        | ImplItem::Type(_)
                        | ImplItem::Macro(_)
                        | ImplItem::Verbatim(_)
                        | _ => {}
                    }
                }
            }
            // `Item` is non-exhaustive.
            Item::Const(_)
            | Item::Enum(_)
            | Item::ExternCrate(_)
            | Item::Fn(_)
            | Item::ForeignMod(_)
            | Item::Impl(_)
            | Item::Mod(_)
            | Item::Static(_)
            | Item::Struct(_)
            | Item::Trait(_)
            | Item::TraitAlias(_)
            | Item::Type(_)
            | Item::Union(_)
            | Item::Use(_)
            | Item::Verbatim(_)
            | _ => {}
        }
    }

    /// Records the re-exports of a `use` of `tree` in module `path`, with `source` the path that it has reached.
    fn uses(&mut self, tree: &UseTree, path: &str, source: &str) {
        let at = |name: &dyn std::fmt::Display| format!("{source}::{name}");
        match tree {
            UseTree::Path(p) if p.ident == "super" => {
                let parent = source.rsplit_once("::").map_or("", |(parent, _)| parent);
                self.uses(&p.tree, path, parent);
            }
            UseTree::Path(p) if p.ident == "self" => self.uses(&p.tree, path, source),
            UseTree::Path(p) => self.uses(&p.tree, path, &at(&p.ident)),
            UseTree::Name(n) => {
                self.lines.insert(format!("{path}::{}", n.ident));
                self.reexports.push((format!("{path}::{}", n.ident), at(&n.ident)));
            }
            UseTree::Rename(r) => {
                self.lines.insert(format!("{path}::{}", r.rename));
                self.reexports.push((format!("{path}::{}", r.rename), at(&r.ident)));
            }
            UseTree::Glob(_) => drop(self.lines.insert(format!("{path}::* from {source}"))),
            UseTree::Group(g) => g.items.iter().for_each(|t| self.uses(t, path, source)),
        }
    }

    /// Each path of a twin, alias or re-export mapped to one path of its set: two twins are one type, whichever of
    /// them the generator declares and whichever it aliases, and an item is the same in every module that has it.
    fn same(&self) -> BTreeMap<String, String> {
        fn root(parent: &BTreeMap<String, String>, path: &str) -> String {
            parent.get(path).map_or_else(|| path.to_owned(), |p| root(parent, p))
        }
        let mut parent = BTreeMap::new();
        let pairs = self.aliases.iter().filter(|(_, target)| self.declared.contains(target)).chain(&self.reexports);
        for (a, b) in pairs {
            let (ra, rb) = (root(&parent, a), root(&parent, b));
            if ra != rb {
                let (low, high) = if ra < rb { (ra, rb) } else { (rb, ra) };
                parent.insert(high, low);
            }
        }
        parent.keys().map(|k| (k.clone(), root(&parent, k))).collect()
    }

    /// The lines with each path of [`Surface::same`] written as its set's path, and without the lines that only say
    /// that two paths are one.
    fn normalized(&self) -> BTreeSet<String> {
        let same = self.same();
        let name = |path: &str| path.rsplit("::").next().unwrap_or(path).to_owned();
        // Inside a line a type is written by its name alone, so the names of twins are mapped too.
        let names: BTreeMap<String, String> = same
            .iter()
            .filter(|(k, _)| self.aliases.iter().any(|(alias, _)| alias == *k) || self.declared.contains(*k))
            .map(|(k, v)| (name(k), name(v)))
            .collect();
        let mut lines = BTreeSet::new();
        for line in &self.lines {
            let mut written = String::new();
            let mut word = String::new();
            for c in line.chars().chain(['\n']) {
                if c.is_alphanumeric() || c == '_' {
                    word.push(c);
                } else {
                    written.push_str(names.get(&word).unwrap_or(&word));
                    word.clear();
                    written.push(c);
                }
            }
            written.pop();
            let (head, rest) = written.split_once(' ').unwrap_or((&written, ""));
            let head = same
                .iter()
                .find_map(|(k, v)| {
                    let tail = head.strip_prefix(k.as_str())?;
                    (tail.is_empty() || tail.starts_with("::") || tail.starts_with('.')).then(|| format!("{v}{tail}"))
                })
                .unwrap_or_else(|| head.to_owned());
            if rest.strip_prefix("= ").is_some_and(|target| name(&head) == target) {
                continue;
            }
            lines.insert(format!("{head} {rest}"));
        }
        lines
    }
}

/// The public surface of each generated file of `doc`.
fn generated(doc: &Value) -> Vec<(String, BTreeSet<String>)> {
    let files = common::generate(doc, &[], &crate::emit::Options::default()).unwrap().files;
    files
        .into_iter()
        .map(|(name, text)| {
            let mut surface = Surface::default();
            surface.read(&syn::parse_file(&text).unwrap().items, "");
            (name, surface.normalized())
        })
        .collect()
}

#[test]
fn reordering_a_description_changes_no_public_name() {
    let mut changed = vec![];
    for version in ["v20", "v30", "v31", "v32"] {
        for entry in std::fs::read_dir(common::fixtures().join(version)).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "yaml") {
                continue;
            }
            let (doc, _) = crate::parse::parse_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            for ((name, written), (_, reordered)) in generated(&doc).iter().zip(generated(&reversed(&doc))) {
                for line in written.symmetric_difference(&reordered) {
                    changed.push(format!("{}/{name}: {line}", path.display()));
                }
            }
        }
    }
    assert!(changed.is_empty(), "reordering changed:\n{}", changed.join("\n"));
}
