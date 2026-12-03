//! The change plan, kept: a proposal written down, looked at, and
//! applied later.
//!
//! A plan is not an apply. It says what an apply would change, it is
//! kept, and it changes nothing until somebody applies it. A plan
//! holds the configuration as the world sees it: a secret is never in
//! it, and a reference to a secret stays the reference it is.

mod common;

#[cfg(feature = "native")]
use std::sync::Arc;

#[cfg(feature = "native")]
use common::platform::{body_of, obj, request, service, token};
#[cfg(feature = "native")]
use mosql::Value;
#[cfg(feature = "native")]
use nanobase::config::Secrets;
#[cfg(feature = "native")]
use nanobase::{Api, AppDoc, DatabaseConfig};

/// The API, with a source of secrets for the plans that point at one,
/// and a way to try a database.
#[cfg(feature = "native")]
fn api() -> Api {
    Api::new(service())
        .with_secrets(Secrets::from_pairs([(
            "SECRET_DATA_DB_URL",
            "postgres://user:pw@host/db",
        )]))
        .with_db_tester(Arc::new(tester))
}

/// The tester: a database that answers, and one that does not.
///
/// The URL says which. A URL with "unreachable" in it is a database
/// that is not there, and the tester says so — with the URL it was
/// given, because that is what a driver does, and the platform is the
/// one that has to take the password out of the answer.
#[cfg(feature = "native")]
fn tester(_app: &str, config: &DatabaseConfig) -> Result<Vec<String>, String> {
    let url = config.url.clone().unwrap_or_default();
    if url.contains("unreachable") {
        return Err(format!("could not connect to {url}"));
    }
    Ok(vec!["todos".to_string()])
}

/// An app, and the owner's token.
#[cfg(feature = "native")]
fn make_app(api: &Api, token: &str, name: &str) -> String {
    let doc = AppDoc::empty(name);
    let response = api.handle(request("POST", "/api/apps", "", token).with_json(doc.to_value()));
    assert_eq!(response.status, 201, "the app was made");
    body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string()
}

/// The configuration of an app, as the world sees it.
#[cfg(feature = "native")]
fn config_of(api: &Api, app: &str, token: &str) -> Value {
    let response = api.handle(request("GET", "/api/v1/management/config", app, token));
    assert_eq!(response.status, 200);
    body_of(&response)
}

/// The revisions of an app, newest first.
#[cfg(feature = "native")]
fn revisions_of(api: &Api, app: &str, token: &str) -> Vec<Value> {
    let response = api.handle(request(
        "GET",
        "/api/v1/management/config-versions",
        app,
        token,
    ));
    assert_eq!(response.status, 200);
    body_of(&response)
        .get("revisions")
        .and_then(|v| v.as_array())
        .expect("the revisions")
        .clone()
}

/// The change plans of an app, newest first.
#[cfg(feature = "native")]
fn plans_of(api: &Api, app: &str, token: &str) -> Vec<Value> {
    let response = api.handle(request(
        "GET",
        "/api/v1/management/config-plans",
        app,
        token,
    ));
    assert_eq!(response.status, 200);
    body_of(&response)
        .get("plans")
        .and_then(|v| v.as_array())
        .expect("the plans")
        .clone()
}

/// A configuration with a database in it.
#[cfg(feature = "native")]
fn database_config(kind: &str, url: &str) -> Value {
    obj(&[(
        "database",
        obj(&[("type", Value::str(kind)), ("url", Value::str(url))]),
    )])
}

/// A plan, made and returned.
#[cfg(feature = "native")]
fn make_plan(api: &Api, app: &str, token: &str, config: Value) -> Value {
    let response = api
        .handle(request("POST", "/api/v1/management/config-plans", app, token).with_json(config));
    assert_eq!(response.status, 201, "the plan was made");
    body_of(&response)
}

// ----------------------------------------------------------------- the plan ---

