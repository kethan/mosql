//! The app's own rules.
//!
//! An app may say who may do what with its rows. The rules are JSON in
//! the app's document, the evaluator is `uflite`'s, and the answer is
//! the same in every engine.
//!
//! The platform owner is above the rules — the owner wrote them — so
//! the tests here use a scoped key, which is a `user`, and the rules
//! decide.

#![cfg(feature = "native")]

use std::sync::Arc;

use mosql::{Object, Value};
use nanobase::platform::{create_owner_with, now_secs, Platform, PlatformStore};
use nanobase::{Api, AppDoc, MemoryStore, Request, Response, Service};

/// The header that names the app.
const APP: &str = "x-nanobase-app";

fn service() -> Arc<Service> {
    let store = Arc::new(MemoryStore::new());
    let mut p = Platform::default();
    p.ensure_jwt_secret();
    create_owner_with(&mut p, "ada@example.com", "correct horse", now_secs(), 1000).unwrap();
    let store2 = Arc::clone(&store);
    uflite::db::block_on(async move {
        store2.save(&p).await.unwrap();
    });
    // Every app's rows are in memory: the rules are about the rows, not
    // about the engine they are in.
    let db = Arc::new(nanobase::db::memory::MemoryDb::new());
    let db2 = Arc::clone(&db);
    let svc = Service::new("apps", store as Arc<dyn PlatformStore>)
        .unwrap()
        .with_dbs(Arc::new(move |_record: &nanobase::platform::AppRecord| {
            Ok(db2.clone() as Arc<dyn nanobase::db::AppDb>)
        }));
    Arc::new(svc)
}

fn api() -> Api {
    Api::new(service())
}

fn body_of(response: &Response) -> Value {
    let text = String::from_utf8(response.body.clone()).unwrap();
    mosql::parse_json(&text).unwrap()
}

fn obj(pairs: &[(&str, Value)]) -> Value {
    let mut o = Object::new();
    for (k, v) in pairs {
        o.set(*k, v.clone());
    }
    Value::Object(o)
}

fn token(api: &Api) -> String {
    let response = api.handle(Request::new("POST", "/api/auth/login").with_json(obj(&[
        ("email", Value::str("ada@example.com")),
        ("password", Value::str("correct horse")),
    ])));
    assert_eq!(response.status, 200, "login failed");
    body_of(&response)
        .get("token")
        .and_then(|v| v.as_str())
        .expect("a token")
        .to_string()
}

fn authed(method: &str, path: &str, token: &str) -> Request {
    Request::new(method, path).with_header("authorization", &format!("Bearer {token}"))
}

/// An app whose rules say what the tests need them to say.
fn make_app(api: &Api, token: &str, name: &str, rules: &str) -> String {
    let mut doc = AppDoc::empty(name);
    doc.config.acl.enabled = true;
    doc.config.acl.rules = mosql::parse_json(rules)
        .unwrap()
        .as_array()
        .unwrap()
        .clone();
    let response = api.handle(authed("POST", "/api/apps", token).with_json(doc.to_value()));
    assert_eq!(response.status, 201, "the app was made");
    body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

/// A key with the given scopes, limited to one app: its id and its
/// secret.
fn make_key(api: &Api, token: &str, name: &str, scopes: &[&str], app: &str) -> (String, String) {
    let body = obj(&[
        ("name", Value::str(name)),
        (
            "scopes",
            Value::Array(scopes.iter().map(|s| Value::str(*s)).collect()),
        ),
    ]);
    let response =
        api.handle(authed("POST", &format!("/api/apps/{app}/keys"), token).with_json(body));
    assert_eq!(response.status, 201, "the key was made");
    let body = body_of(&response);
    (
        body.get("key")
            .and_then(|k| k.get("id"))
            .and_then(|v| v.as_str())
            .expect("the id")
            .to_string(),
        body.get("secret")
            .and_then(|v| v.as_str())
            .expect("the secret")
            .to_string(),
    )
}

/// Put a row in, as the owner.
fn put(api: &Api, token: &str, app: &str, collection: &str, row: Value) {
    let response = api
        .handle(authed("POST", &format!("/api/apps/{app}/db/{collection}"), token).with_json(row));
    assert_eq!(response.status, 200, "the row went in");
}

/// The rows a caller can see.
fn visible(api: &Api, token: &str, app: &str, collection: &str) -> Vec<String> {
    let response = api.handle(authed(
        "GET",
        &format!("/api/apps/{app}/db/{collection}"),
        token,
    ));
    assert_eq!(response.status, 200, "the rows came back");
    let body = body_of(&response);
    let items = body.get("items").and_then(|v| v.as_array()).unwrap();
    items
        .iter()
        .map(|row| {
            row.get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string()
        })
        .collect()
}

#[test]
fn a_rule_hides_the_rows_it_does_not_allow() {
    let api = api();
    let token = token(&api);
    // Anyone may read a row that is public, and nobody may read one
    // that is not.
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"pub","permissions":["*:todos:list"],"check":{"public":true}}]"#,
    );
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("shared")),
            ("public", Value::Bool(true)),
        ]),
    );
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("private")),
            ("public", Value::Bool(false)),
        ]),
    );

    let (_id, key) = make_key(&api, &token, "reader", &["apps:read", "rows:read"], &app);
    let seen = visible(&api, &key, &app, "todos");
    assert_eq!(seen.len(), 1, "only the public row is visible");
}

