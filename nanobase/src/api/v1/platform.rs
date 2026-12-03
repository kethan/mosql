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