#[cfg(feature = "native")]
#[test]
fn a_plan_is_written_down_and_changes_nothing() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let plan = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "postgres://db.example.com/todos"),
    );
    assert!(
        plan.get("id")
            .and_then(|v| v.as_str())
            .is_some_and(|id| id.starts_with("plan_")),
        "the plan has an id of its own: {plan:?}"
    );
    assert_eq!(
        plan.get("status").and_then(|v| v.as_str()),
        Some("pending"),
        "the plan is waiting: {plan:?}"
    );
    assert_eq!(
        plan.get("stale").and_then(|v| v.as_bool()),
        Some(false),
        "a plan that was just made is not stale: {plan:?}"
    );
    assert_eq!(
        plan.get("summary").and_then(|v| v.as_str()),
        Some("the database changed"),
        "the plan says what it is about: {plan:?}"
    );
    let services = plan
        .get("services")
        .and_then(|v| v.as_array())
        .expect("the services");
    assert_eq!(services.len(), 1);
    assert_eq!(services[0].as_str(), Some("database"));
    let changes = plan
        .get("changes")
        .and_then(|v| v.as_array())
        .expect("the changes");
    let paths: Vec<&str> = changes
        .iter()
        .filter_map(|change| change.get("path").and_then(|v| v.as_str()))
        .collect();
    assert!(
        paths.contains(&"config.database.type"),
        "the plan names the field: {paths:?}"
    );

    // And nothing was applied: a plan is a question, not a change.
    let config = config_of(&api, &app, &token);
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        Some("sqlite"),
        "the plan changed nothing: {config:?}"
    );
    assert!(
        revisions_of(&api, &app, &token).is_empty(),
        "and it recorded nothing"
    );
}

#[cfg(feature = "native")]
#[test]
fn the_plans_are_listed_newest_first() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let first = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "postgres://db.example.com/todos"),
    );
    let second = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "postgres://db.example.com/other"),
    );

    let plans = plans_of(&api, &app, &token);
    assert_eq!(plans.len(), 2, "two plans: {plans:?}");
    assert_eq!(
        plans[0].get("id").and_then(|v| v.as_str()),
        second.get("id").and_then(|v| v.as_str()),
        "the newest is first"
    );
    assert_eq!(
        plans[1].get("id").and_then(|v| v.as_str()),
        first.get("id").and_then(|v| v.as_str())
    );
}

#[cfg(feature = "native")]
#[test]
fn a_plan_is_read_back_with_the_configuration_it_proposes() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let plan = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "postgres://db.example.com/todos"),
    );
    let id = plan.get("id").and_then(|v| v.as_str()).expect("an id");

    let response = api.handle(request(
        "GET",
        &format!("/api/v1/management/config-plans/{id}"),
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(
        body.get("config")
            .and_then(|c| c.get("database"))
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        Some("postgres"),
        "the plan holds the configuration it proposes: {body:?}"
    );
}

#[cfg(feature = "native")]
#[test]
fn a_plan_of_one_application_is_not_anothers() {
    let api = api();
    let token = token(&api);
    let one = make_app(&api, &token, "todos");
    let two = make_app(&api, &token, "notes");
    let plan = make_plan(
        &api,
        &one,
        &token,
        database_config("postgres", "postgres://db.example.com/todos"),
    );
    let id = plan.get("id").and_then(|v| v.as_str()).expect("an id");

    // The other application may not read it.
    let response = api.handle(request(
        "GET",
        &format!("/api/v1/management/config-plans/{id}"),
        &two,
        &token,
    ));
    assert_eq!(response.status, 404, "the plan is not there: {response:?}");

    // Nor may it apply it.
    let response = api.handle(request(
        "POST",
        &format!("/api/v1/management/config-plans/{id}/apply"),
        &two,
        &token,
    ));
    assert_eq!(response.status, 404, "the plan is not there: {response:?}");

    // And the other application has no plans of its own.
    assert!(plans_of(&api, &two, &token).is_empty());
}

// ----------------------------------------------------------------- the apply ---

#[cfg(feature = "native")]
#[test]
fn applying_a_plan_makes_the_change_and_records_it() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let plan = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "postgres://db.example.com/todos"),
    );
    let id = plan.get("id").and_then(|v| v.as_str()).expect("an id");

    let response = api.handle(request(
        "POST",
        &format!("/api/v1/management/config-plans/{id}/apply"),
        &app,
        &token,
    ));
    assert_eq!(response.status, 200, "the plan was applied: {response:?}");
    let body = body_of(&response);
    let revision = body.get("revision").expect("the revision");
    assert_eq!(
        revision.get("status").and_then(|v| v.as_str()),
        Some("applied"),
        "the revision says what happened: {revision:?}"
    );

    // The configuration in force is the one the plan proposed.
    let config = config_of(&api, &app, &token);
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("type"))
            .and_then(|v| v.as_str()),
        Some("postgres"),
        "the change was made: {config:?}"
    );

    // And it is in the history.
    let revisions = revisions_of(&api, &app, &token);
    assert_eq!(revisions.len(), 1, "one revision: {revisions:?}");

    // The plan says it has been applied, and names the revision.
    let plans = plans_of(&api, &app, &token);
    assert_eq!(plans.len(), 1);
    assert_eq!(
        plans[0].get("status").and_then(|v| v.as_str()),
        Some("applied"),
        "the plan knows it was applied: {plans:?}"
    );
    assert_eq!(
        plans[0].get("revision").and_then(|v| v.as_str()),
        revision.get("id").and_then(|v| v.as_str()),
        "the plan names the revision it made: {plans:?}"
    );
}