#[test]
fn a_rule_without_a_match_hides_everything() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"none","permissions":["admin:todos:list"]}]"#,
    );
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("private"))]),
    );
    let (_id, key) = make_key(&api, &token, "reader", &["apps:read", "rows:read"], &app);
    assert!(visible(&api, &key, &app, "todos").is_empty());
}

#[test]
fn the_owner_is_above_the_rules() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"none","permissions":["user:todos:list"]}]"#,
    );
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("private"))]),
    );
    assert_eq!(visible(&api, &token, &app, "todos").len(), 1);
}

#[test]
fn a_rule_refuses_a_write() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"read","permissions":["user:todos:list"]}]"#,
    );
    let (_id, key) = make_key(
        &api,
        &token,
        "reader",
        &["apps:read", "rows:read", "rows:write"],
        &app,
    );
    // Reading is allowed.
    let response = api.handle(authed("GET", &format!("/api/apps/{app}/db/todos"), &key));
    assert_eq!(response.status, 200);

    // Writing is not: the rule says nothing about creating.
    let response = api.handle(
        authed("POST", &format!("/api/apps/{app}/db/todos"), &key)
            .with_json(obj(&[("title", Value::str("new"))])),
    );
    assert_eq!(response.status, 403, "the rules refused the row");
}

/// A rule's `result` says what the row may become.
///
/// The check is judged against the row before the change and the result
/// against the row after it, so a write that would make the row
/// something else is refused — and a write that keeps the promise is
/// allowed.
#[test]
fn a_result_says_what_the_row_may_become() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"close","permissions":["user:todos:update"],"result":{"done":true}}]"#,
    );
    let (key_id, key) = make_key(
        &api,
        &token,
        "editor",
        &["apps:read", "rows:read", "rows:write"],
        &app,
    );
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("open")),
            ("done", Value::Bool(false)),
            ("owner", Value::str(key_id.clone())),
        ]),
    );
    let rows = body_of(&api.handle(authed("GET", &format!("/api/apps/{app}/db/todos"), &token)));
    let id = rows
        .get("items")
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .find(|row| row.get("owner").and_then(|v| v.as_str()) == Some(key_id.as_str()))
        .and_then(|row| row.get("id").and_then(|v| v.as_str()))
        .expect("the row")
        .to_string();

    // The row may not stay open: the result says it must be done.
    let refused = api.handle(
        authed("PATCH", &format!("/api/apps/{app}/db/todos"), &key).with_json(obj(&[
            ("filter", obj(&[("id", Value::str(id.clone()))])),
            ("changes", obj(&[("done", Value::Bool(false))])),
        ])),
    );
    assert_eq!(refused.status, 403, "the result was broken");

    // The row may be closed: the result is satisfied.
    let allowed = api.handle(
        authed("PATCH", &format!("/api/apps/{app}/db/todos"), &key).with_json(obj(&[
            ("filter", obj(&[("id", Value::str(id.clone()))])),
            ("changes", obj(&[("done", Value::Bool(true))])),
        ])),
    );
    assert_eq!(allowed.status, 200, "the result was kept");
}

