//! The versioned API: `/api/v1/...`.
//!
//! Three surfaces live under it, and they do not overlap:
//!
//! | Surface | Base path | What it is about |
//! |---|---|---|
//! | the platform's | `/api/v1/platform` | the installation: the owner, the applications, the platform's health and events |
//! | the management one | `/api/v1/management` | one application: its document, its configuration, its collections, its keys and its methods |
//! | the runtime one | `/api/v1` | an application's own rows and files |
//!
//! The platform's requests are global and carry no app header. The other
//! two name the application with `x-nanobase-app`, which carries the app's
//! id or its name: the header says *which* app, the credential says
//! whether the caller may use it. A key made for one app may not be used
//! with another, and the platform says so rather than answering a
//! question about an app the caller may not see.
//!
//! The collection is named in the path, so the routes read the way a client
//! writes them:
//!
//! ```text
//! GET    /api/v1/todos            a page of rows
//! POST   /api/v1/todos            a new row
//! GET    /api/v1/todos/{id}       one row
//! PUT    /api/v1/todos/{id}       the row, replaced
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
//!
//! The app's **files** are under `/api/v1/storage`, and they are not rows:
//!
//! ```text
//! GET    /api/v1/storage             the app's files
//! POST   /api/v1/storage             a new file
//! GET    /api/v1/storage/{key}       one file
//! DELETE /api/v1/storage/{key}       the file, removed
//! ```
//!
//! The bytes of a file are served as well: `?raw=1` is the file itself,
//! and `?download=1` is the grant that says where the bytes are.
//!
//! Their list is a cursor and not an offset — a bucket hands out a
//! continuation token and not a count — so it is
//! `{ "data": [...], "nextCursor": null }` and not the row envelope.

use super::*;
use uflite::storage::StorageQuery;
use uflite::Params;

mod auth;
mod management;
mod platform;

/// The header that names the app.
///
/// It is the same header the command line sends, and it is not a
/// credential: it says *which* application the request is about, and
/// the credential says whether the caller may touch it.
pub const APP_HEADER: &str = crate::client::APP_HEADER;

/// The names the platform keeps for itself. A collection may not have one.
///
/// `storage`, `platform` and `management` are not here: they are routes
/// of their own, and they are matched before this list is consulted.
/// A collection may still not be *called* one of them — that is refused
/// in the document, where the names are kept.
const RESERVED: [&str; 2] = ["auth", "health"];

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
        // The platform's own surface: the installation, not an
        // application. A request to it is global.
        ["platform", more @ ..] => platform::route(api, req, more),
        // The surface that manages one application, named by the
        // header.
        ["management", more @ ..] => management::route(api, req, more),
        // The app's files. The name is the platform's, so it is a route
        // and not a collection.
        ["storage", more @ ..] => files(api, req, more),
        // The application's own people: signing up, signing in, and who
        // a token belongs to. The name is reserved, so it is a route and
        // not a collection.
        ["auth", more @ ..] => auth::route(api, req, more),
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
        "PUT" => put(api, req, name, id),
        "PATCH" => patch(api, req, name, id),
        "DELETE" => remove(api, req, name, id),
        _ => Err(method_not_allowed("GET, PUT, PATCH, DELETE")),
    }
}

