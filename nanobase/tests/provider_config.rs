//! The configuration read against the provider it names.
//!
//! A document is executable policy, and a policy that names a provider
//! is a policy about *that* provider: the fields it has, the fields it
//! does not, and the ones it cannot do without. These are the checks
//! that make a block typed rather than a bag of keys.

use nanobase::AppDoc;

/// The problems in a document, each with the path it is about.
fn problems(doc: &str) -> Vec<(String, String)> {
    match AppDoc::parse(doc) {
        Err(e) => e
            .issues
            .iter()
            .map(|i| (i.path.clone(), i.message.clone()))
            .collect(),
        Ok(_) => Vec::new(),
    }
}

/// Whether a document is refused, and why.
fn refuses(doc: &str, path: &str) -> String {
    let found = problems(doc);
    found
        .iter()
        .find(|(p, _)| p == path)
        .map(|(_, m)| m.clone())
        .unwrap_or_else(|| panic!("{path}: the document was not refused: {found:?}"))
}

// ------------------------------------------------------------------ mail ---

#[test]
fn the_mail_block_names_its_provider() {
    // The provider decides what the block may say, so it has to be
    // said: the platform does not guess between seven of them.
    let refusal = refuses(
        r#"{ "app": { "name": "mail" }, "config": { "email": { "from": "a@b.c" } } }"#,
        "config.email.provider",
    );
    assert!(
        refusal.contains("is required"),
        "the refusal says what is wrong: {refusal}"
    );
}

#[test]
fn an_unknown_mail_provider_is_refused() {
    let refusal = refuses(
        r#"{ "app": { "name": "mail" }, "config": { "email": { "provider": "carrier-pigeon", "from": "a@b.c" } } }"#,
        "config.email.provider",
    );
    assert!(
        refusal.contains("carrier-pigeon"),
        "the refusal names the provider that is not known: {refusal}"
    );
}

#[test]
fn a_field_of_another_mail_provider_is_refused() {
    // A Twilio account number in a Resend configuration is a credential
    // nobody can use, and a document that carries one has said
    // something it does not mean.
    let refusal = refuses(
        r#"{ "app": { "name": "mail" }, "config": { "email": {
             "provider": "resend", "from": "a@b.c", "host": "smtp.example.com" } } }"#,
        "config.email.host",
    );
    assert!(
        refusal.contains("resend"),
        "the refusal names the provider the field does not belong to: {refusal}"
    );

    // And the other way round: the SMTP password is not a Resend field.
    // The document says it carries a secret, so the promise is kept and
    // the refusal is about the field and not about the promise.
    let refusal = refuses(
        r#"{ "meta": { "includesSecrets": true },
             "app": { "name": "mail" }, "config": { "email": {
             "provider": "resend", "from": "a@b.c", "password": "hunter2" } } }"#,
        "config.email.password",
    );
    assert!(refusal.contains("resend"), "{refusal}");
}

#[test]
fn the_mail_provider_needs_its_own_fields() {
    // SMTP needs a host; Mailgun needs a domain; SES needs a region.
    let refusal = refuses(
        r#"{ "app": { "name": "mail" }, "config": { "email": {
             "provider": "smtp", "from": "a@b.c" } } }"#,
        "config.email.host",
    );
    assert!(refusal.contains("smtp"), "{refusal}");

    let refusal = refuses(
        r#"{ "app": { "name": "mail" }, "config": { "email": {
             "provider": "mailgun", "from": "a@b.c" } } }"#,
        "config.email.domain",
    );
    assert!(refusal.contains("mailgun"), "{refusal}");

    let refusal = refuses(
        r#"{ "app": { "name": "mail" }, "config": { "email": {
             "provider": "ses", "from": "a@b.c" } } }"#,
        "config.email.region",
    );
    assert!(refusal.contains("ses"), "{refusal}");

    // And the sender is the one thing every provider needs.
    let refusal = refuses(
        r#"{ "app": { "name": "mail" }, "config": { "email": { "provider": "resend" } } }"#,
        "config.email.from",
    );
    assert!(refusal.contains("required"), "{refusal}");
}

#[test]
fn a_mail_block_that_is_switched_off_is_not_held_to_its_provider() {
    // A block that is there but off says what it would say when it is
    // switched on, and nothing more.
    let doc = r#"{ "app": { "name": "mail" }, "config": { "email": {
        "enabled": false, "provider": "smtp", "from": "a@b.c" } } }"#;
    AppDoc::parse(doc).expect("a block that is off is not held to the provider's fields");
}