/// A field the rules close is not in the answer, and may not be
/// written.
#[test]
fn a_field_the_rules_close_is_closed() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"own","permissions":["user:todos:*"],"fields":{
             "secret":{"read":"never","write":"never"},
             "email":{"write":"never"}
           }}]"#,
    );
    let (_id, key) = make_key(
        &api,
        &token,
        "reader",
        &["apps:read", "rows:read", "rows:write"],
        &app,
    );
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("open")),
            ("secret", Value::str("hidden")),
            ("email", Value::str("a@example.com")),
        ]),
    );

    // The closed field is not in the answer.
    let rows = body_of(&api.handle(authed("GET", &format!("/api/apps/{app}/db/todos"), &key)));
    let row = &rows.get("items").and_then(|v| v.as_array()).unwrap()[0];
    assert_eq!(row.get("title").and_then(|v| v.as_str()), Some("open"));
    assert!(
        row.get("secret").is_none(),
        "the closed field is in the answer: {}",
        mosql::to_json(row)
    );
    assert_eq!(
        row.get("email").and_then(|v| v.as_str()),
        Some("a@example.com"),
        "a field closed for writing is still readable"
    );

    // The closed field may not be written.
    let refused = api.handle(
        authed("POST", &format!("/api/apps/{app}/db/todos"), &key).with_json(obj(&[
            ("title", Value::str("new")),
            ("secret", Value::str("x")),
        ])),
    );
    assert_eq!(refused.status, 400, "the closed field was written");

    // A field that is not closed may be written.
    let allowed = api.handle(
        authed("POST", &format!("/api/apps/{app}/db/todos"), &key)
            .with_json(obj(&[("title", Value::str("new"))])),
    );
    assert_eq!(allowed.status, 200, "the open field was refused");
}

/// When several rules speak about one field, the strictest wins.
#[test]
fn the_strictest_rule_about_a_field_wins() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"open","permissions":["user:todos:*"],"fields":{"secret":"everyone"}},
            {"id":"closed","permissions":["user:todos:*"],"fields":{"secret":"never"}}]"#,
    );
    let (_id, key) = make_key(&api, &token, "reader", &["apps:read", "rows:read"], &app);
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("open")),
            ("secret", Value::str("hidden")),
        ]),
    );
    let rows = body_of(&api.handle(authed("GET", &format!("/api/apps/{app}/db/todos"), &key)));
    let row = &rows.get("items").and_then(|v| v.as_array()).unwrap()[0];
    assert!(
        row.get("secret").is_none(),
        "the closed field is in the answer: {}",
        mosql::to_json(row)
    );
}

#[test]
fn a_rule_says_whose_rows_may_be_changed() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"own","permissions":["user:todos:update"],"check":{"owner":"{{user}}"}}]"#,
    );
    let (key_id, key) = make_key(
        &api,
        &token,
        "editor",
        &["apps:read", "rows:read", "rows:write"],
        &app,
    );
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("mine")),
            ("owner", Value::str(key_id.clone())),
        ]),
    );
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("yours")),
            ("owner", Value::str("key-2")),
        ]),
    );
    // The key's own row may be changed.
    let mine = body_of(&api.handle(authed("GET", &format!("/api/apps/{app}/db/todos"), &token)));
    let id = mine
        .get("items")
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .find(|row| row.get("owner").and_then(|v| v.as_str()) == Some(key_id.as_str()))
        .and_then(|row| row.get("id").and_then(|v| v.as_str()))
        .unwrap()
        .to_string();
    let response = api.handle(
        authed("PATCH", &format!("/api/apps/{app}/db/todos"), &key).with_json(obj(&[
            ("filter", obj(&[("id", Value::str(id.clone()))])),
            ("changes", obj(&[("title", Value::str("changed"))])),
        ])),
    );
    assert_eq!(response.status, 200, "the key changed its own row");

    // The other one may not: it looks as if it is not there.
    let other = body_of(&api.handle(authed("GET", &format!("/api/apps/{app}/db/todos"), &token)));
    let other_id = other
        .get("items")
        .and_then(|v| v.as_array())
        .unwrap()
        .iter()
        .find(|row| row.get("owner").and_then(|v| v.as_str()) == Some("key-2"))
        .and_then(|row| row.get("id").and_then(|v| v.as_str()))
        .unwrap()
        .to_string();
    let response = api.handle(
        authed("PATCH", &format!("/api/apps/{app}/db/todos"), &key).with_json(obj(&[
            ("filter", obj(&[("id", Value::str(other_id))])),
            ("changes", obj(&[("title", Value::str("changed"))])),
        ])),
    );
    assert_eq!(response.status, 404, "the other row is out of reach");
}

/// A request for one row of an app, over the runtime API.
fn runtime(method: &str, app: &str, collection: &str, id: &str, token: &str) -> Request {
    authed(method, &format!("/api/v1/{collection}/{id}"), token).with_header(APP, app)
}

