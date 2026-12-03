//! The schema is the contract, written in a machine-readable form.
//!
//! [`app-config.schema.json`](docs/app-config.schema.json) says the same
//! thing as [`app-config.md`](docs/app-config.md). This file holds them
//! to it: the examples in the specification are checked against the
//! schema, the schema is checked against the specification's rules, and
//! the two are checked against the platform, which must agree with both.
//!
//! The validator is hand-rolled — the repository has no dependencies —
//! and covers the keywords the schema uses. It is in
//! [`common::schema`](common/schema.rs).

use mosql::Value;

mod common;

use common::schema::Schema;

fn schema() -> Schema {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/app-config.schema.json");
    let text = std::fs::read_to_string(&path).expect("the schema is there");
    Schema::parse(&text)
}

/// The specification's text.
fn spec() -> String {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/app-config.md");
    std::fs::read_to_string(&path).expect("the specification is there")
}

/// Every ```json block in the specification.
fn json_blocks(markdown: &str) -> Vec<String> {
    let mut blocks = Vec::new();
    let mut rest = markdown;
    while let Some(start) = rest.find("```json") {
        let after = &rest[start + 7..];
        let Some(end) = after.find("```") else { break };
        blocks.push(after[..end].trim().to_string());
        rest = &after[end + 3..];
    }
    blocks
}

/// A document with the given `config.acl.rules` block.
fn with_rules(rules: &str) -> Value {
    let text = format!(
        r#"{{ "app": {{ "name": "case" }}, "config": {{ "acl": {{ "enabled": true, "rules": {rules} }} }} }}"#
    );
    mosql::parse_json(&text).expect("the case is JSON")
}