/// A page of rows.
fn list(api: &Api, req: &Request, name: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate_for(&app, req)?;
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
    let principal = api.authenticate_for(&app, req)?;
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
    let principal = api.authenticate_for(&app, req)?;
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
    let principal = api.authenticate_for(&app, req)?;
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

/// The row, replaced.
///
/// The body is the row as it will be: the fields it does not name are
/// gone. The row keeps its id, and the fields the server owns — the
/// id, and the times the row was made and changed — are carried over,
/// because a caller may not set them.
fn put(api: &Api, req: &Request, name: &str, id: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate_for(&app, req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_ROWS_WRITE, "write rows")?;
    let document = document_of(req)?;
    refuse_server_fields(&document)?;
    let replaced = api
        .service
        .replace_row_as(&principal.caller(), &app, name, id, &document)
        .map_err(db_error)?;
    Ok(json(200, &replaced))
}

/// The body of a request that carries a whole row.
///
/// A row is a document: a body that is a list or a bare value is not
/// one, and saying so is better than storing it as a row.
fn document_of(req: &Request) -> Result<Value, ApiError> {
    let body = req.json()?;
    if !body.is_object() {
        return Err(ApiError::bad_request(
            "INVALID_REQUEST",
            "the body must be a document",
        ));
    }
    Ok(body)
}

/// The row, removed.
fn remove(api: &Api, req: &Request, name: &str, id: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate_for(&app, req)?;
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

// ---------------------------------------------------------------------------
// The app's files
// ---------------------------------------------------------------------------

/// The routes for an app's files.
///
/// ```text
/// GET    /api/v1/storage             the app's files
/// POST   /api/v1/storage             a new file
/// GET    /api/v1/storage/{key}       one file
/// DELETE /api/v1/storage/{key}       the file, removed
/// ```
///
/// The key is the rest of the path, so a file may live in a folder:
/// `holiday/beach.jpg` is one key and not two. The bytes of an upload
/// are the body of the request and the key is in the query string, so
/// a file that is not text survives the trip.
///
/// The list is a cursor and not an offset — a bucket hands out a
/// continuation token and not a count — so the answer is
/// `{ "data": [...], "nextCursor": null }` and not the row envelope.
fn files(api: &Api, req: &Request, rest: &[&str]) -> Result<Response, ApiError> {
    match rest {
        [] => match req.method.as_str() {
            "GET" => list_files(api, req),
            "POST" => create_file(api, req),
            _ => Err(method_not_allowed("GET, POST")),
        },
        [first, more @ ..] => {
            let mut key = (*first).to_string();
            for part in more {
                key.push('/');
                key.push_str(part);
            }
            match req.method.as_str() {
                "GET" => show_file(api, req, &key),
                "DELETE" => remove_file(api, req, &key),
                _ => Err(method_not_allowed("GET, DELETE")),
            }
        }
    }
}

/// The app's files.
fn list_files(api: &Api, req: &Request) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate_for(&app, req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_FILES_READ, "read the files")?;
    let storage = api.service.storage(&app).map_err(storage_error)?;
    let page = storage.find(&file_query_of(req)).map_err(storage_error)?;
    Ok(json(200, &crate::storage::page_value(&page)))
}

/// A new file.
///
/// The bytes are the body of the request; the key and the type are in
/// the query string. A bucket is not written to here — the answer is a
/// signed URL the client uploads to — and the disk takes the bytes now.
fn create_file(api: &Api, req: &Request) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate_for(&app, req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_FILES_WRITE, "write the files")?;
    let key = req
        .query_param("key")
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .ok_or_else(|| ApiError::invalid_request("key is required"))?
        .to_string();
    let content_type = req
        .query_param("contentType")
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
        .or_else(|| {
            let request_type = req.content_type().trim();
            (!request_type.is_empty()).then(|| request_type.to_string())
        });
    let storage = api.service.storage(&app).map_err(storage_error)?;
    let created = storage
        .create(
            &key,
            &req.body,
            content_type.as_deref(),
            &file_params_of(req),
        )
        .map_err(storage_error)?;
    Ok(json(201, &created.to_value()))
}

/// One file.
///
/// The metadata by default, the bytes with `?raw=1`, and the URL the
/// bytes may be fetched from with `?download=1`.
///
/// The bytes are the platform's own for a file on the disk. A bucket
/// is not: the platform answers with a redirect to the signed URL, and
/// the client fetches the bytes from the bucket itself.
fn show_file(api: &Api, req: &Request, key: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate_for(&app, req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_FILES_READ, "read the files")?;
    let storage = api.service.storage(&app).map_err(storage_error)?;
    if wants_download(req) {
        let grant = storage
            .download_grant(key, &file_params_of(req))
            .map_err(storage_error)?;
        return Ok(json(200, &crate::storage::presigned_value(&grant)));
    }
    if wants_raw(req) {
        return raw_file(&storage, key, req);
    }
    let info = storage.head(key).map_err(storage_error)?;
    Ok(json(200, &crate::storage::object_value(&info)))
}