/// A row, put in as the owner, with its id.
fn put_row(api: &Api, token: &str, app: &str, collection: &str, row: Value) -> String {
    let response = api
        .handle(authed("POST", &format!("/api/apps/{app}/db/{collection}"), token).with_json(row));
    assert_eq!(response.status, 200, "the row went in");
    body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

/// A replacement is judged by the same rules a change is judged by: the
/// row as it is, and the row as it will be.
#[test]
fn a_replacement_is_judged_by_the_result() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"close","permissions":["user:todos:update"],"result":{"done":true}}]"#,
    );
    let (_id, key) = make_key(
        &api,
        &token,
        "editor",
        &["apps:read", "rows:read", "rows:write"],
        &app,
    );
    let id = put_row(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("open")),
            ("done", Value::Bool(false)),
        ]),
    );

    // The row may not stay open: the result says it must be done, and
    // the row as it will be is judged against it.
    let refused = api.handle(
        runtime("PUT", &app, "todos", &id, &key).with_json(obj(&[
            ("title", Value::str("still open")),
            ("done", Value::Bool(false)),
        ])),
    );
    assert_eq!(refused.status, 403, "the result was broken");

    // The row may be closed: the result is satisfied.
    let allowed = api.handle(
        runtime("PUT", &app, "todos", &id, &key).with_json(obj(&[
            ("title", Value::str("closed")),
            ("done", Value::Bool(true)),
        ])),
    );
    assert_eq!(allowed.status, 200, "the result was kept");
}

/// A field the rules close may not be written, and a replacement that
/// leaves it out writes it as well: it writes the row without it.
#[test]
fn a_replacement_may_not_write_a_closed_field() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"own","permissions":["user:todos:*"],"fields":{"secret":{"write":"never"}}}]"#,
    );
    let (_id, key) = make_key(
        &api,
        &token,
        "reader",
        &["apps:read", "rows:read", "rows:write"],
        &app,
    );
    let id = put_row(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("open")),
            ("secret", Value::str("hidden")),
        ]),
    );

    // Writing the closed field is refused.
    let refused = api.handle(
        runtime("PUT", &app, "todos", &id, &key).with_json(obj(&[
            ("title", Value::str("new")),
            ("secret", Value::str("x")),
        ])),
    );
    assert_eq!(refused.status, 400, "the closed field was written");

    // And so is taking it away.
    let refused = api.handle(
        runtime("PUT", &app, "todos", &id, &key).with_json(obj(&[("title", Value::str("new"))])),
    );
    assert_eq!(refused.status, 400, "the closed field was taken away");
}

/// A row the rules refuse looks like a row that is not there.
#[test]
fn a_row_out_of_reach_cannot_be_replaced() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "todos",
        r#"[{"id":"own","permissions":["user:todos:update"],"check":{"owner":"{{user}}"}}]"#,
    );
    let (_id, key) = make_key(
        &api,
        &token,
        "editor",
        &["apps:read", "rows:read", "rows:write"],
        &app,
    );
    let id = put_row(
        &api,
        &token,
        &app,
        "todos",
        obj(&[
            ("title", Value::str("theirs")),
            ("owner", Value::str("somebody-else")),
        ]),
    );
    let refused = api.handle(
        runtime("PUT", &app, "todos", &id, &key)
            .with_json(obj(&[("title", Value::str("mine now"))])),
    );
    assert_eq!(refused.status, 404, "the row is out of reach");
}

#[test]
fn an_app_with_no_rules_is_untouched() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos", "[]");
    put(
        &api,
        &token,
        &app,
        "todos",
        obj(&[("title", Value::str("open"))]),
    );
    let (_id, key) = make_key(&api, &token, "reader", &["apps:read", "rows:read"], &app);
    assert_eq!(visible(&api, &key, &app, "todos").len(), 1);
}

