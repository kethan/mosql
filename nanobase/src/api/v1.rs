//! The versioned runtime API: `/api/v1/...`.
//!
//! The app is named by a header, not by the path: `x-nanobase-app` carries
//! the app's id or its name. The header says *which* app; the credential
//! says whether the caller may use it. A key made for one app may not be
//! used with another, and the platform says so rather than answering a
//! question about an app the caller may not see.
//!
//! The collection is named in the path, so the routes read the way a client
//! writes them:
//!
//! ```text
//! GET    /api/v1/todos            a page of rows
//! POST   /api/v1/todos            a new row
//! GET    /api/v1/todos/{id}       one row
//! PATCH  /api/v1/todos/{id}       the fields given, changed
//! DELETE /api/v1/todos/{id}       the row, removed
//! ```
//!
//! Two shapes are fixed, so a client may rely on them:
//!
//! * a list is `{ "total": 42, "limit": 20, "skip": 0, "data": [] }`,
//!   where `total` counts the rows the caller may see — after the app's own
//!   rules, before the page is cut;
//! * an error is `{ "name": "NotFound", "message": "...",
//!   "code": 404, "className": "not-found", "errors": {} }`.

use super::*;

/// The header that names the app.
pub const APP_HEADER: &str = "x-nanobase-app";

/// The names the platform keeps for itself. A collection may not have one.
const RESERVED: [&str; 3] = ["auth", "storage", "health"];

/// The most rows a list may return.
const MAX_LIMIT: u64 = 100;

/// The rows a list returns when the caller does not say.
const DEFAULT_LIMIT: u64 = 20;

/// The operators a named filter may use.
///
/// This is what every engine understands, so a filter written for an app on
/// one database works for an app on another.
const OPERATORS: [&str; 10] = [
    "$eq", "$ne", "$gt", "$gte", "$lt", "$lte", "$in", "$nin", "$like", "$exists",
];

/// The fields the server owns. A caller does not set them.
const RESERVED_FIELDS: [&str; 3] = ["id", "createdAt", "updatedAt"];

/// The routes under `/api/v1`.
pub fn route(api: &Api, req: &Request, rest: &[&str]) -> Result<Response, ApiError> {
    match rest {
        [] => Err(ApiError::not_found("NOT_FOUND", "no such route")),
        ["health"] => Ok(health()),
        [name] if RESERVED.contains(name) => Err(ApiError::not_found(
            "NOT_FOUND",
            format!("{name} is not a collection"),
        )),
        [name] => collection(api, req, name),
        [name, id] => record(api, req, name, id),
        _ => Err(ApiError::not_found("NOT_FOUND", "no such route")),
    }
}

/// The process is up. This says nothing about any app.
fn health() -> Response {
    let mut body = Object::new();
    body.set("ok", Value::Bool(true));
    body.set("version", Value::str(crate::VERSION));
    body.set(
        "timestamp",
        Value::str(crate::platform::iso8601(crate::platform::now_secs())),
    );
    json(200, &Value::Object(body))
}

/// The app this request is for.
///
/// The header may name the app by its id or by its name; both are the same
/// app, and the platform answers with the id.
fn app_of(api: &Api, req: &Request) -> Result<String, ApiError> {
    let Some(name) = req.header(APP_HEADER) else {
        return Err(ApiError::bad_request(
            "APP_REQUIRED",
            format!("the {APP_HEADER} header says which app this is"),
        ));
    };
    let name = name.trim();
    if name.is_empty() {
        return Err(ApiError::bad_request(
            "APP_REQUIRED",
            format!("the {APP_HEADER} header is empty"),
        ));
    }
    let record = api
        .service
        .find(name)
        .map_err(|e| ApiError::internal(format!("platform: {e}")))?;
    let Some(record) = record else {
        return Err(ApiError::not_found("NOT_FOUND", "no such app"));
    };
    Ok(record
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or(name)
        .to_string())
}

/// The routes for one collection.
fn collection(api: &Api, req: &Request, name: &str) -> Result<Response, ApiError> {
    match req.method.as_str() {
        "GET" => list(api, req, name),
        "POST" => create(api, req, name),
        _ => Err(method_not_allowed("GET, POST")),
    }
}

/// The routes for one row.
fn record(api: &Api, req: &Request, name: &str, id: &str) -> Result<Response, ApiError> {
    match req.method.as_str() {
        "GET" => get(api, req, name, id),
        "PATCH" => patch(api, req, name, id),
        "DELETE" => remove(api, req, name, id),
        _ => Err(method_not_allowed("GET, PATCH, DELETE")),
    }
}

/// A page of rows.
fn list(api: &Api, req: &Request, name: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate(req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_ROWS_READ, "read rows")?;
    let limit = limit_of(req)?;
    let skip = skip_of(req)?;
    let filter = filters_of(req)?;
    let caller = principal.caller();
    let rows = api
        .service
        .find_rows_as(&caller, &app, name, &filter, Some(limit), Some(skip))
        .map_err(db_error)?;
    let total = api
        .service
        .count_rows_as(&caller, &app, name, &filter)
        .map_err(db_error)?;
    let mut body = Object::new();
    body.set("total", Value::Int(total as i64));
    body.set("limit", Value::Int(limit as i64));
    body.set("skip", Value::Int(skip as i64));
    body.set("data", Value::Array(rows));
    Ok(json(200, &Value::Object(body)))
}

/// A new row.
fn create(api: &Api, req: &Request, name: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate(req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_ROWS_WRITE, "write rows")?;
    let row = req.json()?;
    refuse_server_fields(&row)?;
    let created = api
        .service
        .insert_row_as(&principal.caller(), &app, name, &row)
        .map_err(db_error)?;
    let id = created
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let mut response = json(201, &created);
    response
        .headers
        .push(("location".into(), format!("/api/v1/{name}/{id}")));
    Ok(response)
}