/// The bytes of a file.
///
/// The disk has them and the platform serves them. A bucket does not:
/// the answer is a redirect to the signed URL, so the client fetches
/// the bytes from the bucket itself.
fn raw_file(
    storage: &Arc<dyn crate::storage::AppStorage>,
    key: &str,
    req: &Request,
) -> Result<Response, ApiError> {
    match storage.read(key).map_err(storage_error)? {
        Some(file) => {
            let content_type = file
                .meta
                .content_type
                .clone()
                .unwrap_or_else(|| "application/octet-stream".to_string());
            Ok(Response {
                status: 200,
                headers: vec![("content-type".into(), content_type)],
                body: file.body,
            })
        }
        None => {
            let grant = storage
                .presign_download(key, &file_params_of(req))
                .map_err(storage_error)?;
            let url = grant
                .url
                .ok_or_else(|| ApiError::internal("the object store gave no url for the file"))?;
            Ok(Response::redirect(&url))
        }
    }
}

/// The file, removed.
fn remove_file(api: &Api, req: &Request, key: &str) -> Result<Response, ApiError> {
    let app = app_of(api, req)?;
    let principal = api.authenticate_for(&app, req)?;
    api.require_app_access(&principal, &app)?;
    principal.require(apikey::SCOPE_FILES_WRITE, "write the files")?;
    let storage = api.service.storage(&app).map_err(storage_error)?;
    storage.remove(key).map_err(storage_error)?;
    let mut body = Object::new();
    body.set("key", Value::str(key));
    body.set("deleted", Value::Bool(true));
    Ok(json(200, &Value::Object(body)))
}

/// The page of files the caller asked for: a prefix, a limit and a
/// cursor.
///
/// The limit is the storage service's own — a hundred by default, and a
/// thousand at the most — and not the row limit of the collections.
fn file_query_of(req: &Request) -> StorageQuery {
    let mut query = Object::new();
    for (key, value) in &req.query {
        match key.as_str() {
            "prefix" => query.set("prefix", Value::str(value)),
            "cursor" => query.set("cursor", Value::str(value)),
            "limit" | "$limit" => query.set("limit", Value::str(value)),
            _ => {}
        }
    }
    StorageQuery::from_value(&Value::Object(query))
}

/// The parameters the storage service is given.
///
/// The origin of the request goes with them, so that a link the disk
/// hands out points at this platform and not at nothing.
fn file_params_of(req: &Request) -> Params {
    Params {
        base_url: Some(origin_of(req)),
        ..Default::default()
    }
}

/// The origin this request came to.
///
/// A host behind a proxy says what it is in `x-forwarded-proto`; with
/// no such header the request is taken to be plain HTTP.
fn origin_of(req: &Request) -> String {
    let scheme = req
        .header("x-forwarded-proto")
        .and_then(|value| value.split(',').next())
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .unwrap_or("http");
    let host = req.header("host").unwrap_or("localhost").trim();
    format!("{scheme}://{host}")
}

/// Does the caller ask for the URL the bytes may be fetched from?
fn wants_download(req: &Request) -> bool {
    matches!(
        req.query_param("download"),
        Some(value) if value.eq_ignore_ascii_case("true") || value == "1"
    )
}

/// Does the caller ask for the bytes themselves?
fn wants_raw(req: &Request) -> bool {
    matches!(
        req.query_param("raw"),
        Some(value) if value.eq_ignore_ascii_case("true") || value == "1"
    )
}

/// A storage failure, as the API answers it.
///
/// The status comes from the error itself, so a key that is not there
/// is a 404 and not a failure of the platform.
fn storage_error(e: uflite::error::Error) -> ApiError {
    let message = format!("storage: {e}");
    match e.status() {
        400 => ApiError::bad_request("INVALID_REQUEST", message),
        403 => ApiError::forbidden("YOU_ARE_NOT_ALLOWED_TO_ACCESS_THIS", message),
        404 => ApiError::not_found("NOT_FOUND", message),
        409 => ApiError::new(409, "CONFLICT", message),
        413 => ApiError::new(413, "TOO_LARGE", message),
        _ => ApiError::internal(message),
    }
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