#[cfg(feature = "native")]
#[test]
fn a_plan_cannot_be_applied_twice() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let plan = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "postgres://db.example.com/todos"),
    );
    let id = plan.get("id").and_then(|v| v.as_str()).expect("an id");

    let first = api.handle(request(
        "POST",
        &format!("/api/v1/management/config-plans/{id}/apply"),
        &app,
        &token,
    ));
    assert_eq!(first.status, 200);
    let second = api.handle(request(
        "POST",
        &format!("/api/v1/management/config-plans/{id}/apply"),
        &app,
        &token,
    ));
    assert_eq!(second.status, 409, "a plan is applied once: {second:?}");
    assert_eq!(
        revisions_of(&api, &app, &token).len(),
        1,
        "and it is recorded once"
    );
}

#[cfg(feature = "native")]
#[test]
fn a_plan_that_has_gone_stale_is_not_applied() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let plan = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "postgres://db.example.com/todos"),
    );
    let id = plan.get("id").and_then(|v| v.as_str()).expect("an id");

    // Somebody else applies something else: the configuration in force
    // has moved on, and the plan is about one that is no longer there.
    let response = api.handle(
        request("PUT", "/api/v1/management/config", &app, &token).with_json(database_config(
            "postgres",
            "postgres://db.example.com/other",
        )),
    );
    assert_eq!(response.status, 200);

    let plans = plans_of(&api, &app, &token);
    assert_eq!(
        plans[0].get("stale").and_then(|v| v.as_bool()),
        Some(true),
        "the plan says it has gone stale: {plans:?}"
    );

    let response = api.handle(request(
        "POST",
        &format!("/api/v1/management/config-plans/{id}/apply"),
        &app,
        &token,
    ));
    assert_eq!(
        response.status, 409,
        "a stale plan is not applied: {response:?}"
    );
    let config = config_of(&api, &app, &token);
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("url"))
            .and_then(|v| v.as_str()),
        Some("postgres://db.example.com/other"),
        "and nothing was changed: {config:?}"
    );
}

// ------------------------------------------------------------- the refusals ---

#[cfg(feature = "native")]
#[test]
fn a_plan_of_a_configuration_that_does_not_pass_is_a_refusal() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(
        request("POST", "/api/v1/management/config-plans", &app, &token)
            .with_json(obj(&[("storage", obj(&[("type", Value::str("ftp"))]))])),
    );
    assert_eq!(response.status, 422, "the configuration is not valid");
    let body = body_of(&response);
    assert_eq!(body.get("valid").and_then(|v| v.as_bool()), Some(false));
    assert!(
        body.get("errors")
            .and_then(|e| e.get("config.storage.type"))
            .is_some(),
        "the refusal names the field: {body:?}"
    );
    assert!(
        plans_of(&api, &app, &token).is_empty(),
        "and no plan was written down"
    );
}

