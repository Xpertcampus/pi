//! The Rust port of pi-schema's validator (ADR-014), recorded through `rust/schema-validator/check.ts`:
//! `compiler.ts`, `coerce.ts`, `explain.ts`, `validator.ts`, the closures of `checks.ts` and `annotations.ts`,
//! `resolver.ts`'s `Resolver` and `shared.ts`. Patterns run on `regress`, an ECMAScript regex engine.

#![forbid(unsafe_code)]

mod coerce;
mod compiler;
mod explain;
mod formats;
mod resolver;
mod value;

use serde_json::{Value, json};
use value::V;

/// Why a compile (or a check that compiles on first use) fails, as the TS throws it.
#[derive(Debug)]
pub enum Fail {
    Error(String),
    Syntax(String),
    Uri,
    Restart,
}

impl Fail {
    fn message(self) -> String {
        match self {
            Fail::Error(m) => m,
            Fail::Syntax(m) => format!("SyntaxError: {m}"),
            Fail::Uri => "URIError: URI malformed".into(),
            Fail::Restart => "Symbol(restart)".into(),
        }
    }
}

/// compile()'s options as `check.ts` builds them from its data options.
pub struct Opts {
    draft7: bool,
    formats: bool,
    schemas: Vec<(String, V)>,
    reject: bool,
    coerce: bool,
}

impl Opts {
    fn read(options: Option<&Value>) -> Opts {
        let o = options.map(V::from_json);
        let get = |k: &str| {
            o.as_ref()
                .and_then(V::obj)
                .and_then(|o| o.get(k))
                .cloned()
                .unwrap_or(V::Undef)
        };
        // `Object.entries(options.schemas ?? {})`.
        let schemas = match get("schemas") {
            V::Obj(s) => s.iter().map(|(k, x)| (k.clone(), x.clone())).collect(),
            V::Arr(s) => s
                .iter()
                .enumerate()
                .map(|(i, x)| (i.to_string(), x.clone()))
                .collect(),
            V::Str(s) => s
                .chars()
                .enumerate()
                .map(|(i, c)| (i.to_string(), V::Str(c.to_string().into())))
                .collect(),
            _ => Vec::new(),
        };
        Opts {
            draft7: get("draft").str() == Some("7"),
            formats: matches!(get("formats"), V::Bool(true)),
            schemas,
            reject: get("unresolvedRefs").str() == Some("reject"),
            coerce: matches!(get("coerce"), V::Bool(true)),
        }
    }
}

fn compile(schema: &Value, options: Option<&Value>) -> Result<(compiler::Compiler, Opts), String> {
    let o = Opts::read(options);
    let c = compiler::compiler(&V::from_json(schema), &o).map_err(Fail::message)?;
    Ok((c, o))
}

/// `Validator.errors`: `[]` for a valid value.
fn errors_of(c: &compiler::Compiler, v: &V) -> Result<Vec<Value>, Fail> {
    if c.test(&c.schema.clone(), resolver::DEFAULT_BASE, v)? {
        return Ok(Vec::new());
    }
    Ok(explain::Explainer::new(c)
        .errors(v)?
        .iter()
        .map(explain::E::to_json)
        .collect())
}

/// Port of `check` (`rust/schema-validator/check.ts:23`).
pub fn check(
    schema: serde_json::Value,
    value: serde_json::Value,
    options: Option<serde_json::Value>,
) -> Result<bool, String> {
    let (c, _) = compile(&schema, options.as_ref())?;
    c.test(
        &c.schema.clone(),
        resolver::DEFAULT_BASE,
        &V::from_json(&value),
    )
    .map_err(Fail::message)
}

/// Port of `errors` (`rust/schema-validator/check.ts:28`).
pub fn errors(
    schema: serde_json::Value,
    value: serde_json::Value,
    options: Option<serde_json::Value>,
) -> Result<Vec<serde_json::Value>, String> {
    let (c, _) = compile(&schema, options.as_ref())?;
    errors_of(&c, &V::from_json(&value)).map_err(Fail::message)
}

/// Port of `parse` (`rust/schema-validator/check.ts:33`).
pub fn parse(
    schema: serde_json::Value,
    value: serde_json::Value,
    options: Option<serde_json::Value>,
) -> Result<serde_json::Value, String> {
    let (c, o) = compile(&schema, options.as_ref())?;
    let mut v = V::from_json(&value);
    if o.coerce {
        v = coerce::Coercer::new(&c).coerce(&v).map_err(Fail::message)?;
    }
    let errors = errors_of(&c, &v).map_err(Fail::message)?;
    Ok(if errors.is_empty() {
        json!({ "ok": true, "value": v.to_json() })
    } else {
        json!({ "ok": false, "errors": errors })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proto_keys_are_data() {
        let schema = json!({"properties": {"__proto__": {"type": "string"}}});
        let out = errors(schema, json!({"__proto__": 12, "a": 1}), None).unwrap();
        assert_eq!(
            out,
            vec![
                json!({"path": "/__proto__", "keyword": "type", "message": "expected string, got integer"})
            ]
        );
        let parsed = parse(
            json!({}),
            json!({"__proto__": 12}),
            Some(json!({"coerce": true})),
        )
        .unwrap();
        assert_eq!(parsed, json!({"ok": true, "value": {"__proto__": 12}}));
    }
}
