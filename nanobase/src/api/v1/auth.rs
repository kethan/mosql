//! An application's own people: signing up, signing in, and who a token
//! belongs to.
//!
//! These are the routes under `/api/v1/auth`, and they belong to the
//! application named by the header — not to the platform. The platform's
//! own owner signs in at `/api/auth/login`; these are the application's
//! own people, signing in to the application.
//!
//! The token they get is the application's own: it is signed with the
//! application's secret, it names the application that issued it, and
//! it says what it is. Another application refuses it, and so does the
//! platform.
//!
//! ```text
//! POST   /api/v1/auth/signup   { email, password }   a new user, and a token
//! POST   /api/v1/auth/login    { email, password }   a token
//! GET    /api/v1/auth/me                            who the token belongs to
//! POST   /api/v1/auth/logout                        the token is thrown away
//! ```

use super::*;
use crate::appauth::AppUser;

/// How long an application's own token lives.
///
/// A day, like the platform's own session. The token is the session:
/// there is no server-side row to look up, so there is nothing to
/// shorten it with.
pub const SESSION_TTL_SECS: i64 = 24 * 60 * 60;

/// The routes under `/api/v1/auth`.
pub fn route(api: &Api, req: &Request, rest: &[&str]) -> Result<Response, ApiError> {
    match rest {
        [] => Err(ApiError::not_found("NOT_FOUND", "no such route")),
        ["signup"] => signup(api, req),
        ["login"] => login(api, req),
        ["logout"] => logout(api, req),
        ["me"] => me(api, req),
        _ => Err(ApiError::not_found("NOT_FOUND", "no such route")),
    }
}

/// A new user of the application, and a token for them.
fn signup(api: &Api, req: &Request) -> Result<Response, ApiError> {
    if req.method != "POST" {
        return Err(method_not_allowed("POST"));
    }
    let app = app_of(api, req)?;
    let auth = auth_of(api, &app)?;
    let (email, password) = credentials_of(req)?;
    // The application's own rules for an address and a password: the
    // platform's, because they are the platform's, and a rule that is
    // written twice is a rule that is written differently twice.
    let email = crate::platform::check_email(&email)
        .map_err(|e| ApiError::new(422, "INVALID_EMAIL", e.to_string()))?;
    crate::platform::check_password(&password)
        .map_err(|e| ApiError::new(422, "INVALID_PASSWORD", e.to_string()))?;
    // The sign-up is only open when the application says it is.
    if !auth.features.email_password {
        return Err(ApiError::forbidden(
            "SIGNUP_DISABLED",
            "this application does not take sign-ups",
        ));
    }
    if api
        .service
        .find_app_user(&app, &email)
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
        .service
        .create_app_user(&app, &email, &password)
        .map_err(|e| ApiError::internal(format!("the user cannot be made: {e}")))?;
    Ok(session_value(api, &app, &user))
}

/// A token for a user who has signed in.
fn login(api: &Api, req: &Request) -> Result<Response, ApiError> {
    if req.method != "POST" {
        return Err(method_not_allowed("POST"));
    }
    let app = app_of(api, req)?;
    let auth = auth_of(api, &app)?;
    if !auth.features.email_password {
        return Err(ApiError::forbidden(
            "LOGIN_DISABLED",
            "this application does not sign people in with a password",
        ));
    }
    let (email, password) = credentials_of(req)?;
    let email = crate::appauth::normalize(&email);
    // A sign-in that does not exist and a sign-in with the wrong
    // password are the same answer: a stranger must not be able to
    // learn which addresses are real.
    let user = api
        .service
        .find_app_user(&app, &email)
        .map_err(|e| ApiError::internal(format!("the identities cannot be read: {e}")))?;
    let Some(user) = user else {
        return Err(ApiError::unauthorized(
            "INVALID_CREDENTIALS",
            "the email or the password is not right",
        ));
    };
    if !user.password.verify(&password) {
        return Err(ApiError::unauthorized(
            "INVALID_CREDENTIALS",
            "the email or the password is not right",
        ));
    }
    Ok(session_value(api, &app, &user))
}

/// The token is thrown away by the client.
///
/// The tokens are stateless: there is nothing to invalidate on the
/// server. The route is here so a client has one to call.
fn logout(api: &Api, req: &Request) -> Result<Response, ApiError> {
    if req.method != "POST" {
        return Err(method_not_allowed("POST"));
    }
    let app = app_of(api, req)?;
    api.authenticate_for(&app, req)?;
    Ok(json(200, &Value::Bool(true)))
}

/// Who the token belongs to.
fn me(api: &Api, req: &Request) -> Result<Response, ApiError> {
    if req.method != "GET" {
        return Err(method_not_allowed("GET"));
    }
    let app = app_of(api, req)?;
    let principal = api.authenticate_for(&app, req)?;
    let user = match &principal {
        Principal::AppUser { user, .. } => user.clone(),
        // The platform's owner is not one of the application's people,
        // and the answer says so rather than pretending.
        _ => {
            return Err(ApiError::forbidden(
                "NOT_AN_APP_USER",
                "this credential is not one of this application's users",
            ))
        }
    };
    let mut body = Object::new();
    body.set("user", user.to_public_value());
    Ok(json(200, &Value::Object(body)))
}

/// The application's authentication configuration.
fn auth_of(api: &Api, app: &str) -> Result<crate::config::AuthConfig, ApiError> {
    api.service
        .auth_config(app)
        .map_err(|e| ApiError::internal(format!("the configuration cannot be read: {e}")))
}

/// The email and the password, from the body.
fn credentials_of(req: &Request) -> Result<(String, String), ApiError> {
    let body = req.json()?;
    let email = body
        .get("email")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| ApiError::invalid_request("email is required"))?;
    let password = body
        .get("password")
        .and_then(|v| v.as_str())
        .map(str::to_string)
        .ok_or_else(|| ApiError::invalid_request("password is required"))?;
    Ok((email, password))
}

/// The token, and the user it is for.
fn session_value(api: &Api, app: &str, user: &AppUser) -> Result<Response, ApiError> {
    let secret = api
        .service
        .auth_secret(app)
        .map_err(|_| ApiError::internal("this application has no signing secret of its own"))?;
    let now = crate::platform::now_secs();
    let claims = crate::jwt::AppClaims::new(
        app,
        &user.id,
        &user.email,
        &user.role,
        now,
        SESSION_TTL_SECS,
    );
    let token = crate::jwt::encode_app(&claims, secret.as_bytes());
    let mut body = Object::new();
    body.set("token", Value::str(token));
    body.set("user", user.to_public_value());
    Ok(json(200, &Value::Object(body)))
}
