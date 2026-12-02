//! `packages/schema/src/resolver.ts`: the `Resolver` class, which resolver-rs kept in TypeScript for its identity
//! keys. Here schema objects are `Rc`s, so their identity is their address.

use super::Fail;
use super::value::{V, units};
use std::collections::{HashMap, HashSet};

pub const DEFAULT_BASE: &str = "https://json-schema.invalid/root.json";

const SCHEMA_KEYWORDS: [&str; 12] = [
    "additionalProperties",
    "propertyNames",
    "contains",
    "not",
    "if",
    "then",
    "else",
    "unevaluatedProperties",
    "unevaluatedItems",
    "additionalItems",
    "contentSchema",
    "items",
];
const MAP_KEYWORDS: [&str; 6] = [
    "properties",
    "patternProperties",
    "$defs",
    "definitions",
    "dependentSchemas",
    "dependencies",
];
const ARRAY_KEYWORDS: [&str; 5] = ["allOf", "anyOf", "oneOf", "prefixItems", "items"];

/// A schema and the base URI its references resolve against.
pub struct Resolved {
    pub node: V,
    pub base: String,
}

pub struct Resolver {
    pub draft7: bool,
    pub base_of: HashMap<usize, String>,
    pub dynamic_anchors: HashMap<String, V>,
    root: V,
    schemas: Vec<(String, V)>,
    registry: HashMap<String, V>,
    reject: bool,
    unresolved: HashSet<String>,
    resources: HashMap<String, V>,
    anchors: HashMap<String, V>,
    indexed: bool,
}

/// The string value of keyword `k` of a schema object.
pub fn str_kw<'a>(node: &'a V, k: &str) -> Option<&'a str> {
    node.obj().and_then(|o| o.get(k)).and_then(V::str)
}

impl Resolver {
    pub fn new(root: V, draft7: bool, schemas: Vec<(String, V)>, reject: bool) -> Self {
        Resolver {
            draft7,
            base_of: HashMap::new(),
            dynamic_anchors: HashMap::new(),
            root,
            schemas,
            registry: HashMap::new(),
            reject,
            unresolved: HashSet::new(),
            resources: HashMap::new(),
            anchors: HashMap::new(),
            indexed: false,
        }
    }

    /// `baseFor`: the base URI of `node`, whose parent has `base`.
    pub fn base_for(&mut self, node: &V, base: &str) -> String {
        if let Some(b) = self.base_of.get(&node.id()) {
            return b.clone();
        }
        let Some(id) = str_kw(node, "$id") else {
            return base.to_string();
        };
        if !self.indexed {
            self.ensure_indexed();
            if let Some(b) = self.base_of.get(&node.id()) {
                return b.clone();
            }
        }
        if self.draft7 && (str_kw(node, "$ref").is_some() || id.starts_with('#')) {
            return base.to_string();
        }
        document_of(&resolve_uri(id, base)).to_string()
    }

    pub fn ensure_indexed(&mut self) {
        if self.indexed {
            return;
        }
        self.indexed = true;
        for (uri, schema) in std::mem::take(&mut self.schemas) {
            self.registry.insert(
                document_of(&resolve_uri(&uri, DEFAULT_BASE)).to_string(),
                schema,
            );
        }
        self.resources
            .insert(DEFAULT_BASE.into(), self.root.clone());
        self.index(&self.root.clone(), DEFAULT_BASE);
    }

    /// `resolve`: the schema a reference names; with `unresolvedRefs: "reject"`, `false` where it names nothing.
    pub fn resolve(&mut self, r: &str, base: &str) -> Result<Resolved, Fail> {
        self.ensure_indexed();
        match self.find(r, base) {
            Err(_) if self.reject => {
                self.unresolved.insert(resolve_uri(r, base));
                Ok(Resolved {
                    node: V::Bool(false),
                    base: base.into(),
                })
            }
            found => found,
        }
    }

    pub fn is_unresolved(&self, r: &str, base: &str) -> bool {
        self.unresolved.contains(&resolve_uri(r, base))
    }

    fn find(&mut self, r: &str, base: &str) -> Result<Resolved, Fail> {
        let uri = resolve_uri(r, base);
        let doc = document_of(&uri).to_string();
        let fragment = if uri.len() > doc.len() {
            decode_uri_component(&uri[doc.len() + 1..])?
        } else {
            String::new()
        };
        let root = match self.resources.get(&doc) {
            Some(root) => root.clone(),
            None => self.load(&doc).ok_or_else(|| {
                Fail::Error(format!(
                    "Unresolved $ref {r} (no schema registered for {doc})"
                ))
            })?,
        };
        if fragment.is_empty() {
            return Ok(Resolved {
                node: root,
                base: doc,
            });
        }
        if fragment.starts_with('/') {
            return self.pointer(&root, &doc, &fragment);
        }
        let target = self
            .anchors
            .get(&format!("{doc}#{fragment}"))
            .cloned()
            .ok_or_else(|| {
                Fail::Error(format!(
                    "Unresolved $ref {r} (no anchor {fragment} in {doc})"
                ))
            })?;
        let base = self.base_of.get(&target.id()).cloned().unwrap_or(doc);
        Ok(Resolved { node: target, base })
    }