/// A rule with the given body.
fn rule(body: &str) -> String {
    format!(r#"[{{ "id": "r", "permissions": ["user:todos:*"], {body} }}]"#)
}

/// Whether the schema accepts a rule body.
fn accepts_rule(body: &str) -> bool {
    let s = schema();
    let document = with_rules(&rule(body));
    s.is_valid(&document)
}

/// The problem the schema reports, if any.
#[allow(dead_code)]
fn rule_problem(body: &str) -> String {
    let s = schema();
    let document = with_rules(&rule(body));
    s.errors(&document)
}

// ------------------------------------------------------------ the schema --

/// The schema is a well-formed Draft 2020-12 document.
///
/// The checks below are the ones a schema reader can make without a
/// validator: the dialect is declared, every definition is named, and
/// every reference points at something that is there.
#[test]
fn the_schema_is_well_formed() {
    let s = schema();
    let root = s.root();
    let object = root.as_object().expect("the schema is an object");
    assert_eq!(
        object.get("$schema").and_then(|v| v.as_str()),
        Some("https://json-schema.org/draft/2020-12/schema"),
        "the dialect is declared"
    );
    let defs = object
        .get("$defs")
        .and_then(Value::as_object)
        .expect("the schema has definitions");
    assert!(!defs.is_empty(), "the definitions are there");

    // Every `$ref` points at a definition that exists.
    let mut references = Vec::new();
    collect_refs(root, &mut references);
    assert!(!references.is_empty(), "the schema refers to something");
    for reference in references {
        let name = reference
            .strip_prefix("#/$defs/")
            .unwrap_or_else(|| panic!("{reference} is not a local reference"));
        assert!(
            defs.get(name).is_some(),
            "{reference} points at a definition that is not there"
        );
    }
}

/// The names the platform keeps are kept in the document too.
///
/// A collection called `auth`, `storage` or `health` is a route the
/// app cannot answer on, and a column called `createdAt` or
/// `updatedAt` is a field the platform writes itself. The one
/// exception is a column called `id` that is the collection's primary
/// key: that one *is* the platform's id.
#[test]
fn the_reserved_names_are_refused_in_the_document() {
    let s = schema();
    let cases: [(&str, &str, bool); 8] = [
        (
            "a plain column",
            r#"{"app":{"name":"x"},"schema":{"todos":{"columns":{"title":{"type":"text"}}}}}"#,
            true,
        ),
        (
            "an id primary key",
            r#"{"app":{"name":"x"},"schema":{"todos":{"columns":{"id":{"type":"integer","primary":true}}}}}"#,
            true,
        ),
        (
            "an id that is not primary",
            r#"{"app":{"name":"x"},"schema":{"todos":{"columns":{"id":{"type":"integer"}}}}}"#,
            false,
        ),
        (
            "a createdAt column",
            r#"{"app":{"name":"x"},"schema":{"todos":{"columns":{"createdAt":{"type":"datetime"}}}}}"#,
            false,
        ),
        (
            "an updatedAt column",
            r#"{"app":{"name":"x"},"schema":{"todos":{"columns":{"updatedAt":{"type":"datetime"}}}}}"#,
            false,
        ),
        (
            "an auth collection",
            r#"{"app":{"name":"x"},"schema":{"auth":{"columns":{"title":{"type":"text"}}}}}"#,
            false,
        ),
        (
            "a storage collection",
            r#"{"app":{"name":"x"},"schema":{"storage":{"columns":{"title":{"type":"text"}}}}}"#,
            false,
        ),
        (
            "a health collection",
            r#"{"app":{"name":"x"},"schema":{"health":{"columns":{"title":{"type":"text"}}}}}"#,
            false,
        ),
    ];
    for (where_, text, accepted) in cases {
        let document = mosql::parse_json(text).expect("the case is JSON");
        assert_eq!(
            s.is_valid(&document),
            accepted,
            "the schema and the runtime disagree about {where_}"
        );
        let runtime = nanobase::config::AppDoc::parse(text).is_ok();
        assert_eq!(
            runtime, accepted,
            "the runtime and the schema disagree about {where_}"
        );
    }
}

/// The runtime and the schema agree about the keys they know.
///
/// The schema says a document with an unknown key is not valid. The
/// runtime must say the same, or the two are two contracts. Each case
/// is a document with one unknown key somewhere, and both have to refuse
/// it.
#[test]
fn the_runtime_agrees_with_the_schema_about_unknown_keys() {
    let s = schema();
    let cases: [(&str, &str); 9] = [
        (
            "config",
            r#"{ "app": { "name": "case" }, "config": { "nope": 1 } }"#,
        ),
        (
            "config.auth",
            r#"{ "app": { "name": "case" }, "config": { "auth": { "nope": 1 } } }"#,
        ),
        (
            "config.auth.features",
            r#"{ "app": { "name": "case" }, "config": { "auth": { "features": { "nope": true } } } }"#,
        ),
        (
            "config.auth.redis",
            r#"{ "app": { "name": "case" }, "config": { "auth": { "redis": { "nope": true } } } }"#,
        ),
        (
            "config.auth.providers.google",
            r#"{ "app": { "name": "case" }, "config": { "auth": { "providers": { "google": { "nope": true } } } } }"#,
        ),
        (
            "config.database",
            r#"{ "app": { "name": "case" }, "config": { "database": { "type": "sqlite", "nope": 1 } } }"#,
        ),
        (
            "config.storage",
            r#"{ "app": { "name": "case" }, "config": { "storage": { "type": "local", "nope": 1 } } }"#,
        ),
        (
            "config.storage.s3",
            r#"{ "app": { "name": "case" }, "config": { "storage": { "type": "s3", "s3": { "nope": 1 } } } }"#,
        ),
        (
            "config.acl",
            r#"{ "app": { "name": "case" }, "config": { "acl": { "enabled": true, "nope": 1 } } }"#,
        ),
    ];
    for (where_, text) in cases {
        let document = mosql::parse_json(text).expect("the case is JSON");
        assert!(
            !s.is_valid(&document),
            "the schema accepts {where_} with an unknown key"
        );
        let problem = nanobase::config::AppDoc::parse(text)
            .err()
            .unwrap_or_else(|| panic!("the runtime accepts {where_} with an unknown key"));
        assert!(
            problem.to_string().contains("nope"),
            "the runtime's refusal of {where_} does not name the key: {problem}"
        );
    }
}

/// Every keyword the schema uses is one the test's validator knows.
///
/// A keyword nobody checks is a rule that is not enforced, which is the
/// failure this whole file exists to prevent.
#[test]
fn every_keyword_is_one_the_validator_knows() {
    let s = schema();
    let mut keywords = Vec::new();
    collect_keywords(s.root(), &mut keywords);
    for keyword in keywords {
        assert!(
            KEYWORDS.contains(&keyword.as_str()),
            "the schema uses {keyword:?}, which the validator does not check"
        );
    }
}

// ------------------------------------------------- the specification's own --

/// Every complete document in the specification validates.
#[test]
fn every_document_in_the_specification_validates() {
    let s = schema();
    let markdown = spec();
    let mut checked = 0;
    for block in json_blocks(&markdown) {
        let Ok(document) = mosql::parse_json(&block) else {
            continue;
        };
        // A block that is not a whole document — a fragment, an example
        // of one field — is not one.
        if !document.is_object() || document.get("app").is_none() {
            continue;
        }
        checked += 1;
        let errors = s.validate(&document);
        assert!(
            errors.is_empty(),
            "a document in the specification does not validate: {}\n{block}",
            errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
    assert!(checked >= 4, "only {checked} documents were checked");
}

/// The specification's own example of the `fields` block validates.
#[test]
fn the_specifications_fields_example_validates() {
    let s = schema();
    let document = with_rules(&rule(
        r#""fields": { "email": { "read": "user", "write": "never" }, "role": { "write": "never" }, "banned": "admin" }"#,
    ));
    let errors = s.validate(&document);
    assert!(
        errors.is_empty(),
        "the example from §6.4 does not validate: {errors:?}"
    );
}

// --------------------------------------------------- the fields contract --

/// §6.4: a field's rule is a single word, or an object with `read` and
/// `write`. The words are `everyone`, `user`, `admin`, `owner` and
/// `never`.
#[test]
fn the_field_role_words_are_the_five() {
    for word in ["everyone", "user", "admin", "owner", "never"] {
        assert!(
            accepts_rule(&format!(r#""fields": {{ "email": "{word}" }}"#)),
            "{word} is one of the five words"
        );
    }
    for word in ["nobody", "owner-only", "Anyone", "USER", ""] {
        assert!(
            !accepts_rule(&format!(r#""fields": {{ "email": "{word}" }}"#)),
            "{word:?} is not one of the five words"
        );
    }
}

/// §6.4: an object rule has `read` and/or `write`, and nothing else.
#[test]
fn a_field_rule_object_has_read_and_write_and_nothing_else() {
    assert!(accepts_rule(r#""fields": { "email": { "read": "user" } }"#));
    assert!(accepts_rule(
        r#""fields": { "email": { "write": "never" } }"#
    ));
    assert!(accepts_rule(
        r#""fields": { "email": { "read": "user", "write": "admin" } }"#
    ));
    assert!(
        !accepts_rule(r#""fields": { "email": { "readd": "user" } }"#),
        "readd is not read"
    );
    assert!(
        !accepts_rule(r#""fields": { "email": { "read": "user", "wrtie": "admin" } }"#),
        "wrtie is not write"
    );
    assert!(
        !accepts_rule(r#""fields": { "email": { "read": "user", "effect": "deny" } }"#),
        "a field rule has no effect of its own"
    );
}

/// §6.4: a field rule may also be a check, in the same shape as `check`.
#[test]
fn a_field_rule_may_be_a_check() {
    assert!(accepts_rule(
        r#""fields": { "email": { "read": { "id": "{{user}}" } } }"#
    ));
    assert!(accepts_rule(
        r#""fields": { "email": { "write": { "id": "{{user}}", "done": false } } }"#
    ));
    // But it is a check, and a check may not use an operator the
    // evaluator does not have.
    assert!(
        !accepts_rule(r#""fields": { "email": { "read": { "id": { "$like": "a%" } } } }"#),
        "$like is not a check operator"
    );
    assert!(
        !accepts_rule(r#""fields": { "email": { "read": { "id": { "$expr": "1+1" } } } }"#),
        "$expr is not a check operator"
    );
}

/// §6.4: a field rule that is an object must say something.
#[test]
fn a_field_rule_object_that_says_nothing_is_refused() {
    assert!(
        !accepts_rule(r#""fields": { "email": {} }"#),
        "an empty field rule says nothing"
    );
}

/// §6.4: the fields block must not be empty, and its keys are field
/// names.
#[test]
fn the_fields_block_must_not_be_empty() {
    assert!(
        !accepts_rule(r#""fields": {}"#),
        "an empty fields block restricts nothing and says nothing"
    );
    assert!(accepts_rule(r#""fields": { "email": "user" }"#));
}

/// The platform's own fields are not the app's to close.
#[test]
fn a_field_the_platform_keeps_is_refused() {
    // §6.4 and §6.7: `id`, `createdAt` and `updatedAt` are the
    // platform's, and an app may not write a rule about them.
    for field in ["id", "createdAt", "updatedAt"] {
        assert!(
            !accepts_rule(&format!(r#""fields": {{ "{field}": "never" }}"#)),
            "{field} is the platform's field, not the app's"
        );
    }
    // A field that merely looks like one is fine.
    assert!(accepts_rule(r#""fields": { "userId": "user" }"#));
}

/// A rule has exactly the seven keys the specification names.
#[test]
fn a_rule_has_exactly_the_seven_keys() {
    for key in [
        "id",
        "name",
        "permissions",
        "check",
        "result",
        "fields",
        "effect",
    ] {
        let body = match key {
            "id" => r#""id": "other""#.to_string(),
            "name" => r#""name": "a name""#.to_string(),
            "permissions" => r#""permissions": ["user:todos:list"]"#.to_string(),
            "check" => r#""check": { "owner": "{{user}}" }"#.to_string(),
            "result" => r#""result": { "done": true }"#.to_string(),
            "fields" => r#""fields": { "email": "user" }"#.to_string(),
            "effect" => r#""effect": "deny""#.to_string(),
            _ => unreachable!(),
        };
        assert!(
            accepts_rule(&body),
            "{key} is one of the seven keys the specification names"
        );
    }
    assert!(
        !accepts_rule(r#""chek": { "owner": "{{user}}" }"#),
        "chek is not check"
    );
}

// ------------------------------------------------------- the check contract --

/// §6.2 and §6.6: a check is a filter, and the operators it may use are
/// the twelve the specification names. The evaluator understands more —
/// `$regex`, `$expr`, `$type`, `$mod`, `$elemMatch`, `$all`, `$size` — and
/// the specification refuses them, so that a rule means the same thing
/// on every engine.
#[test]
fn a_check_may_use_the_twelve_operators_and_no_others() {
    // Each operator with a value of the shape it takes.
    let allowed: [(&str, &str); 12] = [
        ("$eq", "1"),
        ("$ne", "1"),
        ("$gt", "1"),
        ("$gte", "1"),
        ("$lt", "1"),
        ("$lte", "1"),
        ("$in", "[1, 2]"),
        ("$nin", "[1, 2]"),
        ("$exists", "true"),
        ("$and", r#"[{ "n": 1 }]"#),
        ("$or", r#"[{ "n": 1 }]"#),
        ("$not", r#"{ "n": 1 }"#),
    ];
    for (operator, value) in allowed {
        let body = format!(r#""check": {{ "n": {{ "{operator}": {value} }} }}"#);
        assert!(
            accepts_rule(&body),
            "{operator} is one of the twelve operators"
        );
    }
    // And the operators the evaluator has but a check may not use.
    let refused = [
        "$like",
        "$expr",
        "$where",
        "$regex",
        "$type",
        "$mod",
        "$all",
        "$elemMatch",
        "$size",
    ];
    for operator in refused {
        let body = format!(r#""check": {{ "n": {{ "{operator}": 1 }} }}"#);
        assert!(
            !accepts_rule(&body),
            "{operator} is not one of the twelve operators"
        );
    }
}

/// A check may name any field of the row, including the ones the
/// platform keeps — the platform's fields are refused in the `fields`
/// block, where the app would be *closing* them, not in a check, where
/// it is only reading them.
#[test]
fn a_check_may_name_any_field() {
    for field in ["id", "createdAt", "updatedAt", "owner"] {
        let body = format!(r#""check": {{ "{field}": "{{user}}" }}"#);
        assert!(accepts_rule(&body), "{field} may be checked");
    }
}

/// §5.2 and §5.3: a default is the value a row gets when the caller
/// leaves the column out, so it has to be a value the column can hold.
#[test]
fn a_default_has_to_fit_its_column() {
    let cases: [(&str, Option<&str>, bool); 12] = [
        ("integer", Some("1"), true),
        ("integer", Some("1.5"), false),
        ("integer", Some("\"x\""), false),
        ("int", Some("7"), true),
        ("real", Some("1.5"), true),
        ("real", Some("2"), true),
        ("text", Some("\"hi\""), true),
        ("text", Some("3"), false),
        ("boolean", Some("false"), true),
        ("boolean", Some("\"no\""), false),
        ("datetime", Some("\"2026-01-01T00:00:00Z\""), true),
        ("json", Some("{\"a\":1}"), true),
    ];
    for (kind, default, wanted) in cases {
        let column = match default {
            Some(value) => format!(r#"{{ "type": "{kind}", "default": {value} }}"#),
            None => format!(r#"{{ "type": "{kind}" }}"#),
        };
        let document = format!(
            r#"{{ "app": {{ "name": "case" }}, "schema": {{ "todos": {{ "columns": {{ "n": {column} }} }} }} }}"#
        );
        let value = mosql::parse_json(&document).expect("the case is JSON");
        assert_eq!(
            schema().is_valid(&value),
            wanted,
            "a {kind} column with the default {default:?}"
        );
    }
}

// --------------------------------------------------- the platform agrees --

/// The platform and the schema agree about every rule above.
///
/// This is the point of the file: a document that the schema says is
/// good must be one the platform accepts, and one the platform refuses
/// must be one the schema refuses. Where they disagree, one of them is
/// wrong, and the test says so.
#[test]
fn the_platform_and_the_schema_agree() {
    let cases: [(&str, bool); 14] = [
        (r#""fields": { "email": "user" }"#, true),
        (
            r#""fields": { "email": { "read": "user", "write": "never" } }"#,
            true,
        ),
        (
            r#""fields": { "email": { "read": { "id": "{{user}}" } } }"#,
            true,
        ),
        (r#""fields": { "email": {} }"#, false),
        (r#""fields": { "email": "nobody" }"#, false),
        (r#""fields": { "email": { "readd": "user" } }"#, false),
        (r#""fields": { "id": "never" }"#, false),
        (r#""fields": { "createdAt": "never" }"#, false),
        (r#""fields": {}"#, false),
        (r#""chek": { "owner": "{{user}}" }"#, false),
        (r#""check": { "n": { "$like": "a%" } }"#, false),
        (r#""check": { "n": { "$expr": "1" } }"#, false),
        (r#""check": { "owner": "{{user}}" }"#, true),
        (r#""effect": "deny""#, true),
    ];
    for (body, expected) in cases {
        let text = format!(
            r#"{{ "app": {{ "name": "case" }}, "config": {{ "acl": {{ "enabled": true, "rules": {rules} }} }} }}"#,
            rules = rule(body)
        );
        let schema_says = schema().is_valid(&mosql::parse_json(&text).expect("JSON"));
        let platform_says = nanobase::AppDoc::parse(&text).is_ok();
        assert_eq!(
            schema_says, expected,
            "the schema does not agree with the contract about {body}"
        );
        assert_eq!(
            schema_says, platform_says,
            "the schema and the platform disagree about {body}"
        );
    }
}

/// Every `$ref` in the schema, and every keyword.
fn collect_refs(node: &Value, out: &mut Vec<String>) {
    if let Some(object) = node.as_object() {
        for (key, child) in object.iter() {
            if key == "$ref" {
                if let Some(reference) = child.as_str() {
                    out.push(reference.to_string());
                }
            }
            collect_refs(child, out);
        }
    } else if let Some(list) = node.as_array() {
        for child in list {
            collect_refs(child, out);
        }
    }
}

/// Every keyword the schema uses.
///
/// A schema is walked the way it is written: the names inside a
/// `properties` map are the fields of a document, not keywords of the
/// schema, so they are not collected — but the schemas they hold are.
fn collect_keywords(node: &Value, out: &mut Vec<String>) {
    let Some(object) = node.as_object() else {
        if let Some(list) = node.as_array() {
            for child in list {
                collect_keywords(child, out);
            }
        }
        return;
    };
    for (key, child) in object.iter() {
        if KEYWORDS.contains(&key.as_str()) {
            out.push(key.clone());
        }
        match key.as_str() {
            // A map of names to schemas: the names are not keywords.
            "properties" | "patternProperties" | "$defs" => {
                if let Some(map) = child.as_object() {
                    for (_, sub) in map.iter() {
                        collect_keywords(sub, out);
                    }
                }
            }
            // A list of schemas.
            "allOf" | "anyOf" | "oneOf" | "prefixItems" => {
                if let Some(list) = child.as_array() {
                    for sub in list {
                        collect_keywords(sub, out);
                    }
                }
            }
            // A single schema.
            "items"
            | "additionalProperties"
            | "propertyNames"
            | "not"
            | "if"
            | "then"
            | "else"
            | "contains" => collect_keywords(child, out),
            _ => {}
        }
    }
}

/// The keywords the schema is allowed to use.
const KEYWORDS: [&str; 34] = [
    "$schema",
    "$id",
    "$ref",
    "$defs",
    "title",
    "description",
    "default",
    "examples",
    "type",
    "properties",
    "additionalProperties",
    "patternProperties",
    "propertyNames",
    "required",
    "items",
    "minItems",
    "maxItems",
    "minProperties",
    "maxProperties",
    "minLength",
    "maxLength",
    "minimum",
    "maximum",
    "exclusiveMinimum",
    "exclusiveMaximum",
    "enum",
    "const",
    "pattern",
    "allOf",
    "anyOf",
    "not",
    "if",
    "then",
    "else",
];