#[cfg(feature = "native")]
#[test]
fn a_plan_holds_no_secret() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    // A password in a URL is a secret, and a plan cannot hold one.
    // This one is not the password the platform already holds for the
    // application: the proposal *changes* the secret, and a plan that
    // cannot be applied without a secret it does not hold is not a
    // plan.
    let response = api.handle(
        request("POST", "/api/v1/management/config-plans", &app, &token).with_json(
            database_config("postgres", "postgres://someone:else@db.example.com/db"),
        ),
    );
    assert_eq!(response.status, 422, "a plan holds no secret: {response:?}");
    let body = body_of(&response);
    let message = body
        .get("errors")
        .and_then(|e| e.get("config.database.url"))
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    assert!(
        message.contains("no secret"),
        "the refusal says why: {body:?}"
    );
    assert!(
        plans_of(&api, &app, &token).is_empty(),
        "and no plan was written down"
    );
}

/// A secret the application already holds is not a change, so a plan
/// may say it again — and the plan still holds no secret.
#[cfg(feature = "native")]
#[test]
fn a_plan_holds_no_secret_the_application_already_has() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    // The application is given credentials of its own.
    let credentials = obj(&[(
        "database",
        obj(&[
            ("type", Value::str("postgres")),
            (
                "url",
                Value::str("postgres://ada:hunter2@db.example.com/todos"),
            ),
            ("token", Value::str("s3cret")),
        ]),
    )]);
    let response = api.handle(
        request("PUT", "/api/v1/management/config", &app, &token).with_json(credentials.clone()),
    );
    assert_eq!(response.status, 200, "the configuration was applied");

    // A plan that says the same thing changes nothing, so it is kept.
    let response = api.handle(
        request("POST", "/api/v1/management/config-plans", &app, &token).with_json(credentials),
    );
    assert_eq!(response.status, 201, "the plan was made: {response:?}");
    let id = body_of(&response)
        .get("id")
        .and_then(|v| v.as_str())
        .expect("an id")
        .to_string();

    // And the plan that is kept holds no secret: neither the password
    // nor the token is in it, and it was read back from the store.
    let response = api.handle(request(
        "GET",
        &format!("/api/v1/management/config-plans/{id}"),
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let raw = String::from_utf8(response.body.clone()).unwrap();
    assert!(!raw.contains("hunter2"), "the password is not in the plan");
    assert!(!raw.contains("s3cret"), "the token is not in the plan");
}

/// The check answers two questions, and it answers them apart.
#[cfg(feature = "native")]
#[test]
fn a_check_says_whether_the_database_answers() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    // A database that answers.
    let response = api.handle(
        request("POST", "/api/v1/management/config/check", &app, &token).with_json(
            database_config("postgres", "postgres://db.example.com/todos"),
        ),
    );
    assert_eq!(response.status, 200, "the check was made: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("valid").and_then(|v| v.as_bool()),
        Some(true),
        "the configuration is valid: {body:?}"
    );
    let checks = body
        .get("checks")
        .and_then(|v| v.as_array())
        .expect("the checks");
    assert_eq!(checks.len(), 1, "the database was checked: {body:?}");
    assert_eq!(
        checks[0].get("service").and_then(|v| v.as_str()),
        Some("database")
    );
    assert_eq!(
        checks[0].get("ok").and_then(|v| v.as_bool()),
        Some(true),
        "and it answered: {body:?}"
    );

    // A database that does not answer. The configuration is still
    // valid — the two questions are apart — and the answer says which
    // one failed.
    let response = api.handle(
        request("POST", "/api/v1/management/config/check", &app, &token).with_json(
            database_config(
                "postgres",
                "postgres://ada:hunter2@unreachable.example.com/db",
            ),
        ),
    );
    assert_eq!(response.status, 200, "the check was made: {response:?}");
    let body = body_of(&response);
    assert_eq!(
        body.get("valid").and_then(|v| v.as_bool()),
        Some(true),
        "the configuration is still valid: {body:?}"
    );
    let checks = body
        .get("checks")
        .and_then(|v| v.as_array())
        .expect("the checks");
    assert_eq!(
        checks[0].get("ok").and_then(|v| v.as_bool()),
        Some(false),
        "the database did not answer: {body:?}"
    );
    let detail = checks[0]
        .get("detail")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    assert!(
        !detail.contains("hunter2"),
        "the password is not in it: {detail}"
    );
    assert!(
        detail.contains("unreachable.example.com"),
        "the host is: {detail}"
    );
}

