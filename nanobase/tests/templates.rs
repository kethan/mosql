//! The template gallery.
//!
//! The generator in [`config_matrix`](config_matrix.rs) walks a space of
//! app documents: engines, auth, rules, tables, storage, CORS, schemas,
//! rows and secrets, in every combination worth trying. The templates in
//! `templates/` are the useful corners of that space, written out so
//! that somebody can take one and use it.
//!
//! A template that stops working is worse than no template at all, so
//! these are held to the same contract as everything else: they parse,
//! they validate against the schema, they survive a round trip, and the
//! platform will make an app out of them.

// The templates are made into apps through the API, and the serverless
// edition has no API.
#![cfg(feature = "native")]

mod common;

use std::path::PathBuf;

use common::schema::Schema;
use mosql::Value;
use nanobase::config::AppDoc;
use nanobase::Request;

/// The templates, by name.
fn templates() -> Vec<(String, String)> {
    let dir = template_dir();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("the templates directory")
        .map(|e| e.expect("a template entry").path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    entries.sort();
    entries
        .into_iter()
        .map(|path| {
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let text = std::fs::read_to_string(&path).expect("a readable template");
            (name, text)
        })
        .collect()
}

/// Where the templates live.
fn template_dir() -> PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("templates")
}

/// The schema, for the templates to be checked against.
fn schema() -> Schema {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/app-config.schema.json");
    let text = std::fs::read_to_string(&path).expect("the schema is there");
    Schema::parse(&text)
}

/// There is a gallery.
#[test]
fn the_gallery_is_not_empty() {
    let templates = templates();
    assert!(
        templates.len() >= 4,
        "the gallery has {} templates, which is not a gallery",
        templates.len()
    );
}

/// Every template is a document the platform accepts.
#[test]
fn every_template_is_a_valid_document() {
    for (name, text) in templates() {
        let doc = AppDoc::parse(&text)
            .unwrap_or_else(|e| panic!("{name}: the template does not parse: {e}\n{text}"));
        assert!(!doc.app.name.is_empty(), "{name}: the template has no name");
    }
}

/// Every template is valid against the schema.
///
/// The schema and the platform are two readings of the same contract;
/// a template that only one of them accepts is a template that only
/// works half the time.
#[test]
fn every_template_matches_the_schema() {
    let s = schema();
    for (name, text) in templates() {
        let document = mosql::parse_json(&text).expect("the template is JSON");
        let errors = s.validate(&document);
        assert!(
            errors.is_empty(),
            "{name}: the template does not match the schema: {}",
            errors
                .iter()
                .map(|e| e.to_string())
                .collect::<Vec<_>>()
                .join("; ")
        );
    }
}

/// Every template survives a round trip.
#[test]
fn every_template_survives_a_round_trip() {
    for (name, text) in templates() {
        let doc = AppDoc::parse(&text).expect("the template parses");
        let exported = doc.to_json();
        let again = AppDoc::parse(&exported)
            .unwrap_or_else(|e| panic!("{name}: the exported template does not parse: {e}"));
        assert_eq!(
            mosql::to_json(&doc.to_value()),
            mosql::to_json(&again.to_value()),
            "{name}: the round trip changed the template"
        );
    }
}

