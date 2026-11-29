//! The grammar data `rust/syntax-highlight-wrap/convert.ts` writes (`grammars.json`): per language, its raw mode
//! tree as a table of JS objects, read here into [`Obj`]s holding [`Val`]s, so the compiler can mutate and clone them
//! as highlight.js does.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;

use serde::Deserialize;
use serde_json::Value;
use serde_json::value::RawValue;

/// The JS callbacks found in the grammars (by `convert.ts`), plus the compiler's own `skipIfhasPrecedingDot`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Callback {
    Shebang,
    EndSameAsBeginBegin,
    EndSameAsBeginEnd,
    XmlIsTrulyOpeningTag,
    MathematicaSystemSymbol,
    RBeforeMatch,
    SkipIfHasPrecedingDot,
}

impl Callback {
    fn named(name: &str) -> Result<Self, String> {
        Ok(match name {
            "shebang" => Self::Shebang,
            "endSameAsBegin.begin" => Self::EndSameAsBeginBegin,
            "endSameAsBegin.end" => Self::EndSameAsBeginEnd,
            "xml.isTrulyOpeningTag" => Self::XmlIsTrulyOpeningTag,
            "mathematica.systemSymbol" => Self::MathematicaSystemSymbol,
            "r.beforeMatch" => Self::RBeforeMatch,
            _ => return Err(format!("Error: unknown callback {name}")),
        })
    }

    /// The name `convert.ts` gives it (for the compiled-tree check).
    #[cfg(test)]
    pub fn name(self) -> &'static str {
        match self {
            Self::Shebang => "shebang",
            Self::EndSameAsBeginBegin => "endSameAsBegin.begin",
            Self::EndSameAsBeginEnd => "endSameAsBegin.end",
            Self::XmlIsTrulyOpeningTag => "xml.isTrulyOpeningTag",
            Self::MathematicaSystemSymbol => "mathematica.systemSymbol",
            Self::RBeforeMatch => "r.beforeMatch",
            Self::SkipIfHasPrecedingDot => "dot",
        }
    }
}

/// A compiled keyword table: word to `[className, relevance]`.
pub type Keywords = HashMap<String, (String, f64)>;

/// A JS value inside a grammar, plus the values compilation stores on modes.
#[derive(Clone, Debug)]
pub enum Val {
    Undef,
    Null,
    Bool(bool),
    Num(f64),
    Str(Rc<str>),
    /// A RegExp, by its `source`.
    Re(Rc<str>),
    Arr(Rc<Vec<Val>>),
    /// An object of the heap.
    Ref(usize),
    Fn(Callback),
    /// A compiled keyword table (an object).
    Keywords(Rc<Keywords>),
    /// A compiled RegExp, by index into the language's regex table.
    Regex(usize),
    /// A `ResumableMultiRegex`, by index into the language's matchers.
    Matcher(usize),
}

impl Val {
    /// JS truthiness.
    pub fn truthy(&self) -> bool {
        match self {
            Val::Undef | Val::Null => false,
            Val::Bool(b) => *b,
            Val::Num(n) => *n != 0.0 && !n.is_nan(),
            Val::Str(s) => !s.is_empty(),
            _ => true,
        }
    }

    /// `typeof v === "object"` (`null` included).
    pub fn is_object(&self) -> bool {
        matches!(
            self,
            Val::Null | Val::Arr(_) | Val::Ref(_) | Val::Keywords(_) | Val::Re(_)
        )
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn str(s: &str) -> Val {
        Val::Str(Rc::from(s))
    }
}

/// A JS object: its own properties in insertion order, and whether it is frozen (writes to it are ignored).
#[derive(Clone, Debug, Default)]
pub struct Obj {
    pub frozen: bool,
    pub props: Vec<(Rc<str>, Val)>,
}

impl Obj {
    pub fn get(&self, key: &str) -> Option<&Val> {
        self.props.iter().find(|(k, _)| &**k == key).map(|(_, v)| v)
    }

    /// `obj[key]`, `undefined` when missing.
    pub fn val(&self, key: &str) -> Val {
        self.get(key).cloned().unwrap_or(Val::Undef)
    }