/// A configuration that does not pass is refused, and nothing was
/// checked: there was nothing to connect to.
#[cfg(feature = "native")]
#[test]
fn a_check_of_a_configuration_that_does_not_pass_is_a_refusal() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let response = api.handle(
        request("POST", "/api/v1/management/config/check", &app, &token)
            .with_json(obj(&[("storage", obj(&[("type", Value::str("ftp"))]))])),
    );
    assert_eq!(response.status, 422, "the configuration is not valid");
    let body = body_of(&response);
    assert_eq!(body.get("valid").and_then(|v| v.as_bool()), Some(false));
    assert!(
        body.get("errors")
            .and_then(|e| e.get("config.storage.type"))
            .is_some(),
        "the refusal names the field: {body:?}"
    );
    assert_eq!(
        body.get("checks")
            .and_then(|v| v.as_array())
            .map(|l| l.len()),
        Some(0),
        "and nothing was checked: {body:?}"
    );
}

/// A plan records what answered when it was made.
#[cfg(feature = "native")]
#[test]
fn a_plan_records_what_answered() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let plan = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "postgres://db.example.com/todos"),
    );
    let checks = plan
        .get("checks")
        .and_then(|v| v.as_array())
        .expect("the checks");
    assert_eq!(checks.len(), 1, "the database was checked: {plan:?}");
    assert_eq!(
        checks[0].get("ok").and_then(|v| v.as_bool()),
        Some(true),
        "and it answered: {plan:?}"
    );
}

/// A plan whose database does not answer is still a plan: the check is
/// reported, not enforced. A proposal that points at a database that is
/// not there is exactly the proposal somebody needs to argue about.
#[cfg(feature = "native")]
#[test]
fn a_plan_whose_database_does_not_answer_is_still_a_plan() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");

    let plan = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "postgres://unreachable.example.com/db"),
    );
    assert_eq!(
        plan.get("status").and_then(|v| v.as_str()),
        Some("pending"),
        "the plan was kept: {plan:?}"
    );
    let checks = plan
        .get("checks")
        .and_then(|v| v.as_array())
        .expect("the checks");
    assert_eq!(
        checks[0].get("ok").and_then(|v| v.as_bool()),
        Some(false),
        "and the check says so: {plan:?}"
    );
}

#[cfg(feature = "native")]
#[test]
fn a_plan_may_point_at_a_secret() {
    let api = api();
    let token = token(&api);
    let app = make_app(&api, &token, "todos");
    let plan = make_plan(
        &api,
        &app,
        &token,
        database_config("postgres", "${SECRET_DATA_DB_URL}"),
    );
    let id = plan.get("id").and_then(|v| v.as_str()).expect("an id");

    // The plan holds the reference, not the value: a reference names a
    // secret and is not one.
    let response = api.handle(request(
        "GET",
        &format!("/api/v1/management/config-plans/{id}"),
        &app,
        &token,
    ));
    assert_eq!(response.status, 200);
    let body = body_of(&response);
    assert_eq!(
        body.get("config")
            .and_then(|c| c.get("database"))
            .and_then(|d| d.get("url"))
            .and_then(|v| v.as_str()),
        Some("${SECRET_DATA_DB_URL}"),
        "the plan holds the reference: {body:?}"
    );

    // And the apply resolves it.
    let response = api.handle(request(
        "POST",
        &format!("/api/v1/management/config-plans/{id}/apply"),
        &app,
        &token,
    ));
    assert_eq!(response.status, 200, "the plan was applied: {response:?}");
    let config = config_of(&api, &app, &token);
    assert_eq!(
        config
            .get("database")
            .and_then(|d| d.get("url"))
            .and_then(|v| v.as_str()),
        Some("postgres://host/db"),
        "the secret was resolved, and the world does not see it: {config:?}"
    );
}