/// Every template can be made into an app.
///
/// A template that the platform refuses is a template that does not
/// work, however good it looks.
#[test]
fn every_template_makes_an_app() {
    for (name, text) in templates() {
        let api = common::platform::api();
        let token = common::platform::token(&api);
        let doc = AppDoc::parse(&text).expect("the template parses");

        let response = api.handle(
            Request::new("POST", "/api/apps")
                .with_header("authorization", &format!("Bearer {token}"))
                .with_json(doc.to_value()),
        );
        assert_eq!(
            response.status,
            201,
            "{name}: the app was not created: {}",
            mosql::to_json(&common::platform::body_of(&response))
        );

        // And the app is there afterwards.
        let response = api.handle(
            Request::new("GET", "/api/apps")
                .with_header("authorization", &format!("Bearer {token}")),
        );
        let apps = common::platform::body_of(&response);
        let names: Vec<String> = apps
            .get("items")
            .and_then(|v| v.as_array())
            .map(|list| {
                list.iter()
                    .filter_map(|app| {
                        app.get("doc")
                            .and_then(|d| d.get("app"))
                            .and_then(|a| a.get("name"))
                            .and_then(|v| v.as_str())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        assert!(
            names.contains(&doc.app.name),
            "{name}: the app is not in the platform's list: {names:?}"
        );
    }
}

/// The templates are not all the same app.
#[test]
fn the_templates_are_different_apps() {
    let templates = templates();
    let mut names: Vec<String> = Vec::new();
    for (_, text) in &templates {
        let doc = AppDoc::parse(text).expect("the template parses");
        names.push(doc.app.name.clone());
    }
    let mut sorted = names.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(
        sorted.len(),
        names.len(),
        "two templates have the same name: {names:?}"
    );
    assert!(names.len() >= 4, "there are only {} templates", names.len());
}

/// Every template's name is one the API can address.
///
/// The app's name is its address: `x-nanobase-app` takes it, and the
/// command line takes it. A name with a space in it is a name nobody
/// can type.
#[test]
fn every_template_has_an_addressable_name() {
    for (name, text) in templates() {
        let doc = AppDoc::parse(&text).expect("the template parses");
        let app_name = &doc.app.name;
        assert!(
            !app_name.is_empty()
                && app_name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_'),
            "{name}: {app_name:?} is not a name a caller could type"
        );
    }
}

/// A template says what it is for.
///
/// The description is what a person reads in a list of templates, and
/// an empty one is a template nobody can choose between.
#[test]
fn every_template_says_what_it_is_for() {
    for (name, text) in templates() {
        let doc = AppDoc::parse(&text).expect("the template parses");
        let description = doc.app.description.clone().unwrap_or_default();
        assert!(
            !description.trim().is_empty(),
            "{name}: the template has no description"
        );
    }
}

/// A template that says it holds secrets is one that holds them.
///
/// `meta.includesSecrets` is what a person reads before they share a
/// file. A template with a secret in it and the flag off is a template
/// that will be shared by accident.
#[test]
fn a_template_that_holds_secrets_says_so() {
    for (name, text) in templates() {
        let doc = AppDoc::parse(&text).expect("the template parses");
        if doc.meta.includes_secrets {
            // It says so, and the secrets are there for it to say so
            // about.
            assert!(
                !doc.config.auth.secret.is_none(),
                "{name}: the template says it holds secrets and holds none"
            );
        }
    }
}

/// The templates' documents are the ones the platform would write.
///
/// A template is a document a user shares, so it is written in the
/// shareable form: no secret values, only the paths of them.
///
/// The credentials are left out rather than filled with a placeholder,
/// because the platform fills a *missing* credential from the
/// environment and leaves a placeholder alone — a template that said
/// `YOUR_CLIENT_SECRET` would keep it, and the provider would never
/// sign anybody in.
#[test]
fn a_template_holds_no_secret_values() {
    for (name, text) in templates() {
        let doc = AppDoc::parse(&text).expect("the template parses");
        assert!(
            doc.config.auth.secret.is_none(),
            "{name}: the template carries an auth secret; a shared file should not"
        );
        for (provider, settings) in &doc.config.auth.providers {
            assert!(
                settings.client_secret.is_none(),
                "{name}: the template carries the secret for {provider}"
            );
            assert!(
                settings.client_id.is_none(),
                "{name}: the template carries the client id for {provider}; the environment fills it"
            );
        }
        if let Some(s3) = &doc.config.storage.s3 {
            assert!(
                s3.secret_key.is_none(),
                "{name}: the template carries an S3 secret"
            );
            assert!(
                s3.access_key.is_none(),
                "{name}: the template carries an S3 access key; the environment fills it"
            );
        }
        assert!(
            doc.config.database.token.is_none(),
            "{name}: the template carries a database token"
        );
    }
}

/// The gallery is mentioned where somebody would look for it.
#[test]
fn the_gallery_is_written_down() {
    let readme = template_dir().join("README.md");
    let text = std::fs::read_to_string(&readme).expect("the gallery has a README");
    for (name, _) in templates() {
        assert!(text.contains(&name), "the README does not mention {name}");
    }
}

/// The templates are documents, not JSON of anything else.
#[test]
fn a_template_is_an_object() {
    for (name, text) in templates() {
        let value: Value = mosql::parse_json(&text).expect("the template is JSON");
        assert!(value.is_object(), "{name}: a template is an object");
        assert!(value.get("app").is_some(), "{name}: a template has an app");
    }
}
