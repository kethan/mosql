//! The outbound webhooks, in a Worker.
//!
//! The host decides when the news is carried — a queue, a trigger, a
//! scheduled task — and the Worker does the carrying: it signs the
//! payload and asks the host's `fetch` to send it. This test plays the
//! part of the host and checks that the request the Worker asked for is
//! the one a receiver expects.

use mosql::Value;
use mosql_worker::{
    mosql_worker_alloc, mosql_worker_free, mosql_worker_init, mosql_worker_resume,
    mosql_worker_run, mosql_worker_take,
};

/// The statuses the module answers with.
const DONE: i32 = 0;
const ASK: i32 = 1;

/// The module is one per process, and it is driven through globals, so
/// the tests that drive it take turns.
static MODULE: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The key the deployment is signed with.
const SECRET: &str = "a secret of at least thirty-two bytes";

/// Read what the module last said.
fn read() -> String {
    let length = mosql_worker_alloc(4) as *mut u32;
    let pointer = unsafe { mosql_worker_take(length) };
    let size = unsafe { std::ptr::read(length) };
    let text = if size == 0 {
        String::new()
    } else {
        let bytes = unsafe { std::slice::from_raw_parts(pointer, size as u32 as usize) };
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

/// The requests the engine asked the host to make.
#[derive(Default)]
struct Host {
    fetched: Vec<String>,
    bodies: Vec<String>,
    headers: Vec<Vec<Value>>,
}

/// Answer the engine's question, the way the Worker script does.
fn answer(host: &mut Host, op: &Value) -> Value {
    let mut answer = mosql::Object::new();
    let kind = op.get("kind").and_then(|v| v.as_str()).unwrap_or("");
    match kind {
        "fetch" => {
            let url = op.get("url").and_then(|v| v.as_str()).unwrap_or("");
            let body = op.get("body").and_then(|v| v.as_str()).unwrap_or("");
            host.fetched.push(url.to_string());
            host.bodies.push(body.to_string());
            if let Some(headers) = op.get("headers").and_then(|v| v.as_array()) {
                host.headers.push(headers.clone());
            }
            answer.set("status", Value::Int(200));
            answer.set("body", Value::str("{}"));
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

/// A deployment with one webhook.
fn config() -> Value {
    let mut config = mosql::Object::new();
    config.set("baseUrl", Value::str("https://auth.test"));
    config.set("secret", Value::str(SECRET));
    let mut webhooks = mosql::Object::new();
    webhooks.set("enabled", Value::Bool(true));
    let mut endpoint = mosql::Object::new();
    endpoint.set("id", Value::str("primary"));
    endpoint.set("url", Value::str("https://example.com/hook"));
    endpoint.set("secret", Value::str("hook-secret"));
    endpoint.set("signature", Value::str("standard"));
    webhooks.set("endpoints", Value::Array(vec![Value::Object(endpoint)]));
    config.set("webhooks", Value::Object(webhooks));
    Value::Object(config)
}

/// A request to the delivery route.
fn delivery_request(token: &str, body: &str) -> String {
    format!(
        r#"{{"method":"POST","path":"/_nanobase/webhooks/deliver","headers":[["authorization","Bearer {token}"],["content-type","application/json"]],"body":{}}}"#,
        mosql::to_json(&Value::str(body))
    )
}

/// The engine is one per module, and the module is one per process: the
/// deployment is started once, and every request below is made against
/// it.
#[test]
fn the_host_asks_for_a_delivery_and_the_worker_carries_it() {
    let _turn = MODULE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (status, text) = call(mosql_worker_init, &mosql::to_json(&config()));
    assert_eq!(status, DONE, "the engine did not start: {text}");

    let mut host = Host::default();
    let body = r#"{"event":"record.created","app":"todos","data":{"title":"write the tests"},"at":1700000000}"#;
    let (status, text) = run(&mut host, &delivery_request(SECRET, body));
    assert_eq!(status, DONE, "{text}");

    assert_eq!(host.fetched.len(), 1, "the worker asked for one fetch");
    assert_eq!(host.fetched[0], "https://example.com/hook");
    assert!(
        host.bodies[0].contains("\"type\":\"record.created\""),
        "{}",
        host.bodies[0]
    );
    assert!(
        host.bodies[0].contains("write the tests"),
        "{}",
        host.bodies[0]
    );

    // The signature is in the header the endpoint named.
    let headers = host.headers.first().expect("the headers");
    let signature = headers
        .iter()
        .filter_map(|pair| {
            let pair = pair.as_array()?;
            let name = pair.first()?.as_str()?;
            let value = pair.get(1)?.as_str()?;
            Some((name.to_string(), value.to_string()))
        })
        .find(|(name, _)| name == "x-nanobase-signature")
        .expect("the signature");
    assert!(
        signature.1.starts_with("t=1700000000,v1="),
        "{}",
        signature.1
    );

    // ---- and a caller that is not the host is refused -------------------
    let mut host = Host::default();
    let body = r#"{"event":"record.created","app":"todos"}"#;
    let (status, text) = run(&mut host, &delivery_request("not the key", body));
    assert_eq!(status, DONE, "{text}");
    assert!(host.fetched.is_empty(), "nothing was carried out");
    let answer = mosql::parse_json(&text).expect("json");
    assert_eq!(
        answer.get("status").and_then(|v| v.as_f64()),
        Some(401.0),
        "{text}"
    );
}

/// A change to a row, in the platform's own words.
#[test]
fn a_change_to_a_row_is_carried_as_the_event_the_platform_names() {
    let _turn = MODULE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (status, text) = call(mosql_worker_init, &mosql::to_json(&config()));
    assert_eq!(status, DONE, "the engine did not start: {text}");

    let mut host = Host::default();
    // The method is the service's own word for a change to a row, and
    // the Worker knows it as the platform knows it.
    let body = r#"{"method":"db.insert:notes","app":"todos","record":{"title":"write the tests"},"at":1700000000}"#;
    let (status, text) = run(&mut host, &delivery_request(SECRET, body));
    assert_eq!(status, DONE, "{text}");

    assert_eq!(host.fetched.len(), 1, "the worker asked for one fetch");
    assert!(
        host.bodies[0].contains("\"type\":\"record.created\""),
        "{}",
        host.bodies[0]
    );
    assert!(
        host.bodies[0].contains("write the tests"),
        "{}",
        host.bodies[0]
    );
}

#[test]
fn a_method_that_is_not_a_change_to_a_row_is_refused() {
    let _turn = MODULE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (status, text) = call(mosql_worker_init, &mosql::to_json(&config()));
    assert_eq!(status, DONE, "the engine did not start: {text}");

    let mut host = Host::default();
    let body = r#"{"method":"patch","app":"todos"}"#;
    let (status, text) = run(&mut host, &delivery_request(SECRET, body));
    assert_eq!(status, DONE, "{text}");
    assert!(host.fetched.is_empty(), "nothing was carried out");
    let answer = mosql::parse_json(&text).expect("json");
    assert_eq!(
        answer.get("status").and_then(|v| v.as_f64()),
        Some(400.0),
        "{text}"
    );
}

/// What was delivered is remembered, and the host may read it.
#[test]
fn what_was_delivered_is_remembered() {
    let _turn = MODULE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let (status, text) = call(mosql_worker_init, &mosql::to_json(&config()));
    assert_eq!(status, DONE, "the engine did not start: {text}");

    let mut host = Host::default();
    let body = r#"{"event":"record.deleted","app":"todos","data":{"id":"row_1"},"at":1700000000}"#;
    let (status, text) = run(&mut host, &delivery_request(SECRET, body));
    assert_eq!(status, DONE, "{text}");

    let request = format!(
        r#"{{"method":"GET","path":"/_nanobase/webhooks/deliveries","headers":[["authorization","Bearer {SECRET}"]]}}"#,
        SECRET = SECRET
    );
    let (status, text) = run(&mut host, &request);
    assert_eq!(status, DONE, "{text}");
    let answer = mosql::parse_json(&text).expect("json");
    assert_eq!(
        answer.get("status").and_then(|v| v.as_f64()),
        Some(200.0),
        "{text}"
    );
    // The answer the host reads is the module's envelope: the status,
    // the headers, and the body as a string.
    let body = answer
        .get("body")
        .and_then(|v| v.as_str())
        .expect("the body");
    let payload = mosql::parse_json(body).expect("json");
    let items = payload
        .get("items")
        .and_then(|v| v.as_array())
        .expect("the deliveries");
    assert!(
        items
            .iter()
            .any(|item| { item.get("event").and_then(|v| v.as_str()) == Some("record.deleted") }),
        "{body}"
    );

    // ---- and nobody else may read them --------------------------------
    let request = r#"{"method":"GET","path":"/_nanobase/webhooks/deliveries","headers":[["authorization","Bearer not the key"]]}"#;
    let (status, text) = run(&mut host, request);
    assert_eq!(status, DONE, "{text}");
    let answer = mosql::parse_json(&text).expect("json");
    assert_eq!(
        answer.get("status").and_then(|v| v.as_f64()),
        Some(401.0),
        "{text}"
    );
}

#[test]
fn a_deployment_without_webhooks_has_none() {
    let mut config = mosql::Object::new();
    config.set("baseUrl", Value::str("https://auth.test"));
    config.set("secret", Value::str(SECRET));
    // The engine is built directly here: the module's own engine is
    // the one with webhooks, and this is about a deployment without any.
    let engine = mosql_worker::engine::build(&Value::Object(config), mosql_worker::bus::Bus::new())
        .expect("the engine starts");
    assert!(engine.webhooks.is_empty());
    assert_eq!(engine.webhooks.len(), 0);
}
