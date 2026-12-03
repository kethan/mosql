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
                    replace_config(api, req, &app)
                }
                _ => Err(method_not_allowed("GET, PUT")),
            }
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

/// Replace the application's configuration.
///
/// The document the platform holds is the one that is changed: the new
/// configuration is put into it, the whole document is checked, and it
/// is saved. A secret the caller did not send is kept — the platform's
/// own copy is in the document it already has, and the caller never
/// sees it.
fn replace_config(api: &Api, req: &Request, app: &str) -> Result<Response, ApiError> {
    let body = req.json()?;
    let doc = document_with(api, app)?;
    let doc = with_config(doc, &body);
    let parsed = AppDoc::from_value(&doc).map_err(|e| {
        ApiError::new(
            422,
            "INVALID_DOCUMENT",
            format!("the document is not valid: {e}"),
        )
    })?;
    let record = api
        .service()
        .update(app, parsed)
        .map_err(|e| platform_error("platform", e))?;
    Ok(json(200, &record))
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
    match AppDoc::from_value(&doc) {
        Ok(_) => {
            let mut out = Object::new();
            out.set("valid", Value::Bool(true));
            out.set("issues", Value::Array(Vec::new()));
            Ok(json(200, &Value::Object(out)))
        }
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

/// The document with a configuration put into it.
///
/// The body is the configuration itself, unless it is a whole document
/// — a body that carries an `app` or a `config` of its own is one.
fn with_config(doc: Value, body: &Value) -> Value {
    let config = match body.get("config") {
        Some(config) => config.clone(),
        None => body.clone(),
    };
    match doc {
        Value::Object(mut o) => {
            o.set("config", config);
            Value::Object(o)
        }
        other => other,
    }
}