    pub fn truthy(&self, key: &str) -> bool {
        self.get(key).is_some_and(Val::truthy)
    }

    pub fn set(&mut self, key: &str, value: Val) {
        if self.frozen {
            return;
        }
        match self.props.iter_mut().find(|(k, _)| &**k == key) {
            Some((_, v)) => *v = value,
            None => self.props.push((Rc::from(key), value)),
        }
    }

    pub fn delete(&mut self, key: &str) {
        if !self.frozen {
            self.props.retain(|(k, _)| &**k != key);
        }
    }
}

#[derive(Deserialize)]
struct Data<'a> {
    eager: Vec<String>,
    order: Vec<String>,
    #[serde(rename = "systemSymbols")]
    system_symbols: Vec<String>,
    #[cfg(test)]
    compiled: HashMap<String, String>,
    #[serde(borrow)]
    languages: HashMap<String, &'a RawValue>,
}

/// The grammar data, parsed once.
pub struct Grammars {
    /// The languages `syntax-highlight.ts` registers eagerly, in order.
    pub eager: Vec<String>,
    /// `highlight.js/lib/index.js`'s registration order.
    pub order: Vec<String>,
    /// Mathematica's `SYSTEM_SYMBOLS`, as UTF-16.
    pub system_symbols: HashSet<Vec<u16>>,
    /// Per language, the hash of highlight.js's compiled mode tree.
    #[cfg(test)]
    pub compiled: HashMap<String, String>,
    languages: HashMap<String, &'static RawValue>,
}

static DATA: &str = include_str!("grammars.json");

pub fn grammars() -> &'static Grammars {
    static GRAMMARS: OnceLock<Grammars> = OnceLock::new();
    GRAMMARS.get_or_init(|| {
        // INFALLIBLE: grammars.json is generated by convert.ts and checked by the crate's tests.
        let data: Data<'static> =
            serde_json::from_str(DATA).unwrap_or_else(|e| panic!("grammars.json: {e}"));
        Grammars {
            eager: data.eager,
            order: data.order,
            system_symbols: data
                .system_symbols
                .iter()
                .map(|s| s.encode_utf16().collect())
                .collect(),
            #[cfg(test)]
            compiled: data.compiled,
            languages: data.languages,
        }
    })
}

impl Grammars {
    /// The raw object table of `name`; object 0 is the language.
    pub fn objects(&self, name: &str) -> Result<Vec<Obj>, String> {
        let raw = self
            .languages
            .get(name)
            .ok_or_else(|| format!("Error: no grammar {name}"))?;
        let table: Vec<(u8, serde_json::Map<String, Value>)> =
            serde_json::from_str(raw.get()).map_err(|e| format!("Error: grammar {name}: {e}"))?;
        table
            .into_iter()
            .map(|(frozen, props)| {
                let props = props
                    .into_iter()
                    .map(|(k, v)| Ok((Rc::from(k.as_str()), val(&v)?)))
                    .collect::<Result<_, String>>()?;
                Ok(Obj {
                    frozen: frozen == 1,
                    props,
                })
            })
            .collect()
    }
}

fn val(v: &Value) -> Result<Val, String> {
    Ok(match v {
        Value::Null => Val::Null,
        Value::Bool(b) => Val::Bool(*b),
        Value::Number(n) => Val::Num(n.as_f64().unwrap_or(f64::NAN)),
        Value::String(s) => Val::str(s),
        Value::Array(a) => Val::Arr(Rc::new(a.iter().map(val).collect::<Result<_, _>>()?)),
        Value::Object(o) => match o.iter().next() {
            Some((k, Value::Number(n))) if k == "$ref" => {
                Val::Ref(n.as_u64().unwrap_or(0) as usize)
            }
            Some((k, Value::String(s))) if k == "$re" => Val::Re(Rc::from(s.as_str())),
            Some((k, Value::String(s))) if k == "$fn" => Val::Fn(Callback::named(s)?),
            Some((k, _)) if k == "$u" => Val::Undef,
            _ => return Err(format!("Error: unexpected grammar value {v}")),
        },
    })
}