#[test]
fn the_mail_block_is_kept_as_it_was_written() {
    // The block is typed, not flattened: what went in comes back out.
    let doc = r#"{ "meta": { "includesSecrets": true },
        "app": { "name": "mail" }, "config": { "email": {
        "enabled": true, "provider": "resend", "from": "a@b.c",
        "replyTo": "d@e.f", "apiKey": "k" } } }"#;
    let parsed = AppDoc::parse(doc).expect("parses");
    let email = parsed.config.email.expect("the block is there");
    assert_eq!(
        email.get("provider").and_then(|v| v.as_str()),
        Some("resend"),
        "the provider is kept: {email:?}"
    );
    assert_eq!(
        email.get("replyTo").and_then(|v| v.as_str()),
        Some("d@e.f"),
        "the reply-to is kept: {email:?}"
    );
}

// --------------------------------------------------------------- storage ---

#[test]
fn the_storage_block_that_is_not_the_selected_one_is_refused() {
    // The provider's own fields live under their own block, and a
    // document that carries two of them is asking for two storages at
    // once.
    let refusal = refuses(
        r#"{ "app": { "name": "files" }, "config": { "storage": {
             "type": "local",
             "local": { "basePath": "./data/files" },
             "s3": { "endpoint": "https://s3.example", "bucket": "b" } } } }"#,
        "config.storage.s3",
    );
    assert!(refusal.contains("local"), "{refusal}");

    let refusal = refuses(
        r#"{ "app": { "name": "files" }, "config": { "storage": {
             "type": "s3",
             "local": { "basePath": "./data/files" },
             "s3": { "endpoint": "https://s3.example", "bucket": "b" } } } }"#,
        "config.storage.local",
    );
    assert!(refusal.contains("s3"), "{refusal}");
}

#[test]
fn a_storage_block_carries_one_block_out() {
    // The exported document carries the block the type names and not
    // the other one, so the export is a document the platform accepts.
    let doc = r#"{ "app": { "name": "files" }, "config": { "storage": {
        "type": "s3",
        "s3": { "endpoint": "https://s3.example", "bucket": "b" } } } }"#;
    let parsed = AppDoc::parse(doc).expect("parses");
    let exported = parsed.to_json();
    let storage = mosql::parse_json(&exported)
        .expect("the export is JSON")
        .get("config")
        .and_then(|c| c.get("storage"))
        .cloned()
        .expect("the storage block is there");
    assert!(
        storage.get("local").is_none(),
        "the export carries the block that is not the app's: {exported}"
    );
    assert!(
        storage.get("s3").is_some(),
        "the export carries the block the type names: {exported}"
    );
    let again = AppDoc::parse(&exported).expect("the export is a document");
    assert_eq!(again.config.storage.kind, parsed.config.storage.kind);
}

// -------------------------------------------------------------- database ---

#[test]
fn a_credential_the_engine_does_not_have_is_refused() {
    // An in-process database has nowhere to point and no credential to
    // offer; a local file has a path and no credential.
    let refusal = refuses(
        r#"{ "app": { "name": "rows" }, "config": { "database": {
             "type": "memory", "url": "postgres://host/db" } } }"#,
        "config.database.url",
    );
    assert!(refusal.contains("memory"), "{refusal}");

    let refusal = refuses(
        r#"{ "meta": { "includesSecrets": true },
             "app": { "name": "rows" }, "config": { "database": {
             "type": "memory", "token": "t" } } }"#,
        "config.database.token",
    );
    assert!(refusal.contains("memory"), "{refusal}");

    let refusal = refuses(
        r#"{ "meta": { "includesSecrets": true },
             "app": { "name": "rows" }, "config": { "database": {
             "type": "sqlite", "token": "t" } } }"#,
        "config.database.token",
    );
    assert!(refusal.contains("sqlite"), "{refusal}");
}

#[test]
fn an_engine_that_has_those_fields_is_left_alone() {
    // The other way round: a remote engine takes both, and a document
    // that says so is not refused.
    let doc = r#"{ "meta": { "includesSecrets": true },
        "app": { "name": "rows" }, "config": { "database": {
        "type": "postgres", "url": "postgres://host/db", "token": "t" } } }"#;
    AppDoc::parse(doc).expect("a remote engine takes a url and a token");
}

// ------------------------------------------------------------------ auth ---

#[test]
fn an_identity_provider_the_engine_does_not_know_is_refused() {
    // A typo is a provider that is enabled and never signs anybody in.
    let refusal = refuses(
        r#"{ "app": { "name": "signin" }, "config": { "auth": { "providers": {
             "gogle": { "enabled": true, "clientId": "g", "clientSecret": "s" } } } } }"#,
        "config.auth.providers.gogle",
    );
    assert!(
        refusal.contains("gogle"),
        "the refusal names the provider that is not known: {refusal}"
    );
}

#[test]
fn an_identity_provider_the_engine_knows_is_left_alone() {
    let doc = r#"{ "meta": { "includesSecrets": true },
        "app": { "name": "signin" }, "config": { "auth": { "providers": {
        "google": { "enabled": true, "clientId": "g", "clientSecret": "s" },
        "github": { "enabled": true, "clientId": "g", "clientSecret": "s" } } } } }"#;
    AppDoc::parse(doc).expect("the providers the engine knows are accepted");
}
