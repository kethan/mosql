//! The capabilities, end to end.
//!
//! The Worker has three of them — a database, a cache and a bucket — and
//! each can be one of several things. This test checks the one that
//! changes the engine the most: a serverless database the engine speaks
//! to itself.
//!
//! When the deployment binds D1, the host runs the statements. When the
//! deployment names a serverless provider instead, the engine speaks that
//! provider's protocol and asks the host to carry the request — so what
//! the host sees is a `fetch`, not a `query`, and the body of that fetch
//! is the provider's own wire format.

use mosql::Value;
use mosql_worker::{
    mosql_worker_alloc, mosql_worker_free, mosql_worker_init, mosql_worker_resume,
    mosql_worker_run, mosql_worker_take,
};

/// The statuses the module answers with.
const DONE: i32 = 0;
const ASK: i32 = 1;

/// Read what the module last said.
fn read() -> String {
    let length = mosql_worker_alloc(4) as *mut u32;
    let pointer = unsafe { mosql_worker_take(length) };
    let size = unsafe { std::ptr::read(length) };
    let text = if size == 0 {
        String::new()
    } else {
        let bytes = unsafe { std::slice::from_raw_parts(pointer, size as usize) };
        String::from_utf8_lossy(bytes).into_owned()
    };
    unsafe { mosql_worker_free(length as *mut u8, 4) };
    text
}

/// Hand the module a string, and say what it said.
fn call(function: extern "C" fn(*const u8, u32) -> i32, text: &str) -> (i32, String) {
    let bytes = text.as_bytes();
    let pointer = mosql_worker_alloc(bytes.len() as u32);
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), pointer, bytes.len()) };
    let status = function(pointer, bytes.len() as u32);
    unsafe { mosql_worker_free(pointer, bytes.len() as u32) };
    (status, read())
}

/// The requests the engine made, and the questions it asked.
#[derive(Default)]
struct Host {
    /// The URLs the engine asked to be fetched.
    fetched: Vec<String>,
    /// The bodies of those fetches.
    bodies: Vec<String>,
}

/// Answer the engine's question, the way the Worker script does.
fn answer(host: &mut Host, op: &Value) -> Value {
    let mut answer = mosql::Object::new();
    let kind = op.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    match kind {
        "query" => {
            // The engine ran the statement itself: this deployment did
            // not ask for that.
            answer.set("error", Value::str("the engine ran a statement itself"));
        }
        "fetch" => {
            let url = op.get("url").and_then(|v| v.as_str()).unwrap_or("");
            let body = op.get("body").and_then(|v| v.as_str()).unwrap_or("");
            host.fetched.push(url.to_string());
            host.bodies.push(body.to_string());
            // Neon's answer: one entry per statement, with the rows it
            // produced. A statement that changed a row says so.
            let rows = if body.contains("INSERT") { 1 } else { 0 };
            answer.set("status", Value::Int(200));
            answer.set(
                "body",
                Value::str(format!(
                    r#"[{{"command":"SELECT","fields":[],"rows":[],"rowCount":{rows}}}]"#
                )),
            );
            answer.set("headers", Value::Array(Vec::new()));
        }
        other => {
            answer.set("error", Value::str(format!("unknown question: {other}")));
        }
    }
    Value::Object(answer)
}

/// Run one request through the module, answering as it goes.
fn run(host: &mut Host, request: &str) -> (i32, String) {
    let (status, text) = call(mosql_worker_run, request);
    let mut status = status;
    let mut text = text;
    let mut guard = 0;
    while status == ASK {
        guard += 1;
        assert!(guard < 100, "the engine is asking forever");
        let op = mosql::parse_json(&text).expect("the question is JSON");
        let reply = answer(host, &op);
        let next = call(mosql_worker_resume, &mosql::to_json(&reply));
        status = next.0;
        text = next.1;
    }
    (status, text)
}

/// A deployment whose sessions live in a serverless PostgreSQL.
#[test]
fn a_serverless_database_is_spoken_by_the_engine_itself() {
    // ---- the engine starts ---------------------------------------------
    let mut config = mosql::Object::new();
    config.set("baseUrl", Value::str("https://auth.test"));
    config.set(
        "secret",
        Value::str("a secret of at least thirty-two bytes"),
    );
    let mut database = mosql::Object::new();
    database.set("kind", Value::str("sql"));
    database.set(
        "url",
        Value::str("postgres://user:pass@ep-cool.us-east-2.aws.neon.tech/mydb"),
    );
    config.set("database", Value::Object(database));
    let (status, text) = call(mosql_worker_init, &mosql::to_json(&Value::Object(config)));
    assert_eq!(status, DONE, "the engine did not start: {text}");

    // ---- a sign-up, which writes to the database ------------------------
    let mut host = Host::default();
    let mut body = mosql::Object::new();
    body.set("email", Value::str("ada@example.com"));
    body.set("password", Value::str("correct-horse-battery"));
    body.set("name", Value::str("Ada"));
    let request = format!(
        r#"{{"method":"POST","path":"/api/auth/sign-up/email","headers":[["content-type","application/json"]],"body":{}}}"#,
        mosql::to_json(&Value::str(mosql::to_json(&Value::Object(body))))
    );
    let (status, text) = run(&mut host, &request);
    assert_eq!(status, DONE, "{text}");

    // ---- the host carried the requests, not the statements --------------
    assert!(!host.fetched.is_empty(), "the engine asked for a fetch");
    assert!(
        host.fetched[0].contains("neon.tech"),
        "the request went to the provider: {}",
        host.fetched[0]
    );

    // ---- and the statements are PostgreSQL's ---------------------------
    let statements: Vec<String> = host
        .bodies
        .iter()
        .filter_map(|body| {
            mosql::parse_json(body).ok().and_then(|value| {
                value
                    .get("query")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
            })
        })
        .collect();
    assert!(!statements.is_empty(), "the engine sent a statement");
    let lookup = statements
        .iter()
        .find(|sql| sql.contains("SELECT"))
        .expect("a lookup");
    assert!(
        lookup.contains("\"user\""),
        "PostgreSQL quotes with double quotes: {lookup}"
    );
    assert!(
        lookup.contains("$1"),
        "PostgreSQL numbers its parameters: {lookup}"
    );
}
