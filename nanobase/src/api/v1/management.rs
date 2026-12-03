//! The management API — `/api/v1/management`.
//!
//! One application, named by the header. Everything here is about the
//! application the header names: its document, its configuration, the
//! collections it declares, its keys and its methods.
//!
//! The header is not a credential. It says *which* application the
//! request is about; the credential says whether the caller may touch
//! it, and a key made for one application may not touch another.

use super::*;
use crate::platform::{ConfigRevision, RevisionDraft};

/// The routes under `/api/v1/management`.
pub fn route(api: &Api, req: &Request, rest: &[&str]) -> Result<Response, ApiError> {
    match rest {
        [] => Err(ApiError::not_found("NOT_FOUND", "no such route")),
        ["app"] => {
            let (app, principal) = selected(api, req)?;
            match req.method.as_str() {
                "GET" => {
                    principal.require(apikey::SCOPE_APPS_READ, "read the app")?;
                    api.show_app(req, &app, &principal)
                }
                "PATCH" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "change the app")?;
                    api.patch_app(req, &app)
                }
                _ => Err(method_not_allowed("GET, PATCH")),
            }
        }
        ["config"] => {
            let (app, principal) = selected(api, req)?;
            match req.method.as_str() {
                "GET" => {
                    principal.require(apikey::SCOPE_APPS_READ, "read the configuration")?;
                    Ok(json(200, &config_of(api, &app)?))
                }
                "PUT" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "change the configuration")?;
                    apply_config(api, req, &app, &principal)
                }
                _ => Err(method_not_allowed("GET, PUT")),
            }
        }
        // The change plan: what an apply would change, and what it would
        // touch. Nothing is written down.
        ["config", "plan"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "change the configuration")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            plan_config(api, req, &app)
        }
        // The apply: the same change, recorded and written down together.
        ["config", "apply"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "change the configuration")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            apply_config(api, req, &app, &principal)
        }
        // The rollback: an earlier configuration, applied again. The
        // history is not erased — the rollback is a revision of its own.
        ["config", "rollback"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "change the configuration")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            rollback_config(api, req, &app, &principal)
        }
        // The history: what has been applied, and what it changed.
        ["config-versions"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_READ, "read the configuration")?;
            if req.method != "GET" {
                return Err(method_not_allowed("GET"));
            }
            Ok(json(200, &revisions_value(api, &app)))
        }
        ["config-versions", id] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_READ, "read the configuration")?;
            if req.method != "GET" {
                return Err(method_not_allowed("GET"));
            }
            Ok(json(200, &revision_value(api, &app, id)?))
        }
        ["config", "validate"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "change the configuration")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            validate_config(api, req, &app)
        }
        ["database", "test"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "change the app")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            api.test_database(req, &app)
        }
        ["collections"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_ROWS_READ, "read the collections")?;
            if req.method != "GET" {
                return Err(method_not_allowed("GET"));
            }
            let names: Vec<Value> = schema_of(api, &app)?
                .iter()
                .map(|(name, _)| Value::str(name))
                .collect();
            let mut body = Object::new();
            body.set("collections", Value::Array(names));
            Ok(json(200, &Value::Object(body)))
        }
        ["collections", name] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_ROWS_READ, "read the collections")?;
            if req.method != "GET" {
                return Err(method_not_allowed("GET"));
            }
            let schema = schema_of(api, &app)?;
            let Some((_, definition)) = schema.iter().find(|(n, _)| n.as_str() == *name) else {
                return Err(ApiError::not_found("NOT_FOUND", "no such collection"));
            };
            let mut body = Object::new();
            body.set("name", Value::str(*name));
            body.set(
                "columns",
                definition.get("columns").cloned().unwrap_or(Value::Null),
            );
            Ok(json(200, &Value::Object(body)))
        }
        ["keys"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_ADMIN, "manage API keys")?;
            match req.method.as_str() {
                "GET" => api.list_keys(&app),
                "POST" => api.create_key(req, &app),
                _ => Err(method_not_allowed("GET, POST")),
            }
        }
        ["keys", id] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_ADMIN, "manage API keys")?;
            match req.method.as_str() {
                "GET" => api.show_key(&app, id),
                "PATCH" => api.patch_key(req, &app, id),
                "DELETE" => api.remove_key(&app, id),
                _ => Err(method_not_allowed("GET, PATCH, DELETE")),
            }
        }
        ["methods"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_READ, "read the app")?;
            if req.method != "GET" {
                return Err(method_not_allowed("GET"));
            }
            api.require_app(&app)?;
            let mut body = Object::new();
            body.set(
                "methods",
                Value::Array(
                    api.service()
                        .method_names()
                        .into_iter()
                        .map(Value::str)
                        .collect(),
                ),
            );
            Ok(json(200, &Value::Object(body)))
        }
        ["methods", name] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "call an app's methods")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            api.require_app(&app)?;
            api.call_method(req, name)
        }
        ["health"] => {
            let (app, _) = selected(api, req)?;
            let mut body = Object::new();
            body.set("status", Value::str("ok"));
            body.set("app", Value::str(app));
            body.set("version", Value::str(crate::VERSION));
            Ok(json(200, &Value::Object(body)))
        }
        ["status"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_READ, "read the app")?;
            let record = api
                .service()
                .find(&app)
                .map_err(|e| platform_error("platform", e))?
                .ok_or_else(|| ApiError::not_found("NOT_FOUND", "no such app"))?;
            let doc = record.get("doc");
            let config = doc.and_then(|d| d.get("config"));
            let mut body = Object::new();
            body.set("id", Value::str(app));
            body.set(
                "name",
                doc.and_then(|d| d.get("app"))
                    .and_then(|a| a.get("name"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            body.set(
                "database",
                config
                    .and_then(|c| c.get("database"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            body.set(
                "storage",
                config
                    .and_then(|c| c.get("storage"))
                    .cloned()
                    .unwrap_or(Value::Null),
            );
            Ok(json(200, &Value::Object(body)))
        }
        _ => Err(ApiError::not_found("NOT_FOUND", "no such route")),
    }
}

/// The application the header names, and who is asking.
///
/// The header says which application; the credential says whether the
/// caller may touch it. The two are checked separately, and the second
/// is checked against the first — a key made for one application may
/// not reach another.
fn selected(api: &Api, req: &Request) -> Result<(String, Principal), ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate(req)?;
    api.require_app_access(&principal, &app)?;
    Ok((app, principal))
}

/// The application's configuration, as the world sees it.
///
/// The secrets are taken out: the document the platform holds is
/// redacted, and the configuration is part of it. The paths of the
/// secrets are in the application's own record.
fn config_of(api: &Api, app: &str) -> Result<Value, ApiError> {
    let record = api
        .service()
        .find(app)
        .map_err(|e| platform_error("platform", e))?
        .ok_or_else(|| ApiError::not_found("NOT_FOUND", "no such app"))?;
    Ok(record
        .get("doc")
        .and_then(|d| d.get("config"))
        .cloned()
        .unwrap_or(Value::Null))
}

/// The collections the application's document declares.
fn schema_of(api: &Api, app: &str) -> Result<Vec<(String, Value)>, ApiError> {
    let record = api
        .service()
        .find(app)
        .map_err(|e| platform_error("platform", e))?
        .ok_or_else(|| ApiError::not_found("NOT_FOUND", "no such app"))?;
    let Some(schema) = record
        .get("doc")
        .and_then(|d| d.get("schema"))
        .and_then(|s| s.as_object())
    else {
        return Ok(Vec::new());
    };
    Ok(schema.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
}

/// Apply a configuration to the application.
///
/// The configuration the caller sends is laid over the one the
/// application has: what they name changes, and what they do not name
/// stays — the database, the rules, the auth providers, and the
/// secrets, which the caller never sees and so could never send again.
/// The whole document is then checked, and it is saved only if it is
/// valid: a configuration that does not pass leaves the application as
/// it was.
///
/// The change and the revision that records it are written together, so
/// the history and the application never disagree about what is in
/// force.
fn apply_config(
    api: &Api,
    req: &Request,
    app: &str,
    principal: &Principal,
) -> Result<Response, ApiError> {
    let body = req.json()?;
    let before = config_of(api, app)?;
    let doc = document_with(api, app)?;
    let doc = with_config(doc, &body);
    let parsed = AppDoc::from_value_with_secrets(&doc, api.secrets()).map_err(|e| {
        ApiError::new(
            422,
            "INVALID_DOCUMENT",
            format!("the document is not valid: {e}"),
        )
    })?;
    let after = redacted_config_of(&parsed);
    let changes = changes_between(&before, &after);
    let checksum = checksum_of(&after);
    let draft = RevisionDraft {
        author: author_of(principal),
        summary: summary_of(&changes),
        status: "applied".to_string(),
        config: after,
        secrets: parsed.secret_paths(),
        version: parsed.meta.config_version.unwrap_or(1),
        checksum,
    };
    let (record, revision) = api
        .service()
        .apply_config(app, parsed, draft)
        .map_err(|e| platform_error("platform", e))?;
    let mut out = Object::new();
    out.set("revision", revision_summary_value(&revision));
    out.set("changes", Value::Array(changes));
    out.set("app", record);
    Ok(json(200, &Value::Object(out)))
}

/// The change plan: what an apply would change, and what it would touch.
///
/// Nothing is written down. The plan is the answer to "what does this
/// do?", and it is made of the configuration as the world sees it — a
/// secret is never in it.
fn plan_config(api: &Api, req: &Request, app: &str) -> Result<Response, ApiError> {
    let body = req.json()?;
    let before = config_of(api, app)?;
    let doc = document_with(api, app)?;
    let doc = with_config(doc, &body);
    let mut out = Object::new();
    match AppDoc::from_value_with_secrets(&doc, api.secrets()) {
        Ok(parsed) => {
            let after = redacted_config_of(&parsed);
            let changes = changes_between(&before, &after);
            out.set("valid", Value::Bool(true));
            out.set("issues", Value::Array(Vec::new()));
            out.set("changes", Value::Array(changes.clone()));
            out.set("services", services_of(&changes));
            out.set("summary", Value::str(summary_of(&changes)));
            Ok(json(200, &Value::Object(out)))
        }
        Err(e) => {
            // The plan of a configuration that does not pass is a
            // refusal, and it says why.
            let wire = e.to_wire();
            let mut body = match wire {
                Value::Object(object) => object,
                _ => Object::new(),
            };
            body.set("valid", Value::Bool(false));
            body.set("changes", Value::Array(Vec::new()));
            body.set("services", Value::Array(Vec::new()));
            Ok(json(422, &Value::Object(body)))
        }
    }
}

/// Roll back to an earlier revision.
///
/// The revision holds the configuration as the world sees it. Laying it
/// over the application's own keeps the secrets — a rollback does not
/// take the credentials away — and the rollback is recorded as a
/// revision of its own, so the history is never erased.
fn rollback_config(
    api: &Api,
    req: &Request,
    app: &str,
    principal: &Principal,
) -> Result<Response, ApiError> {
    let body = req.json()?;
    let id = body
        .get("revision")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .ok_or_else(|| ApiError::invalid_request("revision is required"))?
        .to_string();
    let revision = api
        .service()
        .find_revision(app, &id)
        .ok_or_else(|| ApiError::not_found("NOT_FOUND", "no such revision"))?;
    let before = config_of(api, app)?;
    let doc = document_with(api, app)?;
    // What the application holds now: the secrets a rollback keeps are
    // the ones it still has.
    let held = AppDoc::read_value(&doc)
        .map(|parsed| parsed.secret_paths())
        .unwrap_or_default();
    let doc = with_config(doc, &revision.config);
    let parsed = AppDoc::from_value_with_secrets(&doc, api.secrets()).map_err(|e| {
        ApiError::new(
            422,
            "INVALID_DOCUMENT",
            format!("the document is not valid: {e}"),
        )
    })?;
    let after = redacted_config_of(&parsed);
    let changes = changes_between(&before, &after);
    let checksum = checksum_of(&after);
    // The secrets the revision held and the application no longer has.
    // The history keeps the paths and not the values, so these cannot be
    // restored — and the answer says so rather than losing them quietly.
    let missing: Vec<Value> = revision
        .secrets
        .iter()
        .filter(|path| !held.contains(path))
        .map(|path| Value::str(path.clone()))
        .collect();
    let draft = RevisionDraft {
        author: author_of(principal),
        summary: format!("rolled back to {}", revision.id),
        status: "rolled back".to_string(),
        config: after,
        secrets: parsed.secret_paths(),
        version: parsed.meta.config_version.unwrap_or(1),
        checksum,
    };
    let (record, revision) = api
        .service()
        .apply_config(app, parsed, draft)
        .map_err(|e| platform_error("platform", e))?;
    let mut out = Object::new();
    out.set("revision", revision_summary_value(&revision));
    out.set("changes", Value::Array(changes));
    out.set("missingSecrets", Value::Array(missing));
    out.set("app", record);
    Ok(json(200, &Value::Object(out)))
}

/// The history of an application's configurations, newest first.
fn revisions_value(api: &Api, app: &str) -> Value {
    let revisions: Vec<Value> = api
        .service()
        .revisions_of(app)
        .iter()
        .map(revision_summary_value)
        .collect();
    let mut out = Object::new();
    out.set("revisions", Value::Array(revisions));
    Value::Object(out)
}

/// One revision of an application, with the configuration it holds.
fn revision_value(api: &Api, app: &str, id: &str) -> Result<Value, ApiError> {
    let revision = api
        .service()
        .find_revision(app, id)
        .ok_or_else(|| ApiError::not_found("NOT_FOUND", "no such revision"))?;
    let mut out = match revision_summary_value(&revision) {
        Value::Object(object) => object,
        _ => Object::new(),
    };
    out.set("config", revision.config.clone());
    Ok(Value::Object(out))
}

/// A revision, without its configuration.
fn revision_summary_value(revision: &ConfigRevision) -> Value {
    let mut o = Object::new();
    o.set("id", Value::str(revision.id.clone()));
    o.set("app", Value::str(revision.app.clone()));
    o.set("createdAt", Value::str(revision.created_at.clone()));
    o.set("author", Value::str(revision.author.clone()));
    o.set("version", Value::Int(revision.version));
    o.set("checksum", Value::str(revision.checksum.clone()));
    o.set("summary", Value::str(revision.summary.clone()));
    o.set("status", Value::str(revision.status.clone()));
    o.set(
        "secrets",
        Value::Array(revision.secrets.iter().map(Value::str).collect()),
    );
    Value::Object(o)
}

/// The configuration of a document, as the world sees it.
fn redacted_config_of(doc: &AppDoc) -> Value {
    doc.redacted_value()
        .get("config")
        .cloned()
        .unwrap_or(Value::Null)
}

/// Who is applying: the owner, or the program holding a key.
fn author_of(principal: &Principal) -> String {
    match &principal.key {
        Some(key) => format!("key:{}", key.id),
        None => format!("owner:{}", principal.user.id),
    }
}

/// What changes between two configurations.
///
/// The paths are the ones a person reads — `config.database.type` — and
/// the values are the ones the world sees: both sides are the redacted
/// configurations, so a secret is never in the plan.
fn changes_between(from: &Value, to: &Value) -> Vec<Value> {
    let mut changes = Vec::new();
    diff_values(from, to, "config", &mut changes);
    changes
}

/// The difference between two values, path by path.
fn diff_values(from: &Value, to: &Value, path: &str, out: &mut Vec<Value>) {
    let (Some(a), Some(b)) = (from.as_object(), to.as_object()) else {
        if from != to {
            out.push(change_value(path, from, to));
        }
        return;
    };
    let mut keys: Vec<&str> = Vec::new();
    for key in a.keys() {
        keys.push(key);
    }
    for key in b.keys() {
        if !keys.contains(&key) {
            keys.push(key);
        }
    }
    for key in keys {
        let child = format!("{path}.{key}");
        match (a.get(key), b.get(key)) {
            (Some(x), Some(y)) => diff_values(x, y, &child, out),
            (Some(x), None) => out.push(change_value(&child, x, &Value::Null)),
            (None, Some(y)) => out.push(change_value(&child, &Value::Null, y)),
            (None, None) => {}
        }
    }
}

/// One change: the path, and what it was and what it would be.
fn change_value(path: &str, from: &Value, to: &Value) -> Value {
    let mut o = Object::new();
    o.set("path", Value::str(path));
    o.set("from", from.clone());
    o.set("to", to.clone());
    Value::Object(o)
}

/// The services a set of changes touches.
fn services_of(changes: &[Value]) -> Value {
    let mut services: Vec<String> = Vec::new();
    for change in changes {
        let Some(path) = change.get("path").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(section) = path.split('.').nth(1) else {
            continue;
        };
        let service = match section {
            "database" => "database",
            "storage" => "storage",
            "auth" => "authentication",
            "email" => "email",
            "acl" => "authorization",
            _ => section,
        };
        if !services.iter().any(|known| known == service) {
            services.push(service.to_string());
        }
    }
    Value::Array(services.into_iter().map(Value::str).collect())
}

/// What the change was, in words.
fn summary_of(changes: &[Value]) -> String {
    let mut sections: Vec<String> = Vec::new();
    for change in changes {
        let Some(path) = change.get("path").and_then(|v| v.as_str()) else {
            continue;
        };
        let Some(section) = path.split('.').nth(1) else {
            continue;
        };
        if !section.is_empty() && !sections.iter().any(|known| known == section) {
            sections.push(section.to_string());
        }
    }
    match sections.len() {
        0 => "no change".to_string(),
        1 => format!("the {} changed", sections[0]),
        _ => format!("the {} changed", sections.join(" and the ")),
    }
}

/// A checksum of a configuration.
///
/// The manifest's own checksum, so a revision can be compared with
/// another without reading either of them.
fn checksum_of(config: &Value) -> String {
    let text = mosql::to_json(config);
    let digest = crate::crypto::sha256(text.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// Check a configuration without applying it.
///
/// Nothing is saved: the document is put together the way it would be,
/// checked, and the problems are reported — each with the path it is
/// about, so a form can point at the field.
fn validate_config(api: &Api, req: &Request, app: &str) -> Result<Response, ApiError> {
    let body = req.json()?;
    let doc = document_with(api, app)?;
    let doc = with_config(doc, &body);
    // The same checks the apply would make, so that a configuration
    // this route calls valid is one the platform will take.
    match AppDoc::from_value_with_secrets(&doc, api.secrets()) {
        Ok(parsed) => match parsed.validate() {
            Ok(()) => {
                let mut out = Object::new();
                out.set("valid", Value::Bool(true));
                out.set("issues", Value::Array(Vec::new()));
                Ok(json(200, &Value::Object(out)))
            }
            Err(e) => Ok(json(422, &e.to_wire())),
        },
        Err(e) => Ok(json(422, &e.to_wire())),
    }
}

/// The application's document, with its secrets.
///
/// The platform's own copy: the secrets are in it, and a configuration
/// that is written back must not lose them.
fn document_with(api: &Api, app: &str) -> Result<Value, ApiError> {
    let record = api
        .service()
        .find_with_secrets(app)
        .map_err(|e| platform_error("platform", e))?
        .ok_or_else(|| ApiError::not_found("NOT_FOUND", "no such app"))?;
    record
        .get("doc")
        .cloned()
        .ok_or_else(|| ApiError::internal("the app has no document"))
}

/// The document with the configuration laid over the one it has.
///
/// The body is the configuration itself, unless it is a whole document
/// — a body that carries an `app` or a `config` of its own is one.
/// Either way it is laid over the application's own configuration
/// rather than put in its place, so the parts the caller does not name
/// — the rules, the providers, the secrets — are still there.
fn with_config(doc: Value, body: &Value) -> Value {
    let config = match body.get("config") {
        Some(config) => config.clone(),
        None => body.clone(),
    };
    let current = doc.get("config").cloned().unwrap_or(Value::Null);
    // The document is read, not checked: the check refuses a document
    // that carries a secret and does not say so, and the promise is
    // kept below, once the configuration is settled.
    let secrets = match AppDoc::read_value(&doc) {
        Ok(parsed) => {
            let redacted = parsed.redacted_value();
            let redacted_config = redacted.get("config").cloned().unwrap_or(Value::Null);
            HeldSecrets::of(&parsed, &current, &redacted_config)
        }
        // A document that cannot be read has no secrets to keep, and
        // the validation that follows says why it cannot be read.
        Err(_) => HeldSecrets::empty(),
    };
    let merged = effective_config(&current, &config, &secrets);
    match doc {
        Value::Object(mut o) => {
            o.set("config", merged);
            keep_the_promise(&mut o);
            Value::Object(o)
        }
        other => other,
    }
}

/// The promise the document makes about its own secrets.
///
/// A document that carries a secret says so: the platform keeps its own
/// promises, and a document that says it carries none while it carries
/// one is refused. This is where a secret is put in, so the promise is
/// kept here — the document the platform holds is not a file somebody
/// shares, and the platform knows what it is holding.
fn keep_the_promise(doc: &mut Object) {
    let carries = AppDoc::read_value(&Value::Object(doc.clone()))
        .map(|parsed| !parsed.secret_paths().is_empty())
        .unwrap_or(false);
    if !carries {
        return;
    }
    let mut meta = doc
        .get("meta")
        .and_then(|meta| meta.as_object())
        .cloned()
        .unwrap_or_default();
    meta.set("includesSecrets", Value::Bool(true));
    doc.set("meta", Value::Object(meta));
}

/// The secrets the platform holds for an application.
///
/// Each one is a path from the configuration's root, the value the
/// platform holds there, and the value the world sees there. The world
/// sees a secret taken out — and a URL with its password taken out —
/// so a caller that sends back what it was shown is saying "I do not
/// know this", and the platform's own copy stays.
struct HeldSecrets {
    entries: Vec<HeldSecret>,
}

/// One secret the platform holds.
struct HeldSecret {
    /// The path from the configuration's root: `database.token`.
    path: String,
    /// The value the platform holds there.
    held: Value,
    /// The value the world sees there, if the world sees one.
    shown: Option<Value>,
}

impl HeldSecrets {
    /// The secrets a document holds, with what is shown of each.
    fn of(doc: &AppDoc, current: &Value, redacted: &Value) -> Self {
        let mut entries = Vec::new();
        for path in doc.secret_paths() {
            let Some(relative) = path.strip_prefix("config.") else {
                continue;
            };
            let parts: Vec<&str> = relative.split('.').collect();
            let Some(held) = get_at(current, &parts) else {
                continue;
            };
            entries.push(HeldSecret {
                path: relative.to_string(),
                held: held.clone(),
                shown: get_at(redacted, &parts).cloned(),
            });
        }
        Self { entries }
    }

    /// Nothing is held.
    fn empty() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

/// The configuration the caller asks for, laid over the one that is
/// there now.
///
/// The sections the caller names are theirs; the ones they do not name
/// stay as they are. Within a section they name, the secrets the
/// platform holds stay too — unless the caller sends a value of their
/// own, which is then the new one.
fn effective_config(current: &Value, wanted: &Value, secrets: &HeldSecrets) -> Value {
    let (Some(old), Some(new)) = (current.as_object(), wanted.as_object()) else {
        return wanted.clone();
    };
    let mut out = Object::new();
    for (key, value) in old.iter() {
        if new.get(key).is_none() {
            out.set(key.clone(), value.clone());
        }
    }
    for (key, value) in new.iter() {
        out.set(key.clone(), value.clone());
    }
    let mut merged = Value::Object(out);

    // The secrets. A caller that was shown a secret cannot send it
    // back, and one that sends back what it was shown is saying "I do
    // not know this" — so the platform's own copy stays.
    for secret in &secrets.entries {
        let parts: Vec<&str> = secret.path.split('.').collect();
        // A secret is inside a section: it is not one.
        if parts.len() < 2 {
            continue;
        }
        let Some(section) = parts.first() else {
            continue;
        };
        // A section the caller did not name is not at stake: it is
        // still the one the platform has.
        if new.get(section).is_none() {
            continue;
        }
        // The place the secret is in must still be there: a provider
        // the caller has taken away takes its secret with it.
        let Some(parents) = parts.get(..parts.len().saturating_sub(1)) else {
            continue;
        };
        let Some(place) = get_at(&merged, parents) else {
            continue;
        };
        if place.as_object().is_none() {
            continue;
        }
        let keep = match get_at(&merged, &parts) {
            None => true,
            Some(given) => match &secret.shown {
                Some(shown) => shown == given,
                None => false,
            },
        };
        if !keep {
            continue;
        }
        if let Value::Object(object) = &mut merged {
            set_in(object, &parts, secret.held.clone());
        }
    }
    merged
}

/// The value at a path, if it is there.
fn get_at<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = root;
    for part in path {
        current = current.as_object()?.get(part)?;
    }
    Some(current)
}

/// Put a value at a path inside an object.
///
/// The place must be there: nothing is created, so a path that is not
/// there is simply not taken.
fn set_in(object: &mut Object, path: &[&str], value: Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let Some(first) = parents.first() else {
        object.set(last.to_string(), value);
        return;
    };
    let Some(slot) = object.get_mut(first) else {
        return;
    };
    let Value::Object(inner) = slot else {
        return;
    };
    set_in(inner, &path[1..], value);
}