/// One row.
fn get(api: &Api, req: &Request, name: &str, id: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate(req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_ROWS_READ, "read rows")?;
    let row = api
        .service
        .find_row_as(&principal.caller(), &app, name, id)
        .map_err(db_error)?;
    match row {
        Some(row) => Ok(json(200, &row)),
        // A row the app's rules refuse looks like a row that is not there:
        // the answer must not say which it was.
        None => Err(ApiError::not_found("NOT_FOUND", "no such row")),
    }
}

/// The fields given, changed.
fn patch(api: &Api, req: &Request, name: &str, id: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate(req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_ROWS_WRITE, "write rows")?;
    let changes = req.json()?;
    refuse_server_fields(&changes)?;
    let updated = api
        .service
        .update_row_as(&principal.caller(), &app, name, &id_filter(id), &changes)
        .map_err(db_error)?;
    Ok(json(200, &updated))
}

/// The row, removed.
fn remove(api: &Api, req: &Request, name: &str, id: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate(req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_ROWS_WRITE, "write rows")?;
    let caller = principal.caller();
    let row = api
        .service
        .find_row_as(&caller, &app, name, id)
        .map_err(db_error)?;
    let Some(row) = row else {
        return Err(ApiError::not_found("NOT_FOUND", "no such row"));
    };
    api.service
        .remove_rows_as(&caller, &app, name, &id_filter(id))
        .map_err(db_error)?;
    Ok(json(200, &row))
}

/// `$limit` — how many rows a list may return.
fn limit_of(req: &Request) -> Result<u64, ApiError> {
    match req.query_param("$limit") {
        None => Ok(DEFAULT_LIMIT),
        Some(text) => {
            let n: u64 = text.trim().parse().map_err(|_| {
                ApiError::bad_request("INVALID_LIMIT", format!("$limit is not a number: {text}"))
            })?;
            if n == 0 || n > MAX_LIMIT {
                return Err(ApiError::bad_request(
                    "INVALID_LIMIT",
                    format!("$limit is between 1 and {MAX_LIMIT}"),
                ));
            }
            Ok(n)
        }
    }
}

/// `$skip` — how many rows to pass over.
fn skip_of(req: &Request) -> Result<u64, ApiError> {
    match req.query_param("$skip") {
        None => Ok(0),
        Some(text) => text.trim().parse().map_err(|_| {
            ApiError::bad_request("INVALID_SKIP", format!("$skip is not a number: {text}"))
        }),
    }
}

/// The named filters, as one document.
///
/// `?status=active` and `?age[$gte]=18` become
/// `{ "status": "active", "age": { "$gte": 18 } }`. An operator the API does
/// not offer is a 400 and not a filter that quietly matches nothing.
fn filters_of(req: &Request) -> Result<Value, ApiError> {
    let mut filter = Object::new();
    for (key, value) in &req.query {
        // The modifiers are not filters.
        if key.starts_with('$') {
            continue;
        }
        let (field, operator) = match key.split_once("[$") {
            Some((field, rest)) => match rest.strip_suffix(']') {
                Some(op) => (field, Some(op)),
                None => (key.as_str(), None),
            },
            None => (key.as_str(), None),
        };
        if field.is_empty() {
            return Err(ApiError::bad_request(
                "INVALID_FILTER",
                "a filter needs a field to filter on",
            ));
        }
        match operator {
            None => {
                filter.set(field, scalar(value));
            }
            Some(op) => {
                let op = format!("${op}");
                if !OPERATORS.contains(&op.as_str()) {
                    return Err(ApiError::bad_request(
                        "INVALID_FILTER",
                        format!("{op} is not an operator this API offers"),
                    ));
                }
                let mut inner = Object::new();
                inner.set(op.clone(), operand(&op, value));
                filter.set(field, Value::Object(inner));
            }
        }
    }
    Ok(Value::Object(filter))
}

/// The value of an operator.
///
/// `$in` and `$nin` take a list, written with commas. Everything else takes
/// one value.
fn operand(operator: &str, value: &str) -> Value {
    if operator == "$in" || operator == "$nin" {
        let items: Vec<Value> = value
            .split(',')
            .map(scalar)
            .filter(|item| !matches!(item, Value::Str(s) if s.is_empty()))
            .collect();
        return Value::Array(items);
    }
    scalar(value)
}

/// A value from the query string, as the kind it looks like.
///
/// A number is a number and not the digits of one, so that `?age[$gte]=18`
/// compares against the ages of the rows rather than against their text.
fn scalar(text: &str) -> Value {
    let trimmed = text.trim();
    if trimmed.eq_ignore_ascii_case("true") {
        return Value::Bool(true);
    }
    if trimmed.eq_ignore_ascii_case("false") {
        return Value::Bool(false);
    }
    if trimmed.is_empty() {
        return Value::str(text);
    }
    if let Ok(n) = trimmed.parse::<i64>() {
        return Value::Int(n);
    }
    if let Ok(n) = trimmed.parse::<f64>() {
        return Value::Float(n);
    }
    Value::str(text)
}

/// A filter for one row, by its id.
fn id_filter(id: &str) -> Value {
    let mut filter = Object::new();
    filter.set("id", Value::str(id));
    Value::Object(filter)
}

/// Refuse a body that tries to set a field the server owns.
fn refuse_server_fields(body: &Value) -> Result<(), ApiError> {
    for field in RESERVED_FIELDS {
        if body.get(field).is_some() {
            return Err(ApiError::bad_request(
                "FIELD_IS_SERVER_OWNED",
                format!("{field} is set by the server"),
            ));
        }
    }
    Ok(())
}