/// A check is a Mongo-style filter, and it may use the twelve
/// operators the specification names.
///
/// The evaluator is the one the JavaScript services use, so `$eq`,
/// `$and` and the rest mean here what they mean there.
#[test]
fn a_check_may_use_the_mongo_operators() {
    let api = api();
    let token = token(&api);
    let app = make_app(
        &api,
        &token,
        "notes",
        r#"[
          {"id":"eq","permissions":["*:notes:list"],"check":{"kind":{"$eq":"book"}}},
          {"id":"and","permissions":["*:notes:list"],
           "check":{"$and":[{"kind":{"$eq":"film"}},{"owner":"{{user}}"}]}},
          {"id":"exists","permissions":["*:notes:update"],"check":{"tag":{"$exists":true}}},
          {"id":"in","permissions":["*:notes:delete"],"check":{"kind":{"$in":["book"]}}}
        ]"#,
    );
    let (key, secret) = make_key(
        &api,
        &token,
        "reader",
        &["apps:read", "rows:read", "rows:write"],
        &app,
    );

    // Three rows: a book, a film of the caller's own, and a film of
    // somebody else's.
    let book = body_of(&api.handle(
        authed("POST", &format!("/api/apps/{app}/db/notes"), &token).with_json(obj(&[
            ("kind", Value::str("book")),
            ("owner", Value::str(key.as_str())),
            ("tag", Value::str("t")),
        ])),
    ));
    let book_id = book.get("id").and_then(|v| v.as_str()).unwrap().to_string();
    let mine = body_of(&api.handle(
        authed("POST", &format!("/api/apps/{app}/db/notes"), &token).with_json(obj(&[
            ("kind", Value::str("film")),
            ("owner", Value::str(key.as_str())),
        ])),
    ));
    let mine_id = mine.get("id").and_then(|v| v.as_str()).unwrap().to_string();
    let theirs = body_of(&api.handle(
        authed("POST", &format!("/api/apps/{app}/db/notes"), &token).with_json(obj(&[
            ("kind", Value::str("film")),
            ("owner", Value::str("somebody-else")),
        ])),
    ));
    let theirs_id = theirs
        .get("id")
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();

    // `$eq` allows the book, and `$and` allows the caller's own film.
    // The third row is allowed by neither, because `$and` wants both of
    // its clauses and the row is somebody else's.
    let seen = visible(&api, &secret, &app, "notes");
    assert!(
        seen.contains(&book_id),
        "the $eq rule allows the book: {seen:?}"
    );
    assert!(
        seen.contains(&mine_id),
        "the $and rule allows the caller's own film: {seen:?}"
    );
    assert!(
        !seen.contains(&theirs_id),
        "the $and rule refuses somebody else's film: {seen:?}"
    );

    // `$exists` decides whether a row may be changed: the tagged one
    // may, the untagged one may not.
    let changed = api.handle(
        authed("PATCH", &format!("/api/apps/{app}/db/notes"), &secret).with_json(obj(&[
            ("filter", obj(&[("id", Value::str(book_id.clone()))])),
            ("changes", obj(&[("title", Value::str("changed"))])),
        ])),
    );
    assert_eq!(changed.status, 200, "the tagged row may be changed");
    let refused = api.handle(
        authed("PATCH", &format!("/api/apps/{app}/db/notes"), &secret).with_json(obj(&[
            ("filter", obj(&[("id", Value::str(mine_id.clone()))])),
            ("changes", obj(&[("title", Value::str("changed"))])),
        ])),
    );
    assert_eq!(refused.status, 404, "the untagged row may not");

    // `$in` decides whether a row may be removed: only a book.
    let removed = api.handle(
        authed("DELETE", &format!("/api/apps/{app}/db/notes"), &secret).with_json(obj(&[(
            "filter",
            obj(&[("id", Value::str(book_id.clone()))]),
        )])),
    );
    assert_eq!(removed.status, 200, "the $in rule allows the book");
    assert_eq!(
        body_of(&removed).get("removed").and_then(|v| v.as_f64()),
        Some(1.0),
        "the book went"
    );
    let refused = api.handle(
        authed("DELETE", &format!("/api/apps/{app}/db/notes"), &secret).with_json(obj(&[(
            "filter",
            obj(&[("id", Value::str(theirs_id.clone()))]),
        )])),
    );
    assert_eq!(refused.status, 200, "the answer is still an answer");
    assert_eq!(
        body_of(&refused).get("removed").and_then(|v| v.as_f64()),
        Some(0.0),
        "the $in rule refuses the film, so it stays"
    );
}

/// An app with no `schema` block is schemaless.
///
/// The schema is a promise the platform keeps about the rows that go
/// in — a row that does not fit its columns is refused — and not the
/// shape of the table. A collection nothing declares is made when the
/// first row arrives, and a field no column was declared for is kept.
#[test]
fn an_app_without_a_schema_is_schemaless() {
    let api = api();
    let token = token(&api);
    // `AppDoc::empty` has no schema block at all.
    let app = make_app(&api, &token, "notes", "[]");
    let response = api.handle(
        authed("POST", &format!("/api/apps/{app}/db/notes"), &token).with_json(obj(&[
            ("title", Value::str("a row")),
            ("anything", Value::str("goes")),
        ])),
    );
    assert_eq!(response.status, 200, "the row went in");
    let body = body_of(&response);
    assert_eq!(
        body.get("anything").and_then(|v| v.as_str()),
        Some("goes"),
        "the undeclared field was kept: {}",
        mosql::to_json(&body)
    );
    // And it comes back as it went in.
    let rows = body_of(&api.handle(authed("GET", &format!("/api/apps/{app}/db/notes"), &token)));
    let items = rows.get("items").and_then(|v| v.as_array()).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(
        items[0].get("anything").and_then(|v| v.as_str()),
        Some("goes")
    );
}
