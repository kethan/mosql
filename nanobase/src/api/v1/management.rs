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
use crate::config::{ConfigError, DatabaseConfig, Issue, StorageConfig};
use crate::platform::{ConfigCheck, ConfigPlan, ConfigPlanDraft, ConfigRevision, RevisionDraft};
use crate::webhooks::Delivery;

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
        // The webhooks: where the news goes, and what happened when it
        // was carried there.
        ["webhooks"] => {
            let (app, principal) = selected(api, req)?;
            match req.method.as_str() {
                "GET" => {
                    principal.require(apikey::SCOPE_APPS_READ, "read the webhooks")?;
                    Ok(json(200, &webhooks_of(api, &app)?))
                }
                "PUT" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "change the webhooks")?;
                    apply_webhooks(api, req, &app, &principal)
                }
                _ => Err(method_not_allowed("GET, PUT")),
            }
        }
        // The endpoint that is added. The ones that are there stay
        // where they are: a caller that adds one does not thereby
        // change the others.
        ["webhooks", "endpoints"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "change the webhooks")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            add_webhook_endpoint(api, req, &app, &principal)
        }
        // What was delivered, and what the receiver said.
        ["webhooks", "deliveries"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_READ, "read the webhook deliveries")?;
            Ok(json(200, &deliveries_of(api, &app)))
        }
        // The try: does the endpoint answer?
        ["webhooks", "test"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "send a test webhook")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            test_webhooks(api, &app)
        }
        ["config", "plan"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "change the configuration")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            plan_config(api, req, &app)
        }
        // The check: whether the configuration is valid, and whether the
        // services it touches answer. Two questions, two answers.
        ["config", "check"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "change the configuration")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            check_config(api, req, &app)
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
        // The change plan that is kept: a proposal written down, so
        // that it can be looked at, argued about, and applied later.
        ["config-plans"] => {
            let (app, principal) = selected(api, req)?;
            match req.method.as_str() {
                "GET" => {
                    principal.require(apikey::SCOPE_APPS_READ, "read the configuration")?;
                    Ok(json(200, &plans_value(api, &app)?))
                }
                "POST" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "change the configuration")?;
                    create_plan(api, req, &app, &principal)
                }
                _ => Err(method_not_allowed("GET, POST")),
            }
        }
        ["config-plans", id] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_READ, "read the configuration")?;
            if req.method != "GET" {
                return Err(method_not_allowed("GET"));
            }
            Ok(json(200, &plan_value(api, &app, id)?))
        }
        // The apply of a plan: the change the plan holds, made and
        // recorded, and the plan itself said to have been applied.
        ["config-plans", id, "apply"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_APPS_WRITE, "change the configuration")?;
            if req.method != "POST" {
                return Err(method_not_allowed("POST"));
            }
            apply_plan(api, &app, id, &principal)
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
        ["users"] => {
            let (app, principal) = selected(api, req)?;
            match req.method.as_str() {
                "GET" => {
                    principal.require(apikey::SCOPE_ADMIN, "manage the app's users")?;
                    list_users(api, &app)
                }
                "POST" => {
                    principal.require(apikey::SCOPE_ADMIN, "manage the app's users")?;
                    create_user(api, req, &app)
                }
                _ => Err(method_not_allowed("GET, POST")),
            }
        }
        ["users", id] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_ADMIN, "manage the app's users")?;
            match req.method.as_str() {
                "GET" => show_user(api, &app, id),
                "PATCH" => patch_user(api, req, &app, id),
                "DELETE" => remove_user(api, &app, id),
                _ => Err(method_not_allowed("GET, PATCH, DELETE")),
            }
        }
        ["collections"] => {
            let (app, principal) = selected(api, req)?;
            match req.method.as_str() {
                "GET" => {
                    principal.require(apikey::SCOPE_ROWS_READ, "read the collections")?;
                    let names: Vec<Value> = schema_of(api, &app)?
                        .iter()
                        .map(|(name, _)| Value::str(name))
                        .collect();
                    let mut body = Object::new();
                    body.set("collections", Value::Array(names));
                    Ok(json(200, &Value::Object(body)))
                }
                "POST" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "change the collections")?;
                    create_collection(api, req, &app, &principal)
                }
                _ => Err(method_not_allowed("GET, POST")),
            }
        }
        ["collections", name] => {
            let (app, principal) = selected(api, req)?;
            match req.method.as_str() {
                "GET" => {
                    principal.require(apikey::SCOPE_ROWS_READ, "read the collections")?;
                    let schema = schema_of(api, &app)?;
                    let Some((_, definition)) = schema.iter().find(|(n, _)| n.as_str() == *name)
                    else {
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
                "PUT" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "change the collections")?;
                    replace_collection(api, req, &app, &principal, name)
                }
                "PATCH" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "change the collections")?;
                    patch_collection(api, req, &app, &principal, name)
                }
                "DELETE" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "change the collections")?;
                    remove_collection(api, req, &app, &principal, name)
                }
                _ => Err(method_not_allowed("GET, PUT, PATCH, DELETE")),
            }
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
        // The application's publishable keys: the ones a browser may
        // hold. They are in the clear, so the answer shows them again.
        ["publishable-keys"] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_ADMIN, "manage publishable keys")?;
            match req.method.as_str() {
                "GET" => list_publishable_keys(api, &app),
                "POST" => create_publishable_key(api, req, &app),
                _ => Err(method_not_allowed("GET, POST")),
            }
        }
        ["publishable-keys", id] => {
            let (app, principal) = selected(api, req)?;
            principal.require(apikey::SCOPE_ADMIN, "manage publishable keys")?;
            match req.method.as_str() {
                "GET" => show_publishable_key(api, &app, id),
                "PATCH" => patch_publishable_key(api, req, &app, id),
                "DELETE" => remove_publishable_key(api, &app, id),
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

/// The application's own people.
///
/// They live in the application's own database, in a collection that is
/// the platform's own business, and the list is the list the owner
/// sees: an address, a role, and whether the address is verified. The
/// password is a hash and it is not in the answer.
fn list_users(api: &Api, app: &str) -> Result<Response, ApiError> {
    let users = api.service().list_app_users(app).map_err(db_error)?;
    let mut body = Object::new();
    body.set("items", Value::Array(users.clone()));
    body.set("total", Value::Int(users.len() as i64));
    Ok(json(200, &Value::Object(body)))
}

/// Make a person for the application.
///
/// The owner may make one whether the application takes sign-ups or
/// not: a sign-up is an invitation, and the owner may invite.
fn create_user(api: &Api, req: &Request, app: &str) -> Result<Response, ApiError> {
    let body = req.json()?;
    let email = body
        .get("email")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|email| !email.is_empty())
        .ok_or_else(|| ApiError::invalid_request("email is required"))?
        .to_string();
    let password = body
        .get("password")
        .and_then(|v| v.as_str())
        .ok_or_else(|| ApiError::invalid_request("password is required"))?
        .to_string();
    let email = crate::platform::check_email(&email)
        .map_err(|e| ApiError::new(422, "INVALID_EMAIL", e.to_string()))?;
    crate::platform::check_password(&password)
        .map_err(|e| ApiError::new(422, "INVALID_PASSWORD", e.to_string()))?;
    if api
        .service
        .find_app_user(app, &email)
        .map_err(|e| ApiError::internal(format!("the identities cannot be read: {e}")))?
        .is_some()
    {
        return Err(ApiError::new(
            409,
            "EMAIL_TAKEN",
            "there is already a user with that address",
        ));
    }
    let user = api
        .service()
        .create_app_user(app, &email, &password)
        .map_err(user_error)?;
    Ok(json(201, &user.to_public_value()))
}

/// One of the application's own people.
fn show_user(api: &Api, app: &str, id: &str) -> Result<Response, ApiError> {
    let user = api
        .service()
        .find_app_user_by_id(app, id)
        .map_err(|e| ApiError::internal(format!("the identities cannot be read: {e}")))?
        .ok_or_else(|| ApiError::not_found("NOT_FOUND", "no such user"))?;
    Ok(json(200, &user.to_public_value()))
}

/// Change one of the application's own people: their address, their
/// password, their role, or whether their address is verified.
fn patch_user(api: &Api, req: &Request, app: &str, id: &str) -> Result<Response, ApiError> {
    let body = req.json()?;
    let user = api
        .service()
        .update_app_user(app, id, &body)
        .map_err(user_error)?;
    Ok(json(200, &user))
}

/// Remove one of the application's own people.
///
/// The token they were holding stops working at once: the token says
/// who the user is and the row says whether they still are.
fn remove_user(api: &Api, app: &str, id: &str) -> Result<Response, ApiError> {
    let user = api.service().remove_app_user(app, id).map_err(user_error)?;
    Ok(json(200, &user))
}

/// What went wrong with one of the application's own people.
///
/// A person who is not there is a 404, an address that is taken is a
/// 409, and an address or a password that breaks a rule is a 422. The
/// caller can do something about each of them, and a 500 would tell
/// them nothing at all.
fn user_error(e: uflite::error::Error) -> ApiError {
    match e {
        uflite::error::Error::NotFound(message) => ApiError::not_found("NOT_FOUND", message),
        uflite::error::Error::Conflict(message) => ApiError::new(409, "CONFLICT", message),
        uflite::error::Error::BadRequest(message) => {
            ApiError::bad_request("INVALID_REQUEST", message)
        }
        uflite::error::Error::Unprocessable(message) => {
            ApiError::new(422, "INVALID_DOCUMENT", message)
        }
        other => ApiError::internal(other.to_string()),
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
///
/// This is the cached one: the service holds the configuration of
/// each application, keyed by the revision it was read at, and the
/// platform is read again when the cache does not hold it.
fn config_of(api: &Api, app: &str) -> Result<Value, ApiError> {
    api.service()
        .config_for(app)
        .map(|entry| entry.config)
        .map_err(|e| platform_error("platform", e))
}

/// The application's webhooks, as the world sees them.
///
/// The secret is not in it: what is in it is whether there is one. The
/// endpoints are the configuration's own, and the events that may be
/// carried are named so that a client does not have to know them.
fn webhooks_of(api: &Api, app: &str) -> Result<Value, ApiError> {
    let app_webhooks = api
        .service()
        .webhooks_for(app)
        .map_err(|e| platform_error("platform", e))?;
    let config = &app_webhooks.config;
    let mut body = Object::new();
    body.set("app", Value::str(app_webhooks.name.clone()));
    body.set("enabled", Value::Bool(config.enabled));
    body.set(
        "events",
        Value::Array(
            config
                .events
                .iter()
                .map(|event| Value::str(event.clone()))
                .collect(),
        ),
    );
    body.set(
        "availableEvents",
        Value::Array(
            crate::webhooks::EVENTS
                .iter()
                .map(|event| Value::str(*event))
                .collect(),
        ),
    );
    let endpoints = config
        .endpoints
        .iter()
        .map(|endpoint| {
            let mut o = Object::new();
            o.set("id", Value::str(endpoint.id.clone()));
            o.set("url", Value::str(endpoint.url.clone()));
            o.set(
                "events",
                Value::Array(
                    endpoint
                        .events
                        .iter()
                        .map(|event| Value::str(event.clone()))
                        .collect(),
                ),
            );
            o.set("signature", Value::str(endpoint.signature.name()));
            o.set(
                "signatureHeader",
                Value::str(endpoint.signature_header.clone()),
            );
            o.set("hasSecret", Value::Bool(!endpoint.secret.is_empty()));
            o.set("auth", endpoint.auth.to_value());
            Value::Object(o)
        })
        .collect();
    body.set("endpoints", Value::Array(endpoints));
    Ok(Value::Object(body))
}

/// The webhook configuration an application is given.
///
/// The block is laid over the one the application has, and the rest of
/// the configuration is left alone: a caller that changes where the
/// news goes does not thereby change the rules.
fn apply_webhooks(
    api: &Api,
    req: &Request,
    app: &str,
    principal: &Principal,
) -> Result<Response, ApiError> {
    let body = req.json()?;
    let webhooks = match body.get("webhooks") {
        Some(webhooks) => webhooks.clone(),
        None => body.clone(),
    };
    save_webhooks(api, app, principal, webhooks)
}

/// An endpoint, added to the ones that are there.
///
/// The endpoints the application has are not touched, and neither are
/// the secrets the platform holds for them: a caller that adds one
/// endpoint does not thereby change the others. An endpoint with the
/// name of one that is there is that endpoint, changed — a name is
/// how an endpoint is told from another, and two endpoints with one
/// name are one endpoint.
///
/// The body is the endpoint, and it may say whether the webhooks are
/// on:
/// `{"endpoint": { … }, "enabled": true}`. What it does not say is
/// left as it was.
fn add_webhook_endpoint(
    api: &Api,
    req: &Request,
    app: &str,
    principal: &Principal,
) -> Result<Response, ApiError> {
    let body = req.json()?;
    let endpoint = match body.get("endpoint") {
        Some(endpoint) => endpoint.clone(),
        None => body.clone(),
    };
    let doc = document_with(api, app)?;
    let current = doc.get("config").cloned().unwrap_or(Value::Null);
    let mut webhooks = match current.get("webhooks").and_then(|v| v.as_object()) {
        Some(object) => object.clone(),
        None => Object::new(),
    };
    let mut endpoints = webhooks
        .get("endpoints")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();
    // Whether the webhooks are on is the caller's to say: an endpoint
    // that is added to an application whose webhooks are turned off
    // waits for them to be turned on, and the configuration says so.
    if let Some(enabled) = body.get("enabled").and_then(|v| v.as_bool()) {
        webhooks.set("enabled", Value::Bool(enabled));
    }
    let name = endpoint
        .get("id")
        .and_then(|v| v.as_str())
        .map(str::to_string);
    match name.as_deref().and_then(|name| {
        endpoints
            .iter()
            .position(|other| other.get("id").and_then(|v| v.as_str()) == Some(name))
    }) {
        Some(at) => endpoints[at] = endpoint,
        None => endpoints.push(endpoint),
    }
    webhooks.set("endpoints", Value::Array(endpoints));
    save_webhooks(api, app, principal, Value::Object(webhooks))
}

/// The webhook configuration, saved.
///
/// The block is laid over the one the application has, and the rest of
/// the configuration is left alone: a caller that changes where the
/// news goes does not thereby change the rules.
fn save_webhooks(
    api: &Api,
    app: &str,
    principal: &Principal,
    webhooks: Value,
) -> Result<Response, ApiError> {
    let before = config_of(api, app)?;
    let doc = document_with(api, app)?;
    let current = doc.get("config").cloned().unwrap_or(Value::Null);
    let mut config = match current.as_object() {
        Some(object) => object.clone(),
        None => Object::new(),
    };
    config.set("webhooks", webhooks);
    let doc = with_config(doc, &Value::Object(config));
    let parsed =
        AppDoc::from_value_with_secrets(&doc, api.secrets()).map_err(|e| invalid_document(&e))?;
    let (after, schema) = redacted_state_of(&parsed);
    let changes = changes_between(&before, &after);
    let checksum = crate::config::state_checksum_of(&after, schema.as_ref());
    let draft = RevisionDraft {
        author: author_of(principal),
        summary: summary_of(&changes),
        status: "applied".to_string(),
        config: after,
        schema,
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
    out.set("webhooks", webhooks_of(api, app)?);
    Ok(json(200, &Value::Object(out)))
}

/// What was delivered to an application, and what the receiver said.
fn deliveries_of(api: &Api, app: &str) -> Value {
    // The deliveries name the application by its name, and the header
    // may name it by its id: the two are put together here.
    let name = api
        .service()
        .webhooks_for(app)
        .map(|app| app.name)
        .unwrap_or_else(|_| app.to_string());
    let items = match api.webhooks() {
        Some(dispatcher) => dispatcher
            .log()
            .list_for(&name)
            .iter()
            .map(Delivery::to_value)
            .collect(),
        None => Vec::new(),
    };
    let mut body = Object::new();
    body.set("items", Value::Array(items.clone()));
    body.set("total", Value::Int(items.len() as i64));
    Value::Object(body)
}

/// The try: does the endpoint answer?
fn test_webhooks(api: &Api, app: &str) -> Result<Response, ApiError> {
    let Some(dispatcher) = api.webhooks() else {
        return Err(ApiError::internal(
            "this platform has no way to reach a webhook",
        ));
    };
    let deliveries = dispatcher.test(app, crate::platform::now_secs());
    let mut body = Object::new();
    body.set(
        "items",
        Value::Array(deliveries.iter().map(Delivery::to_value).collect()),
    );
    body.set("total", Value::Int(deliveries.len() as i64));
    Ok(json(200, &Value::Object(body)))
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
    let parsed =
        AppDoc::from_value_with_secrets(&doc, api.secrets()).map_err(|e| invalid_document(&e))?;
    let (after, schema) = redacted_state_of(&parsed);
    let changes = changes_between(&before, &after);
    let checksum = crate::config::state_checksum_of(&after, schema.as_ref());
    let draft = RevisionDraft {
        author: author_of(principal),
        summary: summary_of(&changes),
        status: "applied".to_string(),
        config: after,
        schema,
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

/// The application's publishable keys.
///
/// A publishable key is in the clear — that is what makes it
/// publishable — so the list shows the value of every one of them: a
/// key that could not be read could not be put in a front end.
fn list_publishable_keys(api: &Api, app: &str) -> Result<Response, ApiError> {
    let items = api.service().list_publishable_keys(app).map_err(db_error)?;
    let mut body = Object::new();
    body.set("items", Value::Array(items.clone()));
    body.set("total", Value::Int(items.len() as i64));
    Ok(json(200, &Value::Object(body)))
}

/// Make a publishable key.
///
/// The value is in the answer, and in every answer after it: the key is
/// not a secret, so there is no second chance that it would have to
/// be shown once.
fn create_publishable_key(api: &Api, req: &Request, app: &str) -> Result<Response, ApiError> {
    let body = req.json()?;
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| ApiError::invalid_request("a name is required"))?
        .to_string();
    let expires_at = match body.get("expiresAt") {
        Some(Value::Int(seconds)) => Some(*seconds),
        Some(Value::Str(text)) => match text.trim().parse::<i64>() {
            Ok(seconds) => Some(seconds),
            Err(_) => {
                return Err(ApiError::invalid_request(
                    "expiresAt must be a number of seconds since the epoch",
                ))
            }
        },
        _ => None,
    };
    let record = api
        .service()
        .create_publishable_key(app, name, expires_at)
        .map_err(db_error)?;
    Ok(json(201, &record))
}

/// One of the application's publishable keys.
fn show_publishable_key(api: &Api, app: &str, id: &str) -> Result<Response, ApiError> {
    let key = api
        .service()
        .find_publishable_key(app, id)
        .map_err(db_error)?;
    Ok(json(200, &key.to_value()))
}

/// Change a publishable key: its name, its expiry, or whether it is
/// revoked.
fn patch_publishable_key(
    api: &Api,
    req: &Request,
    app: &str,
    id: &str,
) -> Result<Response, ApiError> {
    let body = req.json()?;
    let updated = api
        .service()
        .patch_publishable_key(app, id, &body)
        .map_err(db_error)?;
    Ok(json(200, &updated))
}

/// Remove a publishable key.
///
/// The key is gone at once, and a front end that still holds it is
/// refused from that moment: a publishable key is in the clear, so
/// there is nothing else to change.
fn remove_publishable_key(api: &Api, app: &str, id: &str) -> Result<Response, ApiError> {
    let removed = api
        .service()
        .remove_publishable_key(app, id)
        .map_err(db_error)?;
    Ok(json(200, &removed))
}

/// The collection editor: a collection the application declares.
///
/// The editor changes the application's document, and the document's own
/// rules decide whether the change is any good: a name the platform
/// keeps, a column that is a field the platform writes, a type that is
/// not a type — each is refused by the same check that refuses them in
/// a file, and the refusal names the field.
///
/// The change is recorded as a revision, the way a change to the
/// configuration is.
fn create_collection(
    api: &Api,
    req: &Request,
    app: &str,
    principal: &Principal,
) -> Result<Response, ApiError> {
    let body = req.json()?;
    let name = body
        .get("name")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .ok_or_else(|| ApiError::invalid_request("name is required"))?
        .to_string();
    let columns = body.get("columns").cloned().unwrap_or(Value::Null);
    let before = schema_value(api, app)?;
    if before.get(&name).is_some() {
        return Err(ApiError::new(
            409,
            "COLLECTION_EXISTS",
            format!("there is already a collection called {name:?}"),
        ));
    }
    let mut schema = before.clone();
    let mut entry = Object::new();
    entry.set("columns", columns);
    schema.set(name.clone(), Value::Object(entry));
    apply_schema(
        api,
        app,
        principal,
        &before,
        &schema,
        &format!("added the collection {name}"),
    )
}

/// The collection editor: the columns of a collection, replaced.
fn replace_collection(
    api: &Api,
    req: &Request,
    app: &str,
    principal: &Principal,
    name: &str,
) -> Result<Response, ApiError> {
    let body = req.json()?;
    let columns = body.get("columns").cloned().unwrap_or(Value::Null);
    let before = schema_value(api, app)?;
    if before.get(name).is_none() {
        return Err(ApiError::not_found("NOT_FOUND", "no such collection"));
    }
    let mut schema = before.clone();
    let mut entry = Object::new();
    entry.set("columns", columns);
    schema.set(name.to_string(), Value::Object(entry));
    apply_schema(
        api,
        app,
        principal,
        &before,
        &schema,
        &format!("changed the columns of {name}"),
    )
}

/// The collection editor: some of a collection's columns, changed.
///
/// The columns the caller names change; the ones they do not name stay —
/// the same rule the configuration apply follows.
fn patch_collection(
    api: &Api,
    req: &Request,
    app: &str,
    principal: &Principal,
    name: &str,
) -> Result<Response, ApiError> {
    let body = req.json()?;
    let columns = body.get("columns").cloned().unwrap_or(Value::Null);
    let before = schema_value(api, app)?;
    let Some(existing) = before.get(name).cloned() else {
        return Err(ApiError::not_found("NOT_FOUND", "no such collection"));
    };
    let mut merged = match existing.get("columns").and_then(|c| c.as_object()) {
        Some(object) => object.clone(),
        None => Object::new(),
    };
    if let Some(given) = columns.as_object() {
        for (column, definition) in given.iter() {
            merged.set(column.clone(), definition.clone());
        }
    }
    let mut entry = Object::new();
    entry.set("columns", Value::Object(merged));
    let mut schema = before.clone();
    schema.set(name.to_string(), Value::Object(entry));
    apply_schema(
        api,
        app,
        principal,
        &before,
        &schema,
        &format!("changed the columns of {name}"),
    )
}

/// The collection editor: a collection, removed.
///
/// The rows go with it: a collection that is not declared and rows that
/// are still there is a state nobody asked for. The removal says how
/// many rows went, so it does not happen by accident.
///
/// The document is read and checked first: a change that does not pass
/// takes nothing away.
///
/// **The order is the safe one.** The declaration goes first and the
/// rows go after it, and not the other way round: a store that refuses
/// the write then leaves the rows where they were, where a removal
/// that goes the other way round would have taken them away and left
/// the collection behind. A removal whose rows cannot go puts the
/// declaration back, so the application is as it was — and the answer
/// says what happened rather than leaving a half-made state to be
/// found later.
fn remove_collection(
    api: &Api,
    req: &Request,
    app: &str,
    principal: &Principal,
    name: &str,
) -> Result<Response, ApiError> {
    let body = req.json().unwrap_or(Value::Null);
    let confirm = body
        .get("confirm")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .unwrap_or_default();
    if confirm != name {
        return Err(ApiError::invalid_request(format!(
            "say what you are removing: {{\"confirm\": {name:?}}}"
        )));
    }
    let before = schema_value(api, app)?;
    let mut schema = before.clone();
    if schema.remove(name).is_none() {
        return Err(ApiError::not_found("NOT_FOUND", "no such collection"));
    }
    // The document is checked before anything is taken away: a change
    // that does not pass takes nothing.
    let parsed = document_with_schema(api, app, &schema)?;
    let mut out = apply_parsed_schema(
        api,
        app,
        principal,
        parsed,
        &before,
        &schema,
        &format!("removed the collection {name}"),
    )?;
    let removed = match api
        .service()
        .remove_rows(app, name, &Value::Object(Object::new()))
    {
        Ok(removed) => removed,
        Err(e) => {
            // The rows could not go. The collection is put back, so the
            // application is as it was: a collection that is declared
            // and empty is a state somebody asked for, and a
            // collection that is not declared and full is not.
            let put_back = match document_with_schema(api, app, &before) {
                Ok(parsed) => apply_parsed_schema(
                    api,
                    app,
                    principal,
                    parsed,
                    &schema,
                    &before,
                    &format!("put the collection {name} back: its rows could not be removed"),
                )
                .is_ok(),
                Err(_) => false,
            };
            let detail = e.to_string();
            let mut error = db_error(e);
            error.message = if put_back {
                format!(
                    "the rows of {name} could not be removed, so the collection was put back: {detail}"
                )
            } else {
                format!(
                    "the rows of {name} could not be removed, and the collection could not be put back: {detail}"
                )
            };
            return Err(error);
        }
    };
    out.set("removed", Value::Bool(true));
    out.set("name", Value::str(name));
    out.set("rows", Value::Int(removed as i64));
    Ok(json(200, &Value::Object(out)))
}

/// The application's schema, as the document holds it.
fn schema_value(api: &Api, app: &str) -> Result<Object, ApiError> {
    let doc = document_with(api, app)?;
    let schema = doc.get("schema").cloned().unwrap_or(Value::Null);
    match schema {
        Value::Object(object) => Ok(object),
        _ => Ok(Object::new()),
    }
}

/// The document with a new schema in it, read and checked.
///
/// The document's own rules decide whether the change is any good, and
/// the refusal says which rule and names the field.
fn document_with_schema(api: &Api, app: &str, schema: &Object) -> Result<AppDoc, ApiError> {
    let doc = document_with(api, app)?;
    let mut doc = match doc {
        Value::Object(object) => object,
        _ => Object::new(),
    };
    doc.set("schema", Value::Object(schema.clone()));
    let value = Value::Object(doc);
    AppDoc::from_value_with_secrets(&value, api.secrets()).map_err(|e| invalid_document(&e))
}

/// The refusal of a document that does not pass.
///
/// The fields that are wrong, path by path: the refusal names the
/// field, so the person who wrote it does not have to guess which one.
fn invalid_document(e: &ConfigError) -> ApiError {
    let errors = e.to_wire().get("errors").cloned().unwrap_or(Value::Null);
    ApiError::with_errors(
        422,
        "INVALID_DOCUMENT",
        format!("the document is not valid: {e}"),
        errors,
    )
}

/// The apply of a new schema, recorded as a revision.
///
/// The configuration is not touched: the schema is the application's
/// own, and the revision says what changed.
fn apply_schema(
    api: &Api,
    app: &str,
    principal: &Principal,
    before: &Object,
    after: &Object,
    summary: &str,
) -> Result<Response, ApiError> {
    let parsed = document_with_schema(api, app, after)?;
    let out = apply_parsed_schema(api, app, principal, parsed, before, after, summary)?;
    Ok(json(200, &Value::Object(out)))
}

/// The apply of a schema that has been read and checked.
///
/// The revision records the change, the way a change to the configuration
/// is recorded, and the answer says what changed in the schema itself:
/// which collection, and which column of it.
fn apply_parsed_schema(
    api: &Api,
    app: &str,
    principal: &Principal,
    parsed: AppDoc,
    before: &Object,
    after: &Object,
    summary: &str,
) -> Result<Object, ApiError> {
    let mut changes = Vec::new();
    diff_values(
        &Value::Object(before.clone()),
        &Value::Object(after.clone()),
        "schema",
        &mut changes,
    );
    // The revision says what the collections became, and the checksum
    // covers them: a revision that changed the schema and does not
    // carry it is a revision that cannot be read.
    let (config, schema) = redacted_state_of(&parsed);
    let checksum = crate::config::state_checksum_of(&config, schema.as_ref());
    let draft = RevisionDraft {
        author: author_of(principal),
        summary: summary.to_string(),
        status: "applied".to_string(),
        config,
        schema,
        secrets: parsed.secret_paths(),
        version: parsed.meta.config_version.unwrap_or(1),
        checksum,
    };
    let (_, revision) = api
        .service()
        .apply_document(app, parsed, draft)
        .map_err(|e| platform_error("platform", e))?;
    let mut out = Object::new();
    out.set("revision", revision_summary_value(&revision));
    out.set("changes", Value::Array(changes));
    out.set("summary", Value::str(summary));
    Ok(out)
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
            out.set("services", services_value(&changes));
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

/// The check of a proposed configuration.
///
/// Two questions, and they are answered apart on purpose: **is the
/// configuration valid**, and **do the services it touches answer**. A
/// document that does not pass is refused, with the reason; a service
/// that did not answer is reported, because a configuration can be
/// perfectly valid and still point at a database that is not there.
///
/// Nothing is written down. The check is the answer to "will this
/// work?", asked before anybody commits to it.
fn check_config(api: &Api, req: &Request, app: &str) -> Result<Response, ApiError> {
    let body = req.json()?;
    let before = config_of(api, app)?;
    let doc = document_with(api, app)?;
    let doc = with_config(doc, &body);
    let parsed = match AppDoc::from_value_with_secrets(&doc, api.secrets()) {
        Ok(parsed) => parsed,
        Err(e) => {
            // The check of a configuration that does not pass is a
            // refusal, and it says why. There is nothing to connect to
            // yet, so nothing was checked.
            let mut body = match e.to_wire() {
                Value::Object(object) => object,
                _ => Object::new(),
            };
            body.set("valid", Value::Bool(false));
            body.set("changes", Value::Array(Vec::new()));
            body.set("services", Value::Array(Vec::new()));
            body.set("checks", Value::Array(Vec::new()));
            return Ok(json(422, &Value::Object(body)));
        }
    };
    let mut out = Object::new();
    out.set("valid", Value::Bool(true));
    out.set("issues", Value::Array(Vec::new()));
    let after = redacted_config_of(&parsed);
    let changes = changes_between(&before, &after);
    out.set("changes", Value::Array(changes.clone()));
    out.set("services", services_value(&changes));
    out.set("summary", Value::str(summary_of(&changes)));
    let checks = checks_of(api, app, &parsed, &services_of(&changes));
    out.set(
        "checks",
        Value::Array(checks.iter().map(ConfigCheck::to_value).collect()),
    );
    Ok(json(200, &Value::Object(out)))
}

/// Take the credentials out of every URL in a message.
///
/// A driver says what it was given, and what it was given may be a
/// password. The message is kept — it is the only thing anybody can
/// act on — and the password is not: the user name and the password
/// go, and the host stays.
fn scrub_credentials(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(index) = rest.find("://") {
        let (before, after) = rest.split_at(index);
        out.push_str(before);
        out.push_str("://");
        // The authority runs to the first thing that cannot be in one:
        // the path, the query, the end of the word, or the end of the
        // message.
        let authority = &after[3..];
        let end = authority
            .find(['/', '?', ' ', '\t', '\n', '\'', '"', ')', ',', ';'])
            .unwrap_or(authority.len());
        let (hostport, tail) = authority.split_at(end);
        match hostport.rsplit_once('@') {
            Some((_, host)) => out.push_str(host),
            None => out.push_str(hostport),
        }
        rest = tail;
    }
    out.push_str(rest);
    out
}

/// The connectivity check of a change.
///
/// What the platform can ask, it asks: the database and the storage.
/// A service it cannot ask is simply not in the answer — the platform
/// does not say "fine" about a service it never spoke to, and it does
/// not refuse a change because a service it cannot reach is quiet.
fn checks_of(api: &Api, app: &str, parsed: &AppDoc, services: &[String]) -> Vec<ConfigCheck> {
    let mut checks = Vec::new();
    // What the configuration holds that must not be shown: every
    // answer a service gives is scrubbed of it.
    let secrets = secret_values(parsed);
    if services
        .iter()
        .any(|service| service.as_str() == "database")
    {
        checks.push(check_database(api, app, &parsed.config.database, &secrets));
    }
    if services.iter().any(|service| service.as_str() == "storage") {
        checks.push(check_storage(api, app, &parsed.config.storage, &secrets));
    }
    checks
}

/// The secret values of a proposed configuration.
///
/// A service says what it was given, and what it was given may be a
/// secret. These are the values the platform holds, and they are taken
/// out of every answer before it is shown.
fn secret_values(parsed: &AppDoc) -> Vec<&str> {
    let mut out = Vec::new();
    if let Some(token) = parsed.config.database.token.as_deref() {
        out.push(token);
    }
    if let Some(s3) = &parsed.config.storage.s3 {
        if let Some(key) = s3.access_key.as_deref() {
            out.push(key);
        }
        if let Some(secret) = s3.secret_key.as_deref() {
            out.push(secret);
        }
    }
    out
}

/// Take the secret values out of a message.
///
/// The value goes; the message stays, because it is the only thing
/// anybody can act on. A value that is empty is nothing, and removing
/// it would take the message with it.
fn scrub_values(text: &str, values: &[&str]) -> String {
    let mut out = text.to_string();
    for value in values {
        if value.is_empty() {
            continue;
        }
        out = out.replace(value, "***");
    }
    out
}

/// Whether the database answers.
///
/// The host opens the database: the API does not know where an app's
/// files live, so it asks the host and reports what it was told. A
/// build with no way to open a database says so, rather than saying
/// the database is fine.
fn check_database(
    api: &Api,
    app: &str,
    database: &DatabaseConfig,
    secrets: &[&str],
) -> ConfigCheck {
    let Some(tester) = api.db_tester() else {
        return ConfigCheck {
            service: "database".to_string(),
            ok: None,
            detail: "this build cannot open a database, so it cannot say".to_string(),
        };
    };
    match tester(app, database) {
        Ok(collections) => {
            let count = collections.len();
            ConfigCheck {
                service: "database".to_string(),
                ok: Some(true),
                detail: format!("{count} collection{}", if count == 1 { "" } else { "s" }),
            }
        }
        Err(e) => ConfigCheck {
            service: "database".to_string(),
            ok: Some(false),
            // The driver says what it was given, and what it was given
            // may be a password. The message is kept; the password is
            // not.
            detail: scrub_credentials(&scrub_values(&e, secrets)),
        },
    }
}

/// Whether the storage answers.
///
/// The host opens the storage: the API does not know where an app's
/// files live, so it asks the host and reports what it was told. A
/// build with no way to open a storage says so, rather than saying
/// the storage is fine.
fn check_storage(api: &Api, app: &str, storage: &StorageConfig, secrets: &[&str]) -> ConfigCheck {
    let Some(tester) = api.storage_tester() else {
        return ConfigCheck {
            service: "storage".to_string(),
            ok: None,
            detail: "this build cannot open a storage, so it cannot say".to_string(),
        };
    };
    match tester(app, storage) {
        Ok(count) => ConfigCheck {
            service: "storage".to_string(),
            ok: Some(true),
            detail: format!("{count} object{}", if count == 1 { "" } else { "s" }),
        },
        Err(e) => ConfigCheck {
            service: "storage".to_string(),
            ok: Some(false),
            // The service says what it was given, and what it was
            // given may be a secret key. The message is kept; the
            // secret is not.
            detail: scrub_credentials(&scrub_values(&e, secrets)),
        },
    }
}

/// The change plan, written down.
///
/// A plan is a proposal: what an apply would change, kept so that it
/// can be looked at, argued about, and applied later. It holds the
/// configuration as the world sees it — a secret is never in it — and
/// a reference to a secret stays the reference it is.
///
/// The plan changes nothing: the application is exactly as it was, and
/// the history has not moved.
fn create_plan(
    api: &Api,
    req: &Request,
    app: &str,
    principal: &Principal,
) -> Result<Response, ApiError> {
    let body = req.json()?;
    let before = config_of(api, app)?;
    let doc = document_with(api, app)?;
    // What the application holds now, so that a proposal which
    // changes a secret can be told from one which does not.
    let current = doc.get("config").cloned().unwrap_or(Value::Null);
    // The proposal, laid over the application's own.
    let merged = with_config(doc, &body);
    // The proposal is checked the way an apply would check it.
    let parsed = match AppDoc::from_value_with_secrets(&merged, api.secrets()) {
        Ok(parsed) => parsed,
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
            return Ok(json(422, &Value::Object(body)));
        }
    };
    // A plan holds no secret, so a proposal that carries one of its
    // own cannot be written down.
    if let Some(error) = secret_in_proposal(&merged, &current) {
        return Ok(json(422, &error.to_wire()));
    }
    // What the change would do, and the configuration it proposes.
    let changes = changes_between(&before, &redacted_config_of(&parsed));
    let proposal = proposal_of(&merged);
    let services = services_of(&changes);
    // What answered when the plan was made. It is a snapshot, and it is
    // kept beside the change: a proposal that points at a database that
    // is not there is still a proposal, and this is where the reader
    // finds out.
    let checks = checks_of(api, app, &parsed, &services);
    let draft = ConfigPlanDraft {
        author: author_of(principal),
        summary: summary_of(&changes),
        services,
        changes: Value::Array(changes),
        base_checksum: crate::config::checksum_of(&before),
        target_checksum: crate::config::checksum_of(&proposal),
        config: proposal,
        secrets: parsed.secret_paths(),
        checks,
    };
    let plan = api
        .service()
        .record_plan(app, draft)
        .map_err(|e| platform_error("platform", e))?;
    Ok(json(201, &plan_summary_value(&plan, false)))
}

/// The change plans of an application, newest first.
fn plans_value(api: &Api, app: &str) -> Result<Value, ApiError> {
    let checksum = config_checksum(api, app)?;
    let plans: Vec<Value> = api
        .service()
        .plans_of(app)
        .iter()
        .map(|plan| plan_summary_value(plan, is_stale(plan, &checksum)))
        .collect();
    let mut out = Object::new();
    out.set("plans", Value::Array(plans));
    Ok(Value::Object(out))
}

/// One change plan, with the configuration it proposes.
fn plan_value(api: &Api, app: &str, id: &str) -> Result<Value, ApiError> {
    let plan = api
        .service()
        .find_plan(app, id)
        .ok_or_else(|| ApiError::not_found("NOT_FOUND", "no such plan"))?;
    let checksum = config_checksum(api, app)?;
    let mut out = match plan_summary_value(&plan, is_stale(&plan, &checksum)) {
        Value::Object(object) => object,
        _ => Object::new(),
    };
    out.set("config", plan.config.clone());
    Ok(Value::Object(out))
}

/// The apply of a plan.
///
/// The proposal the plan holds is laid over the application's own, the
/// way the caller's own proposal would have been, and the result is
/// recorded as a revision of its own: the application, the revision and
/// the plan are written down together.
fn apply_plan(api: &Api, app: &str, id: &str, principal: &Principal) -> Result<Response, ApiError> {
    let plan = api
        .service()
        .find_plan(app, id)
        .ok_or_else(|| ApiError::not_found("NOT_FOUND", "no such plan"))?;
    if plan.status == "applied" {
        return Err(ApiError::new(
            409,
            "CONFLICT",
            "the plan has already been applied",
        ));
    }
    // The plan was made against a configuration that must still be in
    // force: a plan about a configuration that is no longer there is
    // not a plan anybody may apply.
    let before = config_of(api, app)?;
    if crate::config::checksum_of(&before) != plan.base_checksum {
        return Err(ApiError::new(
            409,
            "CONFLICT",
            "the configuration has changed since the plan was made: make a new plan",
        ));
    }
    let doc = document_with(api, app)?;
    let doc = with_config(doc, &plan.config);
    let parsed =
        AppDoc::from_value_with_secrets(&doc, api.secrets()).map_err(|e| invalid_document(&e))?;
    let (after, schema) = redacted_state_of(&parsed);
    let changes = changes_between(&before, &after);
    let checksum = crate::config::state_checksum_of(&after, schema.as_ref());
    let draft = RevisionDraft {
        author: author_of(principal),
        summary: plan.summary.clone(),
        status: "applied".to_string(),
        config: after,
        schema,
        secrets: parsed.secret_paths(),
        version: parsed.meta.config_version.unwrap_or(1),
        checksum,
    };
    let (record, revision) = api
        .service()
        .apply_config_with_plan(app, parsed, draft, Some(&plan.id))
        .map_err(|e| platform_error("platform", e))?;
    let mut out = Object::new();
    out.set("plan", plan_value(api, app, &plan.id)?);
    out.set("revision", revision_summary_value(&revision));
    out.set("changes", Value::Array(changes));
    out.set("app", record);
    Ok(json(200, &Value::Object(out)))
}

/// The configuration a proposal makes, as the world sees it.
///
/// The proposal is read without resolving it: a reference to a secret
/// stays the reference it is, because a reference names a secret and
/// is not one. The plan is laid over the application's own when it is
/// applied, and the reference is resolved then.
fn proposal_of(merged: &Value) -> Value {
    match AppDoc::read_value(merged) {
        Ok(parsed) => parsed
            .redacted_value()
            .get("config")
            .cloned()
            .unwrap_or(Value::Null),
        Err(_) => Value::Null,
    }
}

/// The secret a proposal cannot be written down with.
///
/// A plan holds the configuration as the world sees it: a secret is
/// never in it. A proposal that carries a secret of its own — a
/// password, a token, a URL with a password in it — therefore cannot
/// become a plan, and the answer says which field it was. A secret the
/// application already holds is not a change: it stays where it is,
/// and the plan does not carry it.
fn secret_in_proposal(merged: &Value, current: &Value) -> Option<ConfigError> {
    let parsed = AppDoc::read_value(merged).ok()?;
    let merged_config = merged.get("config").cloned().unwrap_or(Value::Null);
    let mut issues = Vec::new();
    for path in parsed.secret_paths() {
        let Some(relative) = path.strip_prefix("config.") else {
            continue;
        };
        let parts: Vec<&str> = relative.split('.').collect();
        if get_at(&merged_config, &parts) == get_at(current, &parts) {
            continue;
        }
        issues.push(Issue::new(
            path,
            "a plan holds no secret: give the secret by reference (${SECRET_NAME}), \
             or apply the configuration directly",
        ));
    }
    if issues.is_empty() {
        None
    } else {
        Some(ConfigError::new(issues))
    }
}

/// A plan, without the configuration it proposes.
fn plan_summary_value(plan: &ConfigPlan, stale: bool) -> Value {
    let mut o = Object::new();
    o.set("id", Value::str(plan.id.clone()));
    o.set("app", Value::str(plan.app.clone()));
    o.set("createdAt", Value::str(plan.created_at.clone()));
    o.set("author", Value::str(plan.author.clone()));
    o.set("status", Value::str(plan.status.clone()));
    o.set("stale", Value::Bool(stale));
    o.set("summary", Value::str(plan.summary.clone()));
    o.set(
        "services",
        Value::Array(plan.services.iter().map(Value::str).collect()),
    );
    o.set("changes", plan.changes.clone());
    o.set("baseChecksum", Value::str(plan.base_checksum.clone()));
    o.set("targetChecksum", Value::str(plan.target_checksum.clone()));
    o.set(
        "secrets",
        Value::Array(plan.secrets.iter().map(Value::str).collect()),
    );
    o.set(
        "checks",
        Value::Array(plan.checks.iter().map(ConfigCheck::to_value).collect()),
    );
    o.set(
        "revision",
        match &plan.revision {
            Some(revision) => Value::str(revision.clone()),
            None => Value::Null,
        },
    );
    Value::Object(o)
}

/// Whether a plan has gone stale.
///
/// A plan is made against a configuration, and it can only be applied
/// while that configuration is in force. When the configuration in
/// force has moved on, the plan is about something that is no longer
/// there, and it says so.
fn is_stale(plan: &ConfigPlan, checksum: &str) -> bool {
    plan.status == "pending" && plan.base_checksum != checksum
}

/// A checksum of the configuration in force.
fn config_checksum(api: &Api, app: &str) -> Result<String, ApiError> {
    Ok(crate::config::checksum_of(&config_of(api, app)?))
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
    let parsed =
        AppDoc::from_value_with_secrets(&doc, api.secrets()).map_err(|e| invalid_document(&e))?;
    let (after, schema) = redacted_state_of(&parsed);
    let changes = changes_between(&before, &after);
    let checksum = crate::config::state_checksum_of(&after, schema.as_ref());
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
        schema,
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
    // The collections too, when the revision holds them: a revision
    // that changed the schema says what the schema became.
    if let Some(schema) = &revision.schema {
        out.set("schema", schema.clone());
    }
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

/// The document as the world sees it: the configuration and the
/// collections, with the secrets taken out.
///
/// The two together are what the application looked like when a
/// revision was made, and a revision that holds one and not the other
/// cannot be read as a history of the application.
fn redacted_state_of(doc: &AppDoc) -> (Value, Option<Value>) {
    let redacted = doc.redacted_value();
    let config = redacted.get("config").cloned().unwrap_or(Value::Null);
    let schema = redacted
        .get("schema")
        .filter(|schema| schema.as_object().is_some())
        .cloned();
    (config, schema)
}

/// Who is applying: the owner, or the program holding a key.
fn author_of(principal: &Principal) -> String {
    match principal {
        Principal::Key { key, .. } => format!("key:{}", key.id),
        Principal::Owner { user } => format!("owner:{}", user.id),
        // An application's own user is not the author of a change to
        // the platform: it may not make one. The name is here anyway,
        // because the shape is the shape.
        Principal::AppUser { user, .. } => format!("user:{}", user.id),
        // A publishable key is refused at the door of this surface, so
        // it never gets here: the arm is here because the shape is the
        // shape.
        Principal::Publishable { key, .. } => format!("key:{}", key.id),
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
fn services_of(changes: &[Value]) -> Vec<String> {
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
    services
}

/// The services a set of changes touches, as the answer holds them.
fn services_value(changes: &[Value]) -> Value {
    Value::Array(services_of(changes).into_iter().map(Value::str).collect())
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
        set_in(&mut merged, &parts, secret.held.clone());
    }
    merged
}

/// The value at a path, if it is there.
///
/// A path is a list of names, and a name may be a number: the third
/// endpoint of an application is `webhooks.endpoints.2`.
fn get_at<'a>(root: &'a Value, path: &[&str]) -> Option<&'a Value> {
    let mut current = root;
    for part in path {
        current = match current {
            Value::Object(object) => object.get(part)?,
            Value::Array(items) => items.get(part.parse::<usize>().ok()?)?,
            _ => return None,
        };
    }
    Some(current)
}

/// Put a value at a path inside a document.
///
/// The place must be there: nothing is created, so a path that is not
/// there is simply not taken.
fn set_in(root: &mut Value, path: &[&str], value: Value) {
    let Some((last, parents)) = path.split_last() else {
        return;
    };
    let Some(first) = parents.first() else {
        if let Value::Object(object) = root {
            object.set(last.to_string(), value);
        }
        return;
    };
    match root {
        Value::Object(object) => {
            let Some(slot) = object.get_mut(first) else {
                return;
            };
            set_in(slot, &path[1..], value);
        }
        Value::Array(items) => {
            let Ok(index) = first.parse::<usize>() else {
                return;
            };
            let Some(slot) = items.get_mut(index) else {
                return;
            };
            set_in(slot, &path[1..], value);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_loses_the_credentials_it_carries() {
        let message = "could not connect to postgres://ada:hunter2@unreachable.example.com/db";
        let scrubbed = scrub_credentials(message);
        assert!(
            !scrubbed.contains("hunter2"),
            "the password is not in it: {scrubbed}"
        );
        assert!(
            scrubbed.contains("unreachable.example.com"),
            "the host is: {scrubbed}"
        );
        assert_eq!(
            scrubbed,
            "could not connect to postgres://unreachable.example.com/db"
        );
    }

    #[test]
    fn a_message_without_a_url_is_itself() {
        let message = "the database refused the connection";
        assert_eq!(scrub_credentials(message), message);
    }

    #[test]
    fn every_url_in_a_message_is_scrubbed() {
        let scrubbed = scrub_credentials("postgres://u:p@h1/x and mysql://c:d@h2/y");
        assert!(!scrubbed.contains("u:p"), "{scrubbed}");
        assert!(!scrubbed.contains("c:d"), "{scrubbed}");
        assert!(scrubbed.contains("h1/x"), "{scrubbed}");
        assert!(scrubbed.contains("h2/y"), "{scrubbed}");
    }
}