    /// Whether `node` is the root of the schema resource at `base`.
    pub fn is_resource(&mut self, node: &V, base: &str) -> bool {
        self.ensure_indexed();
        self.resources
            .get(base)
            .is_some_and(|r| r.id() != 0 && r.id() == node.id())
    }

    fn index(&mut self, node: &V, base: &str) {
        let Some(o) = node.obj() else { return };
        if self.base_of.contains_key(&node.id()) {
            return;
        }
        let mut b = base.to_string();
        let ref_only = self.draft7 && str_kw(node, "$ref").is_some();
        if let (false, Some(id)) = (ref_only, str_kw(node, "$id")) {
            if self.draft7 && id.starts_with('#') {
                self.anchors
                    .insert(format!("{}{id}", document_of(&b)), node.clone());
            } else {
                let uri = resolve_uri(id, &b);
                b = document_of(&uri).to_string();
                self.resources.insert(b.clone(), node.clone());
                if units(&uri) > units(&b) + 1 {
                    self.anchors.insert(uri, node.clone());
                }
            }
        }
        self.base_of.insert(node.id(), b.clone());
        if ref_only {
            return;
        }
        if !self.draft7 {
            if let Some(a) = str_kw(node, "$anchor") {
                self.anchors.insert(format!("{b}#{a}"), node.clone());
            }
            if let Some(a) = str_kw(node, "$dynamicAnchor") {
                self.anchors.insert(format!("{b}#{a}"), node.clone());
                self.dynamic_anchors
                    .insert(format!("{b}#{a}"), node.clone());
            }
        }
        for k in SCHEMA_KEYWORDS {
            if let Some(s) = o.get(k) {
                self.index(s, &b);
            }
        }
        for k in MAP_KEYWORDS {
            if let Some(V::Obj(map)) = o.get(k) {
                for s in map.values() {
                    self.index(s, &b);
                }
            }
        }
        for k in ARRAY_KEYWORDS {
            if let Some(V::Arr(list)) = o.get(k) {
                for s in list.iter() {
                    self.index(s, &b);
                }
            }
        }
    }

    fn load(&mut self, doc: &str) -> Option<V> {
        let schema = self.registry.get(doc)?.clone();
        self.resources.insert(doc.into(), schema.clone());
        self.index(&schema, doc);
        Some(schema)
    }

    fn pointer(&self, root: &V, base: &str, fragment: &str) -> Result<Resolved, Fail> {
        let mut node = root.clone();
        let mut b = base.to_string();
        for raw in fragment.split('/').skip(1) {
            let key = raw.replace("~1", "/").replace("~0", "~");
            // shortcut: an array's `length` is not a pointer step here; no schema points at it.
            let next = match &node {
                V::Obj(o) => o.get(&key).cloned(),
                V::Arr(a) => key
                    .parse::<usize>()
                    .ok()
                    .filter(|i| i.to_string() == key)
                    .and_then(|i| a.get(i).cloned()),
                _ => None,
            };
            node = match next {
                Some(V::Undef) | None => {
                    return Err(Fail::Error(format!(
                        "Unresolved $ref #{fragment} in {base}"
                    )));
                }
                Some(n) => n,
            };
            if let Some(nb) = self.base_of.get(&node.id()).filter(|_| node.id() != 0) {
                b = nb.clone();
            }
        }
        Ok(Resolved { node, base: b })
    }
}

/// `resolveUri`, shared with resolver-rs: `new URL(ref, base).href`.
pub fn resolve_uri(r: &str, base: &str) -> String {
    match url::Url::parse(base).and_then(|b| b.join(r)) {
        Ok(uri) => uri.into(),
        Err(_) if r.starts_with('#') => format!("{}{r}", document_of(base)),
        Err(_) => r.to_string(),
    }
}

/// `documentOf`, shared with resolver-rs.
pub fn document_of(uri: &str) -> &str {
    uri.find('#').map_or(uri, |hash| &uri[..hash])
}

/// `decodeURIComponent`.
fn decode_uri_component(s: &str) -> Result<String, Fail> {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = s
                .get(i + 1..i + 3)
                .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()))
                .and_then(|h| u8::from_str_radix(h, 16).ok());
            out.push(hex.ok_or(Fail::Uri)?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).map_err(|_| Fail::Uri)
}
