//! The platform API — `/api/v1/platform`.
//!
//! The installation, and not any one application: the owner signs in
//! here, the applications are listed and made here, and the platform's
//! own health and events are here.
//!
//! A request to this surface is global. It carries no `x-nanobase-app`
//! header, because it is not about an application.
//!
//! The unversioned `/api/...` routes are this surface under their old
//! names. Both answer the same way, and both are kept: a client that
//! knows the old names is not broken by the new ones.

use super::super::*;

/// The routes under `/api/v1/platform`.
pub fn route(api: &Api, req: &Request, rest: &[&str]) -> Result<Response, ApiError> {
    match rest {
        [] => Err(ApiError::not_found("NOT_FOUND", "no such route")),
        ["auth", "login"] => api.login(req),
        ["auth", "me"] => api.auth_me(req),
        ["auth", "logout"] => api.logout(req),
        // The people who may manage the platform. The platform is not
        // one person's account: it is theirs.
        ["accounts"] => match req.method.as_str() {
            "GET" => {
                let principal = api.authenticate(req)?;
                principal.require(apikey::SCOPE_ADMIN, "manage the platform's accounts")?;
                list_accounts(api)
            }
            "POST" => {
                let principal = api.authenticate(req)?;
                principal.require(apikey::SCOPE_ADMIN, "manage the platform's accounts")?;
                create_account(api, req)
            }
            _ => Err(method_not_allowed("GET, POST")),
        },
        ["accounts", id] => {
            let principal = api.authenticate(req)?;
            principal.require(apikey::SCOPE_ADMIN, "manage the platform's accounts")?;
            match req.method.as_str() {
                "GET" => show_account(api, id),
                "PATCH" => patch_account(api, req, id),
                "DELETE" => remove_account(api, id),
                _ => Err(method_not_allowed("GET, PATCH, DELETE")),
            }
        }
        ["apps"] => match req.method.as_str() {
            "GET" => {
                let principal = api.authenticate(req)?;
                principal.require(apikey::SCOPE_APPS_READ, "read the apps")?;
                api.list_apps(req, &principal)
            }
            "POST" => {
                let principal = api.authenticate(req)?;
                principal.require(apikey::SCOPE_APPS_WRITE, "create apps")?;
                api.create_app(req)
            }
            _ => Err(method_not_allowed("GET, POST")),
        },
        ["apps", id] => {
            let principal = api.authenticate(req)?;
            api.require_app_access(&principal, id)?;
            match req.method.as_str() {
                "GET" => {
                    principal.require(apikey::SCOPE_APPS_READ, "read the apps")?;
                    api.show_app(req, id, &principal)
                }
                "PATCH" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "change the apps")?;
                    api.patch_app(req, id)
                }
                "DELETE" => {
                    principal.require(apikey::SCOPE_APPS_WRITE, "remove the apps")?;
                    api.remove_app(req, id)
                }
                _ => Err(method_not_allowed("GET, PATCH, DELETE")),
            }
        }
        ["health"] => Ok(health()),
        ["events"] => {
            let principal = api.authenticate(req)?;
            principal.require(apikey::SCOPE_APPS_READ, "read the platform's events")?;
            Ok(events())
        }
        _ => Err(ApiError::not_found("NOT_FOUND", "no such route")),
    }
}

/// The people who may manage the platform.
///
/// Every one of them is an owner: a person who may sign in and may do
/// everything the platform does. The platform has no other kind of
/// manager, and pretending otherwise would be a promise nobody keeps.
fn list_accounts(api: &Api) -> Result<Response, ApiError> {
    let accounts = api
        .service()
        .list_users()
        .map_err(|e| platform_error("platform", e))?;
    let total = accounts.len();
    let mut body = Object::new();
    body.set("items", Value::Array(accounts));
    body.set("total", Value::Int(total as i64));
    Ok(json(200, &Value::Object(body)))
}

/// Add a person who may manage the platform.
///
/// The address and the password are checked the way they are everywhere
/// else, and the address must be one nobody has: two people with one
/// address would be two people with one password.
fn create_account(api: &Api, req: &Request) -> Result<Response, ApiError> {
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
    let account = api
        .service()
        .add_user(&email, &password)
        .map_err(|e| platform_error("platform", e))?;
    Ok(json(201, &account))
}

/// One of the people who may manage the platform.
fn show_account(api: &Api, id: &str) -> Result<Response, ApiError> {
    let accounts = api
        .service()
        .list_users()
        .map_err(|e| platform_error("platform", e))?;
    let Some(account) = accounts
        .iter()
        .find(|account| account.get("id").and_then(|v| v.as_str()) == Some(id))
    else {
        return Err(ApiError::not_found("NOT_FOUND", "no such account"));
    };
    Ok(json(200, account))
}

/// Change a person: their email, their password, or both.
///
/// The password is never asked for here: the person asking is signed
/// in, and the session token is the proof.
fn patch_account(api: &Api, req: &Request, id: &str) -> Result<Response, ApiError> {
    let body = req.json()?;
    let account = api
        .service()
        .patch_user(id, &body)
        .map_err(|e| platform_error("platform", e))?;
    Ok(json(200, &account))
}

/// Remove a person.
///
/// The last one may not be removed: a platform with nobody in it cannot
/// be signed into, and cannot be made to answer either.
fn remove_account(api: &Api, id: &str) -> Result<Response, ApiError> {
    let account = api
        .service()
        .remove_user(id)
        .map_err(|e| platform_error("platform", e))?;
    Ok(json(200, &account))
}
